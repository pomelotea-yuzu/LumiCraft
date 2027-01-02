//! V4-24/1.2 · 修复接入生成式消除／局部替换的草稿输入：套索、画笔、保护、
//! 已确认蒙版选区与呈现帧反投经草稿准备进入冻结发送包，失败提示可执行。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    ExpansionPixels, GenerativeDraftInput, GenerativeOperation, GenerativeQueryOutcome,
    GenerativeRequest, GenerativeShapeFrame, GenerativeSubmitOutcome, GenerativeTransport,
    MemoryCredentialStore,
};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-patch-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

#[derive(Debug, Default)]
struct NoopTransport {
    calls: Mutex<usize>,
}

impl GenerativeTransport for NoopTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        *self.calls.lock().unwrap() += 1;
        GenerativeSubmitOutcome::Rejected {
            code: "unexpected_submit".to_string(),
        }
    }

    fn query(&self, _request_id: &str, _cancel: &dyn Fn() -> bool) -> GenerativeQueryOutcome {
        *self.calls.lock().unwrap() += 1;
        GenerativeQueryOutcome::Unsupported
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        *self.calls.lock().unwrap() += 1;
        Err(ServiceError::Generative("unexpected_download".to_string()))
    }
}

fn key() -> String {
    format!("sk-proj-{}", "p".repeat(32))
}

fn setup(tag: &str) -> (EditorService, Arc<NoopTransport>, PathBuf) {
    let root = dir(tag);
    let photo = root.join("photo.png");
    let image = RgbaImage::from_fn(240, 160, |x, y| {
        image::Rgba([60, (x * 2) as u8, (y * 2) as u8, 255])
    });
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(&photo, cursor.into_inner()).unwrap();
    let transport = Arc::new(NoopTransport::default());
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open(&photo).unwrap();
    service.generative_set_enabled(true).unwrap();
    service.generative_set_credential(&key()).unwrap();
    (service, transport, root)
}

fn lasso(points: &[(f32, f32)]) -> lumicraft_core::RepairShape {
    lumicraft_core::RepairShape::Area {
        components: vec![lumicraft_core::MaskComponent {
            id: 1,
            enabled: true,
            blend: lumicraft_core::BlendOp::Add,
            inverted: false,
            geometry: lumicraft_core::ComponentGeometry::Lasso {
                points: points
                    .iter()
                    .map(|(x, y)| lumicraft_core::GradientEnd { x: *x, y: *y })
                    .collect(),
                feather: 0.2,
            },
        }],
        inverted: false,
    }
}

fn brush(paths: &[&[(f32, f32)]], radius: f32) -> lumicraft_core::RepairShape {
    lumicraft_core::RepairShape::Brush {
        strokes: vec![lumicraft_core::BrushStroke {
            erase: false,
            radius,
            feather: 0.4,
            paths: paths
                .iter()
                .map(|path| {
                    path.iter()
                        .map(|(x, y)| lumicraft_core::GradientEnd { x: *x, y: *y })
                        .collect()
                })
                .collect(),
        }],
    }
}

fn input(operation: GenerativeOperation, description: &str) -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation,
        description: description.to_string(),
        mask_png_base64: None,
        protect_png_base64: None,
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: Some(4),
        expand: None,
        inner_seam: None,
        subject_node_id: None,
        mask_object_id: None,
    }
}

fn decode_mask(service: &EditorService, draft_id: u64) -> RgbaImage {
    let bytes = service.generative_draft_preview_mask(draft_id).unwrap();
    image::load_from_memory(&bytes).unwrap().to_rgba8()
}

#[test]
fn lasso_brush_protection_and_text_enter_draft_without_sending() {
    let (service, transport, _root) = setup("shapes");

    // 套索目标（O 坐标）：矩形 (80,60)-(140,100)；消除允许空文字。
    let mut erase = input(GenerativeOperation::Erase, "");
    erase.target_shape = Some(lasso(&[
        (80.0, 60.0),
        (140.0, 60.0),
        (140.0, 100.0),
        (80.0, 100.0),
    ]));
    let view = service.generative_draft_prepare(erase.clone()).unwrap();
    assert_eq!(view.operation, GenerativeOperation::Erase);
    assert!(view.send.has_image && view.send.has_mask);
    assert_eq!(view.description, "");
    assert!(
        view.prompt
            .contains("Remove the content in the transparent mask area"),
        "消除显示服务实际收到的提示词：{}",
        view.prompt
    );
    let mask = decode_mask(&service, view.draft_id);
    let rect = view.send.sent_rect_on_original.unwrap();
    // 目标中心在发送蒙版上应透明（可编辑），远离目标的角应不透明。
    let to_request = |ox: u32, oy: u32| {
        let px = ((f64::from(ox - rect.x) / f64::from(rect.width)) * f64::from(mask.width()))
            .round() as u32;
        let py = ((f64::from(oy - rect.y) / f64::from(rect.height)) * f64::from(mask.height()))
            .round() as u32;
        mask.get_pixel(px.min(mask.width() - 1), py.min(mask.height() - 1))
    };
    assert!(to_request(110, 80)[3] < 128, "目标中心应可编辑");
    assert!(to_request(rect.x, rect.y)[3] > 200, "裁区角落应保留");
    assert_eq!(*transport.calls.lock().unwrap(), 0, "准备草稿不得外发");

    // 局部替换要求文字；给齐文字后可准备，画笔目标进入同一蒙版。
    let mut replace = input(GenerativeOperation::Replace, "");
    replace.target_shape = Some(brush(&[&[(70.5, 70.5), (110.5, 80.5)]], 6.0));
    let err = service
        .generative_draft_prepare(replace.clone())
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.description_required");
    replace.description = "replace with a red apple".to_string();
    let view = service.generative_draft_prepare(replace).unwrap();
    assert!(view.prompt.contains("replace with a red apple"));
    let mask = decode_mask(&service, view.draft_id);
    assert!(
        mask.pixels().any(|pixel| pixel[3] < 128),
        "画笔目标应有可编辑像素"
    );

    // 保护形状完全覆盖目标：留在草稿阶段报告并提示调整选区或保护。
    let mut guarded = input(GenerativeOperation::Erase, "");
    guarded.target_shape = Some(lasso(&[
        (90.0, 70.0),
        (120.0, 70.0),
        (120.0, 95.0),
        (90.0, 95.0),
    ]));
    guarded.protect_shape = Some(brush(
        &[
            &[(70.5, 60.5), (140.5, 60.5)],
            &[(70.5, 80.5), (140.5, 80.5)],
            &[(70.5, 100.5), (140.5, 100.5)],
        ],
        20.0,
    ));
    let err = service.generative_draft_prepare(guarded).unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.mask_empty_protected");
    // 部分保护仍可准备（保护扣除后剩余可编辑目标）。
    let mut partial = input(GenerativeOperation::Erase, "");
    partial.target_shape = Some(lasso(&[
        (80.0, 60.0),
        (140.0, 60.0),
        (140.0, 100.0),
        (80.0, 100.0),
    ]));
    partial.protect_shape = Some(brush(&[&[(80.5, 60.5), (80.5, 100.5)]], 4.0));
    let view = service.generative_draft_prepare(partial).unwrap();
    assert!(view.status.can_confirm);
    assert_eq!(*transport.calls.lock().unwrap(), 0, "全程未触发外部传输");
}

#[test]
fn presented_frame_scale_inverse_projects_into_draft_and_rejects_invalid_frame() {
    let (service, transport, _root) = setup("frame");
    // 呈现帧为 O 的两倍（缩小预览）：中心圆在呈现帧 (240,160) → O (120,80)。
    let mut scaled = input(GenerativeOperation::Erase, "remove");
    scaled.target_shape = Some(lumicraft_core::RepairShape::Circle {
        center: lumicraft_core::GradientEnd { x: 240.0, y: 160.0 },
        radius: 20.0,
        feather: 0.2,
    });
    scaled.shape_frame = Some(GenerativeShapeFrame {
        width: 480,
        height: 320,
        rotation_degrees: 0.0,
        includes_expansion: false,
    });
    let view = service.generative_draft_prepare(scaled).unwrap();
    let rect = view.send.sent_rect_on_original.unwrap();
    // O 中心 (120,80) 位于发送裁区内且可编辑。
    assert!(rect.x <= 120 && rect.y <= 80);
    assert!(120 < rect.x + rect.width && 80 < rect.y + rect.height);
    let mask = decode_mask(&service, view.draft_id);
    let px = ((f64::from(120 - rect.x) / f64::from(rect.width)) * f64::from(mask.width())).round()
        as u32;
    let py = ((f64::from(80 - rect.y) / f64::from(rect.height)) * f64::from(mask.height())).round()
        as u32;
    assert!(mask.get_pixel(px.min(mask.width() - 1), py.min(mask.height() - 1))[3] < 128);

    // 非法帧尺寸与旋转值：稳定原因码。
    let mut invalid = input(GenerativeOperation::Erase, "remove");
    invalid.target_shape = Some(lasso(&[(1.0, 1.0), (10.0, 1.0), (10.0, 10.0)]));
    invalid.shape_frame = Some(GenerativeShapeFrame {
        width: 0,
        height: 100,
        rotation_degrees: 0.0,
        includes_expansion: false,
    });
    let err = service.generative_draft_prepare(invalid).unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.shape_frame_invalid");

    // 无生效扩图时 includes_expansion 不引入额外偏移：形状按 O 坐标正常准备。
    let mut plain = input(GenerativeOperation::Erase, "remove");
    plain.target_shape = Some(lasso(&[(100.0, 70.0), (120.0, 70.0), (120.0, 90.0)]));
    plain.shape_frame = Some(GenerativeShapeFrame {
        width: 240,
        height: 160,
        rotation_degrees: 0.0,
        includes_expansion: true,
    });
    assert!(
        service
            .generative_draft_prepare(plain)
            .unwrap()
            .status
            .can_confirm
    );
    assert_eq!(*transport.calls.lock().unwrap(), 0);
}

#[test]
fn confirmed_selection_reference_and_unsupported_operations_report_stably() {
    let (service, _transport, _root) = setup("selection");
    let mut missing = input(GenerativeOperation::Erase, "remove");
    missing.target_mask_id = Some(99);
    let err = service.generative_draft_prepare(missing).unwrap_err();
    assert_eq!(
        err.stable_code(),
        "service.generative.mask_selection_missing"
    );

    let mut outpaint = input(GenerativeOperation::Outpaint, "extend");
    outpaint.expand = Some(ExpansionPixels {
        left: 8,
        right: 0,
        top: 0,
        bottom: 0,
    });
    outpaint.target_shape = Some(lasso(&[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0)]));
    let err = service.generative_draft_prepare(outpaint).unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.shape_unsupported");

    // 无目标和空描述之外的输入问题：无目标时报告 mask_empty。
    let blank = input(GenerativeOperation::Erase, "remove");
    let err = service.generative_draft_prepare(blank).unwrap_err();
    assert_eq!(err.stable_code(), "service.generative.mask_required");
}
