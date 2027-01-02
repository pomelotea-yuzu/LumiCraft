//! V4-24/1.1 · 可用状态来源：离线与失效凭据只依据本机实际请求结果记录；
//! 打开设置/读取偏好与普通修复找源失败都不触达传输接口。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::collections::VecDeque;
use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    CoverageRefine, GradientEnd, RepairKind, RepairShape, SampledRepair, SourceMode,
};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeOperation, GenerativeQueryOutcome, GenerativeRequest,
    GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::sampled_repair::RepairSourceRequest;
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-avail-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn key(marker: char) -> String {
    format!("sk-proj-{}", marker.to_string().repeat(32))
}

fn write_png(image: &RgbaImage, path: &std::path::Path) {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(path, cursor.into_inner()).unwrap();
}

fn make_photo(root: &std::path::Path, name: &str, opaque: bool) -> PathBuf {
    let path = root.join(name);
    let image = RgbaImage::from_fn(240, 160, |x, y| {
        if opaque {
            image::Rgba([40, (x * 2) as u8, (y * 2) as u8, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    write_png(&image, &path);
    path
}

fn mask_png_base64(width: u32, height: u32, rect: (u32, u32, u32, u32)) -> String {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        let inside = x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3;
        if inside {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 255])
        }
    });
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(cursor.into_inner())
}

#[derive(Debug, Default)]
struct CountingTransport {
    outcomes: Mutex<VecDeque<GenerativeSubmitOutcome>>,
    submits: AtomicU64,
    queries: AtomicU64,
    downloads: AtomicU64,
}

impl CountingTransport {
    fn push(&self, outcome: GenerativeSubmitOutcome) {
        self.outcomes.lock().unwrap().push_back(outcome);
    }

    fn submits(&self) -> u64 {
        self.submits.load(Ordering::SeqCst)
    }

    fn total_calls(&self) -> u64 {
        self.submits() + self.queries.load(Ordering::SeqCst) + self.downloads.load(Ordering::SeqCst)
    }
}

impl GenerativeTransport for CountingTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.submits.fetch_add(1, Ordering::SeqCst);
        self.outcomes
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(GenerativeSubmitOutcome::Rejected {
                code: "unexpected_submit".to_string(),
            })
    }

    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        self.queries.fetch_add(1, Ordering::SeqCst);
        GenerativeQueryOutcome::Unsupported
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        self.downloads.fetch_add(1, Ordering::SeqCst);
        Err(ServiceError::Generative("unused".to_string()))
    }
}

fn setup(
    tag: &str,
    opaque: bool,
) -> (
    EditorService,
    Arc<CountingTransport>,
    Arc<MemoryCredentialStore>,
    PathBuf,
) {
    let root = dir(tag);
    let photo = make_photo(&root, "photo.png", opaque);
    let transport = Arc::new(CountingTransport::default());
    let store = Arc::new(MemoryCredentialStore::new());
    let service = EditorService::new();
    service.set_generative_credential_store(store.clone());
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open(&photo).unwrap();
    (service, transport, store, root)
}

fn prepare_erase(service: &EditorService) -> u64 {
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign".to_string(),
            mask_png_base64: Some(mask_png_base64(240, 160, (80, 60, 40, 30))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(6),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    view.draft_id
}

fn confirm_and_settle(service: &EditorService, draft_id: u64, token: u64) {
    let before = service.generative_last_completed_attempt().unwrap();
    service.generative_send_confirm(draft_id, token).unwrap();
    for _ in 0..600 {
        if service.generative_last_completed_attempt().unwrap() > before {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("background submit did not settle");
}

#[test]
fn opening_settings_and_tool_checks_never_call_transport() {
    let (service, transport, store, _root) = setup("local", true);
    assert_eq!(store.calls(), 0, "接档与开图不得读取钥匙串或联网");
    assert_eq!(transport.total_calls(), 0);

    // 默认停用：说明原因，不触发任何传输。
    let view = service.generative_preferences().unwrap();
    assert!(!view.enabled);
    assert!(!view.offline);
    assert!(!view.credential_invalid);
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("disabled"))
    );
    assert_eq!(transport.total_calls(), 0);

    // 启用但无密钥、配置密钥、停用：设置页每次读取都只做本机操作。
    let view = service.generative_set_enabled(true).unwrap();
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("credential_missing"))
    );
    let view = service.generative_set_credential(&key('k')).unwrap();
    assert!(
        view.operations
            .iter()
            .all(|op| op.available && op.reason.is_none())
    );
    assert!(!view.offline && !view.credential_invalid);
    for _ in 0..3 {
        let _ = service.generative_preferences().unwrap();
    }
    assert_eq!(transport.total_calls(), 0, "读取偏好不得尝试网络请求");
}

#[test]
fn offline_and_invalid_credential_follow_actual_request_outcomes() {
    let (service, transport, _store, _root) = setup("outcomes", true);
    service.generative_set_enabled(true).unwrap();
    service.generative_set_credential(&key('a')).unwrap();

    // 网络不可达 → 离线；停用仍是更优先的主动状态。
    transport.push(GenerativeSubmitOutcome::Rejected {
        code: "provider_unreachable".to_string(),
    });
    let draft_id = prepare_erase(&service);
    let token = service
        .generative_draft_view(draft_id)
        .unwrap()
        .confirmation_token
        .unwrap();
    confirm_and_settle(&service, draft_id, token);
    // 用草稿视图落定回执；再次准备草稿会替换旧草稿，故先读偏好前显式落定。
    let _ = service.generative_draft_view(draft_id);
    let view = service.generative_preferences().unwrap();
    assert!(view.offline, "网络不可达应记录为离线提示");
    assert!(!view.credential_invalid);
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("offline"))
    );

    let view = service.generative_set_enabled(false).unwrap();
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("disabled"))
    );
    let view = service.generative_set_enabled(true).unwrap();
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("offline"))
    );

    // 服务判未授权 → 密钥失效；换密钥后清除。
    transport.push(GenerativeSubmitOutcome::Rejected {
        code: "provider_unauthorized".to_string(),
    });
    let draft_id = prepare_erase(&service);
    let token = service
        .generative_draft_view(draft_id)
        .unwrap()
        .confirmation_token
        .unwrap();
    confirm_and_settle(&service, draft_id, token);
    let _ = service.generative_draft_view(draft_id);
    let view = service.generative_preferences().unwrap();
    assert!(!view.offline);
    assert!(view.credential_invalid);
    assert!(
        view.operations
            .iter()
            .all(|op| !op.available && op.reason == Some("credential_invalid"))
    );

    let view = service.generative_set_credential(&key('b')).unwrap();
    assert!(!view.credential_invalid);
    assert!(
        view.operations
            .iter()
            .all(|op| op.available && op.reason.is_none())
    );

    // 到达服务并成功返回 → 离线提示清除。
    transport.push(GenerativeSubmitOutcome::Rejected {
        code: "provider_unreachable".to_string(),
    });
    let draft_id = prepare_erase(&service);
    let token = service
        .generative_draft_view(draft_id)
        .unwrap()
        .confirmation_token
        .unwrap();
    confirm_and_settle(&service, draft_id, token);
    let _ = service.generative_draft_view(draft_id);
    assert!(service.generative_preferences().unwrap().offline);
    transport.push(GenerativeSubmitOutcome::Ready(
        lumicraft_service::generative::GenerativeReply {
            image_bytes: vec![1, 2, 3],
            request_id: "req-ok".to_string(),
        },
    ));
    let draft_id = prepare_erase(&service);
    let token = service
        .generative_draft_view(draft_id)
        .unwrap()
        .confirmation_token
        .unwrap();
    confirm_and_settle(&service, draft_id, token);
    let _ = service.generative_draft_view(draft_id);
    let view = service.generative_preferences().unwrap();
    assert!(!view.offline, "观察到可达响应后应清除离线提示");
    assert!(!view.credential_invalid);
    assert!(
        view.operations
            .iter()
            .all(|op| op.available && op.reason.is_none())
    );
}

#[test]
fn ordinary_repair_source_failure_does_not_transmit_or_change_generative_state() {
    // 全透明画面：普通修复找源失败（无可用供体）。
    let (service, transport, store, _root) = setup("repairsrc", false);
    service.generative_set_enabled(true).unwrap();
    service.generative_set_credential(&key('c')).unwrap();
    let calls_after_setup = store.calls();
    let item = SampledRepair {
        id: 1,
        kind: RepairKind::Point,
        enabled: true,
        strength: 1.0,
        algorithm_version: 2,
        target: RepairShape::Circle {
            center: GradientEnd { x: 20.5, y: 20.5 },
            radius: 4.0,
            feather: 0.4,
        },
        target_refine: CoverageRefine::default(),
        protection: None,
        boundary: None,
        protection_cover: None,
        donor_cover: None,
        target_anchor: GradientEnd { x: 20.5, y: 20.5 },
        source_anchor: GradientEnd { x: 20.5, y: 20.5 },
        source_mode: SourceMode::Auto,
        range_refs: Vec::new(),
    };
    let result = service.find_repair_source(&RepairSourceRequest {
        item,
        activation: service.activation_id(),
        revision: service.revision().unwrap(),
        request_id: "find-fail".to_string(),
    });
    assert!(matches!(
        result,
        Err(ServiceError::Fault("repair.no_source"))
    ));
    assert_eq!(transport.total_calls(), 0, "普通修复找源失败不得触达传输");
    assert_eq!(
        store.calls(),
        calls_after_setup,
        "找源失败不得读取或改写凭据"
    );
    // 原有编辑与生成配置保持不变，逐操作仍可用。
    let view = service.generative_preferences().unwrap();
    assert!(view.enabled && view.configured);
    assert!(
        view.operations
            .iter()
            .all(|op| op.available && op.reason.is_none())
    );
    assert_eq!(transport.total_calls(), 0);
}
