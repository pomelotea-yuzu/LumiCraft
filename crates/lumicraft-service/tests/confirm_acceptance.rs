//! V4-24/2.2 · 发送接纳收口：确认前重查当前档库、照片/版本/修订、配置与发送包；
//! 停用、改凭据、切图、切库、重复确认与丢失回执都不重复提交；传输内容与已确认包一致。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeOperation, GenerativeQueryOutcome, GenerativeReply,
    GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-confirm-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn key(marker: char) -> String {
    format!("sk-proj-{}", marker.to_string().repeat(32))
}

fn make_photo(root: &std::path::Path, name: &str, tint: u8) -> PathBuf {
    let path = root.join(name);
    let image = RgbaImage::from_fn(240, 160, |x, y| {
        image::Rgba([tint, (x * 2) as u8, (y * 2) as u8, 255])
    });
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(&path, cursor.into_inner()).unwrap();
    path
}

#[derive(Debug, Default)]
struct CaptureTransport {
    captured: Mutex<Vec<GenerativeRequest>>,
    outcome: Mutex<Option<GenerativeSubmitOutcome>>,
}

impl CaptureTransport {
    fn set_outcome(&self, outcome: GenerativeSubmitOutcome) {
        *self.outcome.lock().unwrap() = Some(outcome);
    }

    fn count(&self) -> usize {
        self.captured.lock().unwrap().len()
    }

    fn first(&self) -> GenerativeRequest {
        let captured = self.captured.lock().unwrap();
        let item = captured.first().expect("应有至少一次提交");
        GenerativeRequest {
            operation: item.operation,
            prompt: item.prompt.clone(),
            model: item.model.clone(),
            quality: item.quality.clone(),
            size: item.size.clone(),
            image_png: item.image_png.clone(),
            mask_png: item.mask_png.clone(),
            api_key: item.api_key.clone(),
        }
    }
}

impl GenerativeTransport for CaptureTransport {
    fn submit(
        &self,
        request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.captured.lock().unwrap().push(GenerativeRequest {
            operation: request.operation,
            prompt: request.prompt.clone(),
            model: request.model.clone(),
            quality: request.quality.clone(),
            size: request.size.clone(),
            image_png: request.image_png.clone(),
            mask_png: request.mask_png.clone(),
            api_key: request.api_key.clone(),
        });
        self.outcome
            .lock()
            .unwrap()
            .take()
            .unwrap_or(GenerativeSubmitOutcome::Rejected {
                code: "unexpected_submit".to_string(),
            })
    }

    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        GenerativeQueryOutcome::Unsupported
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("unexpected_download".to_string()))
    }
}

fn setup(tag: &str) -> (EditorService, Arc<CaptureTransport>, PathBuf, PathBuf) {
    let root = dir(tag);
    let photo = make_photo(&root, "photo.png", 40);
    let transport = Arc::new(CaptureTransport::default());
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&photo)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service.generative_set_credential(&key('k')).unwrap();
    (service, transport, root, photo)
}

fn prepare_erase(service: &EditorService) -> (u64, u64) {
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign".to_string(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: Some(lumicraft_core::RepairShape::Circle {
                center: lumicraft_core::GradientEnd { x: 120.0, y: 80.0 },
                radius: 18.0,
                feather: 0.2,
            }),
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(4),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    (view.draft_id, view.confirmation_token.unwrap())
}

fn wait_completed(service: &EditorService, target: u64) {
    for _ in 0..600 {
        if service.generative_last_completed_attempt().unwrap() >= target {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("background submit did not settle");
}

#[test]
fn confirm_rechecks_config_credentials_photo_and_archive_before_consuming() {
    let (service, transport, root, photo) = setup("recheck");

    // 停用先发生：旧确认被拒且不登记提交。
    let (draft_id, token) = prepare_erase(&service);
    service.generative_set_enabled(false).unwrap();
    let err = service
        .generative_send_confirm(draft_id, token)
        .unwrap_err();
    assert!(
        matches!(
            err.stable_code().as_str(),
            "service.stale.generative_confirmation" | "service.generative.disabled"
        ),
        "停用后应拒绝确认：{}",
        err.stable_code()
    );
    assert_eq!(transport.count(), 0);
    service.generative_set_enabled(true).unwrap();

    // 修改凭据先发生：旧确认失效。
    let (draft_id, token) = prepare_erase(&service);
    service.generative_set_credential(&key('n')).unwrap();
    let err = service
        .generative_send_confirm(draft_id, token)
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.generative_confirmation");
    assert_eq!(transport.count(), 0);

    // 切图先发生：旧确认失效。
    let (draft_id, token) = prepare_erase(&service);
    let photo2 = make_photo(&root, "photo2.png", 90);
    service.open_group(std::slice::from_ref(&photo2)).unwrap();
    let err = service
        .generative_send_confirm(draft_id, token)
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.generative_confirmation");
    assert_eq!(transport.count(), 0);

    // 切回原图准备后，切库先发生：旧确认不得跨库提交。
    service.open_group(&[photo]).unwrap();
    let (draft_id, token) = prepare_erase(&service);
    service.close_archive().unwrap();
    service
        .attach_archive(&root.join("data").join("other-workspace"))
        .unwrap();
    let err = service
        .generative_send_confirm(draft_id, token)
        .unwrap_err();
    assert!(
        matches!(
            err.stable_code().as_str(),
            "service.stale.generative_confirmation"
                | "service.no_session"
                | "service.generative.disabled"
        ),
        "切库后旧确认应拒绝：{}",
        err.stable_code()
    );
    assert_eq!(transport.count(), 0);
}

#[test]
fn duplicate_confirm_and_lost_receipt_never_resubmit() {
    let (service, transport, _root, _photo) = setup("duplicate");
    let (draft_id, token) = prepare_erase(&service);
    transport.set_outcome(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: vec![9, 8, 7],
        request_id: "req-1".to_string(),
    }));
    // 首次确认成功返回回执；模拟回执丢失（丢弃返回值）。
    let first = service.generative_send_confirm(draft_id, token);
    assert!(first.is_ok());
    drop(first);
    // 重复确认：令牌已消费，不再次提交。
    let err = service
        .generative_send_confirm(draft_id, token)
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.generative_confirmation");
    wait_completed(&service, 1);
    let view = service.generative_draft_view(draft_id).unwrap();
    assert_eq!(view.status.phase, "candidate");
    assert_eq!(transport.count(), 1, "重复确认不得增加提交次数");
    assert!(view.confirmation_token.is_none());
}

#[test]
fn transmitted_content_matches_confirmed_package_and_strips_metadata() {
    let (service, transport, _root, _photo) = setup("content");
    let (draft_id, token) = prepare_erase(&service);
    let view = service.generative_draft_view(draft_id).unwrap();
    let image_bytes = service.generative_draft_preview_image(draft_id).unwrap();
    let mask_bytes = service.generative_draft_preview_mask(draft_id).unwrap();
    assert!(view.send.context_note.contains("外发上下文"));
    assert!(view.send.editable_note.contains("可编辑范围"));
    assert!(view.send.editable_rect_on_original.is_some());

    transport.set_outcome(GenerativeSubmitOutcome::Ready(GenerativeReply {
        image_bytes: vec![1, 2, 3],
        request_id: "req-content".to_string(),
    }));
    let receipt = service.generative_send_confirm(draft_id, token).unwrap();
    wait_completed(&service, 1);
    let request = transport.first();
    assert_eq!(request.prompt, view.prompt);
    assert_eq!(request.prompt, receipt.prompt);
    assert!(request.prompt.contains("remove the sign"));
    assert!(!request.prompt.contains("sk-proj-"));
    assert_eq!(request.model, view.send.model);
    assert_eq!(request.quality, view.send.quality);
    assert_eq!(request.size, view.send.size);
    assert_eq!(request.api_key, key('k'));
    assert_eq!(request.image_png.as_deref(), Some(image_bytes.as_slice()));
    assert_eq!(request.mask_png.as_deref(), Some(mask_bytes.as_slice()));
    // 实际编码图像与蒙版均不含 EXIF 或文本元数据块。
    for bytes in [&image_bytes, &mask_bytes] {
        for chunk in [b"eXIf", b"tEXt", b"iTXt", b"zTXt"] {
            assert!(!bytes.windows(4).any(|window| window == chunk));
        }
    }
    assert_eq!(receipt.package_digest, view.send.package_digest);
}

#[test]
fn disable_concurrent_with_confirm_is_serialized() {
    let (service, transport, _root, _photo) = setup("race");
    let service = Arc::new(service);
    for round in 0..4 {
        service.generative_set_enabled(true).unwrap();
        let (draft_id, token) = prepare_erase(&service);
        transport.set_outcome(GenerativeSubmitOutcome::Rejected {
            code: "provider_rejected".to_string(),
        });
        let before = transport.count();
        let confirmer = {
            let service = Arc::clone(&service);
            std::thread::spawn(move || service.generative_send_confirm(draft_id, token))
        };
        let disabler = {
            let service = Arc::clone(&service);
            std::thread::spawn(move || service.generative_set_enabled(false))
        };
        let confirm_result = confirmer.join().unwrap();
        let _ = disabler.join().unwrap();
        let submitted = transport.count() - before;
        match confirm_result {
            Ok(_) => assert_eq!(submitted, 1, "第 {round} 轮确认成功应恰好提交一次"),
            Err(error) => {
                assert_eq!(submitted, 0, "第 {round} 轮确认被拒不得提交");
                assert!(
                    matches!(
                        error.stable_code().as_str(),
                        "service.stale.generative_confirmation" | "service.generative.disabled"
                    ),
                    "第 {round} 轮拒绝原因：{}",
                    error.stable_code()
                );
            }
        }
        assert!(!service.generative_preferences().unwrap().enabled);
    }
}
