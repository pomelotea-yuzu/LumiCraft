//! V3-25/1.3 · 发送包：实际作品提取、缩放去元数据、映射预览与一次性确认。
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

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::generative::{
    ExpansionPixels, GenerativeDraftInput, GenerativeOperation, GenerativeReply, GenerativeRequest,
    GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, ParamValue, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-send-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn write_png(image: &RgbaImage, path: &std::path::Path) {
    let mut cursor = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.clone())
        .write_to(&mut cursor, ImageFormat::Png)
        .unwrap();
    std::fs::write(path, cursor.into_inner()).unwrap();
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
struct ReadyTransport;

impl GenerativeTransport for ReadyTransport {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: vec![1, 2, 3],
            request_id: "req-test".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(tag: &str, width: u32, height: u32) -> (EditorService, PathBuf) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let image = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            (x * 255 / width.max(1)) as u8,
            (y * 255 / height.max(1)) as u8,
            96,
            255,
        ])
    });
    write_png(&image, &src);
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(Arc::new(ReadyTransport));
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root)
}

fn assert_png_has_no_metadata(bytes: &[u8]) {
    for chunk in [b"eXIf", b"tEXt", b"iTXt", b"zTXt"] {
        assert!(
            !bytes.windows(4).any(|window| window == chunk),
            "PNG 不应携带 {:?} 块",
            String::from_utf8_lossy(chunk)
        );
    }
}

#[test]
fn partial_crop_preview_mapping_and_one_time_confirmation() {
    let (service, _root) = setup("crop", 300, 200);
    let revision_before = service.revision().unwrap();
    let document_before = service.document().unwrap();

    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign".to_string(),
            mask_png_base64: Some(mask_png_base64(300, 200, (120, 80, 40, 30))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(8),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    assert_eq!(view.operation, GenerativeOperation::Erase);
    assert_eq!(view.baseline_revision, revision_before);
    assert!(view.confirmation_token.is_some());
    assert!(!view.confirmed);
    let send = &view.send;
    assert_eq!(send.request_kind, "image_edit");
    assert_eq!(send.scope_kind, "crop");
    assert_eq!(send.provider, "OpenAI GPT Image API");
    assert_eq!(send.model, "gpt-image-2.5-sunburst");
    assert_eq!(send.quality, "medium");
    assert!(send.has_image && send.has_mask);
    assert_eq!(send.original_width, 300);
    assert_eq!(send.original_height, 200);
    assert_eq!(send.final_width, 300);
    assert_eq!(send.final_height, 200);
    assert_eq!(send.original_offset_x, 0);
    assert_eq!(send.original_offset_y, 0);
    assert_eq!(send.image_width, 1024);
    assert_eq!(send.image_height, 1024);
    assert_eq!(send.mask_width, 1024);
    assert_eq!(send.mask_height, 1024);
    assert_eq!(send.size, "1024x1024");
    assert!(send.sent_pixel_fraction < 0.75);
    assert!(send.scope_note.contains("局部区域"));
    assert!(send.prompt.contains("remove the sign"));
    assert_eq!(send.image_digest.len(), 64);
    assert_eq!(send.mask_digest.len(), 64);
    assert_eq!(send.package_digest.len(), 64);
    assert!(send.cost.low_usd > 0.0 && send.cost.high_usd > send.cost.low_usd);
    assert!(send.cost.note.contains("失败"));
    assert!(send.data_use.contains("训练"));
    assert!(send.retention.contains("30"));
    assert!(send.provenance.contains("C2PA"));
    assert!(send.purpose.contains("生成式消除"));

    let rect = send.sent_rect_on_original.unwrap();
    assert!(rect.x <= 120 && rect.y <= 80);

    let image_bytes = service
        .generative_draft_preview_image(view.draft_id)
        .unwrap();
    assert_png_has_no_metadata(&image_bytes);
    let decoded = image::load_from_memory(&image_bytes).unwrap().to_rgba8();
    assert_eq!(decoded.dimensions(), (1024, 1024));
    let corner = decoded.get_pixel(4, 4);
    assert_eq!(corner[3], 255);

    let mask_bytes = service
        .generative_draft_preview_mask(view.draft_id)
        .unwrap();
    assert_png_has_no_metadata(&mask_bytes);
    let mask = image::load_from_memory(&mask_bytes).unwrap().to_rgba8();
    assert_eq!(mask.dimensions(), (1024, 1024));
    let map_x = |ox: u32| (f64::from(ox - rect.x) / f64::from(rect.width) * 1024.0).round() as u32;
    let map_y = |oy: u32| (f64::from(oy - rect.y) / f64::from(rect.height) * 1024.0).round() as u32;
    let target_center = mask.get_pixel(map_x(140).min(1023), map_y(95).min(1023));
    assert!(target_center[3] < 8, "目标应透明：{target_center:?}");
    let keep_corner = mask.get_pixel(map_x(rect.x + 2).min(1023), map_y(rect.y + 2).min(1023));
    assert!(keep_corner[3] > 240, "保留区应不透明：{keep_corner:?}");

    let token = view.confirmation_token.unwrap();
    let error = service
        .generative_send_confirm(view.draft_id, token + 999)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");

    // 取消确认：清除令牌，旧令牌不可再用；不产生任何编辑修订。
    let cancelled = service
        .generative_draft_cancel_confirmation(view.draft_id)
        .unwrap();
    assert_eq!(cancelled.confirmation_token, None);
    assert!(!cancelled.confirmed);
    let error = service
        .generative_send_confirm(view.draft_id, token)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");

    // 重新准备生成新令牌；旧令牌失效，新令牌一次消费。
    let second = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove the sign".to_string(),
            mask_png_base64: Some(mask_png_base64(300, 200, (120, 80, 40, 30))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(8),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    assert!(second.draft_id > view.draft_id);
    assert_ne!(second.confirmation_token, Some(token));
    let new_token = second.confirmation_token.unwrap();
    let error = service
        .generative_send_confirm(view.draft_id, token)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");

    let receipt = service
        .generative_send_confirm(second.draft_id, new_token)
        .unwrap();
    assert!(receipt.confirmed);
    assert_eq!(receipt.package_digest, second.send.package_digest);
    assert_eq!(receipt.operation, GenerativeOperation::Erase);
    assert!(receipt.has_image && receipt.has_mask);
    assert_eq!(service.revision().unwrap(), revision_before);
    assert_eq!(
        serde_json::to_value(service.document().unwrap()).unwrap(),
        serde_json::to_value(&document_before).unwrap()
    );
    let error = service
        .generative_send_confirm(second.draft_id, new_token)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");
}

#[test]
fn background_draft_is_text_only_without_pixels_or_mask() {
    let (service, _root) = setup("background", 300, 200);
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Background,
            description: "a quiet beach at dusk".to_string(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: None,
            inner_seam: None,
            subject_node_id: Some(2),
            mask_object_id: None,
        })
        .unwrap();
    let send = &view.send;
    assert_eq!(send.request_kind, "text_only");
    assert_eq!(send.scope_kind, "text_only");
    assert!(!send.has_image && !send.has_mask);
    assert_eq!(send.image_digest, "");
    assert_eq!(send.mask_digest, "");
    assert_eq!(send.size, "1536x1024");
    assert!(send.scope_note.contains("不发送照片"));
    assert_eq!(send.prompt, "a quiet beach at dusk");
    assert_eq!(view.prompt, "a quiet beach at dusk");
    assert!(send.purpose.contains("生成背景"));
    let error = service
        .generative_draft_preview_image(view.draft_id)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.no_send_image");
    let error = service
        .generative_draft_preview_mask(view.draft_id)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.no_send_mask");
    let receipt = service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    assert_eq!(receipt.request_kind, "text_only");
    assert!(!receipt.has_image && !receipt.has_mask);
}

#[test]
fn outpaint_package_reports_expanded_canvas_offsets_and_seam_mask() {
    let (service, _root) = setup("outpaint", 300, 200);
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Outpaint,
            description: String::new(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: Some(ExpansionPixels {
                left: 100,
                top: 50,
                right: 0,
                bottom: 0,
            }),
            inner_seam: Some(10),
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    let send = &view.send;
    assert_eq!(send.scope_kind, "expanded_canvas");
    assert_eq!(send.final_width, 400);
    assert_eq!(send.final_height, 250);
    assert_eq!(send.original_offset_x, 100);
    assert_eq!(send.original_offset_y, 50);
    assert_eq!(send.original_width, 300);
    assert_eq!(send.original_height, 200);
    assert_eq!(send.size, "1536x1024");
    assert!(send.scope_note.contains("新画幅 400×250"));
    assert!(send.scope_note.contains("偏移 (100, 50)"));

    let mask = image::load_from_memory(
        &service
            .generative_draft_preview_mask(view.draft_id)
            .unwrap(),
    )
    .unwrap()
    .to_rgba8();
    let scale_x: f64 = 1536.0 / 400.0;
    let scale_y: f64 = 1024.0 / 250.0;
    let ox = (100.0 * scale_x).round() as u32;
    let oy = (50.0 * scale_y).round() as u32;
    let box_w = (300.0 * scale_x).round() as u32;
    let box_h = (200.0 * scale_y).round() as u32;
    // 左侧新增区域中心可生成（透明）；原画面中心保留（不透明）。
    assert_eq!(mask.get_pixel(ox / 2, oy + box_h / 2)[3], 0);
    assert_eq!(mask.get_pixel(ox + box_w / 2, oy + box_h / 2)[3], 255);
    // 内侧接缝带（原画幅左边缘 10px 映射到请求网格）透明，深部不透明。
    let seam_x = (10.0 * scale_x).round() as u32;
    assert!(seam_x >= 2);
    assert_eq!(mask.get_pixel(ox + 1, oy + box_h / 2)[3], 0);
    assert_eq!(mask.get_pixel(ox + seam_x + 4, oy + box_h / 2)[3], 255);

    let image = image::load_from_memory(
        &service
            .generative_draft_preview_image(view.draft_id)
            .unwrap(),
    )
    .unwrap()
    .to_rgba8();
    let inner = image.get_pixel(ox + box_w / 2, oy + box_h / 2);
    assert_eq!(inner[3], 255);
    assert_eq!(image.get_pixel(0, 0)[3], 255, "扩图请求画布以边缘延伸填充");
}

#[test]
fn invalid_inputs_and_stale_drafts_are_rejected() {
    let (service, _root) = setup("invalid", 200, 160);
    let error = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Replace,
            description: "   ".to_string(),
            mask_png_base64: Some(mask_png_base64(200, 160, (20, 20, 20, 20))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.generative.description_required"
    );

    let error = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: String::new(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.mask_required");

    let error = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: String::new(),
            mask_png_base64: Some(mask_png_base64(100, 80, (10, 10, 20, 20))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.mask_size");

    let error = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Outpaint,
            description: String::new(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: Some(ExpansionPixels::default()),
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.expand_empty");

    // 准备好的草稿在确认编辑变化后过期；确认被拒且不写入历史。
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: String::new(),
            mask_png_base64: Some(mask_png_base64(200, 160, (60, 60, 30, 30))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    service
        .set_param("tone.contrast", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    let error = service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_confirmation");
    let error = service.generative_draft_view(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");

    // 停用服务会让尚未提交的草稿与确认失效。
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: String::new(),
            mask_png_base64: Some(mask_png_base64(200, 160, (60, 60, 30, 30))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    service.generative_set_enabled(false).unwrap();
    let error = service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap_err();
    // 确认先重查服务启用状态：停用先发生时报 disabled（与 confirm_acceptance 同口径）。
    assert_eq!(error.stable_code(), "service.generative.disabled");
    let error = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: String::new(),
            mask_png_base64: Some(mask_png_base64(200, 160, (60, 60, 30, 30))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.disabled");
}
