//! V3-25/2.1 · 从提交候选到本机采用：偏心裁区映射、软边/保护、单步历史与冷重开。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeDraftView, GenerativeOperation, GenerativeReply,
    GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-adopt-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn encode_png(image: &RgbaImage) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    cursor.into_inner()
}

fn mask_png_base64(width: u32, height: u32, rects: &[(u32, u32, u32, u32)]) -> String {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let inside = rects
            .iter()
            .any(|(rx, ry, rw, rh)| x >= *rx && x < rx + rw && y >= *ry && y < ry + rh);
        if inside {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    base64::engine::general_purpose::STANDARD.encode(encode_png(&image))
}

/// 返回与请求尺寸一致、左半蓝右半绿的候选，用于验证偏心裁区的缩放映射。
#[derive(Debug)]
struct HalfColorTransport {
    width: u32,
    height: u32,
}

impl GenerativeTransport for HalfColorTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        let midpoint = self.width / 2;
        let image = RgbaImage::from_fn(self.width, self.height, |x, _| {
            if x < midpoint {
                image::Rgba([0, 0, 255, 255])
            } else {
                image::Rgba([0, 255, 0, 255])
            }
        });
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: encode_png(&image),
            request_id: "req-half".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(tag: &str) -> (EditorService, PathBuf, PathBuf) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let photo = RgbaImage::from_fn(240, 160, |_, _| image::Rgba([60, 90, 120, 255]));
    std::fs::write(&src, encode_png(&photo)).unwrap();
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, src)
}

fn wait_candidate(service: &EditorService, draft_id: u64) -> GenerativeDraftView {
    for _ in 0..400 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && view.status.phase == "candidate"
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("candidate did not arrive");
}

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        rgba[index],
        rgba[index + 1],
        rgba[index + 2],
        rgba[index + 3],
    ]
}

#[test]
fn candidate_maps_to_off_center_region_adopts_one_step_and_survives_reopen() {
    let (service, root, src) = setup("adopt");
    let baseline = service.export_preview(true).unwrap();
    let revision_before = service.revision().unwrap();

    let input = || GenerativeDraftInput {
        operation: GenerativeOperation::Erase,
        description: "remove the sign".to_string(),
        mask_png_base64: Some(mask_png_base64(240, 160, &[(100, 90, 40, 30)])),
        protect_png_base64: Some(mask_png_base64(240, 160, &[(116, 92, 10, 10)])),
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: Some(8),
        expand: None,
        inner_seam: None,
        subject_node_id: None,
        mask_object_id: None,
    };
    let view = service.generative_draft_prepare(input()).unwrap();
    let send = &view.send;
    assert_eq!(send.scope_kind, "crop");
    assert!(send.sent_pixel_fraction < 1.0);
    let (request_w, request_h) = (send.image_width, send.image_height);
    assert_eq!((request_w, request_h), (1536, 1024));
    let rect = send.sent_rect_on_original.unwrap();
    assert!(rect.x <= 100 && rect.y <= 90);

    // 未拿到候选前不能采用。
    let error = service.generative_adopt_patch(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.no_candidate");

    service.set_generative_transport(Arc::new(HalfColorTransport {
        width: request_w,
        height: request_h,
    }));
    let receipt = service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    assert!(receipt.submitted);
    let ready = wait_candidate(&service, view.draft_id);
    assert!(ready.status.candidate_ready);
    assert_eq!(ready.status.request_id, "req-half");

    let adopted = service.generative_adopt_patch(view.draft_id).unwrap();
    assert_eq!(adopted.patch_id, "g1");
    assert_eq!(adopted.revision, revision_before + 1);
    let error = service.generative_draft_view(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");

    let document = service.document().unwrap();
    let segment = document.generative.unwrap();
    assert_eq!(segment.patches.len(), 1);
    let patch = &segment.patches[0];
    assert!(patch.enabled);
    assert_eq!(patch.object_id, adopted.object_id);
    assert_eq!(patch.content_id, adopted.content_id);
    assert_eq!(patch.origin.provider, "OpenAI GPT Image API");
    assert_eq!(patch.origin.request_id, "req-half");
    assert_eq!((patch.basis.o_width, patch.basis.o_height), (240, 160));
    assert_eq!(patch.blend_radius, 8);
    // 覆盖包围框 = 目标矩形外扩 blend=8（左 92，上 82，右 148，下 128）。
    assert_eq!(patch.rect.x, 92);
    assert_eq!(patch.rect.y, 82);
    assert_eq!(patch.rect.width, 56);
    assert_eq!(patch.rect.height, 46);

    let patched = service.export_preview(true).unwrap();
    // 左半目标像素映射到候选左半（蓝），右半目标像素映射到候选右半（绿）。
    let left = pixel(&patched.rgba, patched.width, 105, 106);
    let right = pixel(&patched.rgba, patched.width, 135, 106);
    assert!(left[2] > 150 && left[2] > left[1], "左侧应为蓝色：{left:?}");
    assert!(
        right[1] > 150 && right[1] > right[2],
        "右侧应为绿色：{right:?}"
    );
    // 保护区逐字节保持原样；选区外保持原样。
    assert_eq!(
        pixel(&patched.rgba, patched.width, 120, 96),
        pixel(&baseline.rgba, baseline.width, 120, 96)
    );
    assert_eq!(
        pixel(&patched.rgba, patched.width, 10, 10),
        pixel(&baseline.rgba, baseline.width, 10, 10)
    );
    // 目标外 2 像素处有软边过渡：既不同于基线，也不是纯蓝。
    let edge = pixel(&patched.rgba, patched.width, 98, 106);
    let baseline_edge = pixel(&baseline.rgba, baseline.width, 98, 106);
    assert_ne!(edge, baseline_edge, "外扩软边应有融合");
    assert_ne!(&edge[..3], &[0, 0, 255], "软边不应是全覆盖纯色");

    // 采用一步历史：撤销恢复基线，重做恢复补片。
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    service.undo().unwrap();
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);
    service.redo().unwrap();
    assert_eq!(service.export_preview(true).unwrap().rgba, patched.rgba);

    // 冷重开：对象与段从档库恢复，预览仍带补片。
    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    reopened
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    reopened.open_group(std::slice::from_ref(&src)).unwrap();
    reopened
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    let reopened_doc = reopened.document().unwrap().generative.unwrap();
    assert_eq!(reopened_doc.patches.len(), 1);
    assert_eq!(reopened_doc.patches[0].object_id, adopted.object_id);
    assert_eq!(reopened.export_preview(true).unwrap().rgba, patched.rgba);

    // 再次准备生成第二项：顺序采用，停用项保留引用。
    let second = reopened.generative_draft_prepare(input()).unwrap();
    let (w2, h2) = (second.send.image_width, second.send.image_height);
    reopened.set_generative_transport(Arc::new(HalfColorTransport {
        width: w2,
        height: h2,
    }));
    reopened
        .generative_send_confirm(second.draft_id, second.confirmation_token.unwrap())
        .unwrap();
    let second_ready = wait_candidate(&reopened, second.draft_id);
    assert!(second_ready.status.candidate_ready);
    let second_adopt = reopened.generative_adopt_patch(second.draft_id).unwrap();
    assert_eq!(second_adopt.patch_id, "g2");
    let second_patches = reopened.document().unwrap().generative.unwrap().patches;
    assert_eq!(second_patches.len(), 2);
    assert_eq!(second_patches[1].id, "g2");
    assert_eq!(second_patches[0].id, "g1");
}
