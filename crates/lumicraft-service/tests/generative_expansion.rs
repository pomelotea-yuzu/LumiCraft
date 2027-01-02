//! V3-25/2.4 · 生成式扩图：四侧扩展、最终画幅、原画面保留、跨接缝预览、
//! 先补片后扩展的取样叠放与停用/替换恢复。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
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
use lumicraft_core::{PixelRegion, RenderTarget};
use lumicraft_service::generative::{
    ExpansionPixels, GenerativeDraftInput, GenerativeDraftView, GenerativeOperation,
    GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport,
    MemoryCredentialStore,
};
use lumicraft_service::{
    EditorService, ExportSpec, ExportStart, OutputFormat, PreviewDecision, SaveState, ServiceError,
    ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-exp-{tag}-{}-{n}",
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

fn solid_png(width: u32, height: u32, color: [u8; 3]) -> Vec<u8> {
    encode_png(&RgbaImage::from_pixel(
        width,
        height,
        image::Rgba([color[0], color[1], color[2], 255]),
    ))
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
    base64::engine::general_purpose::STANDARD.encode(encode_png(&image))
}

#[derive(Debug, Default)]
struct CandidateQueue {
    candidates: Mutex<VecDeque<Vec<u8>>>,
    requests: Mutex<Vec<(String, bool, bool)>>,
}

impl CandidateQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn push(&self, png: Vec<u8>) {
        self.candidates.lock().unwrap().push_back(png);
    }

    fn requests(&self) -> Vec<(String, bool, bool)> {
        self.requests.lock().unwrap().clone()
    }
}

impl GenerativeTransport for CandidateQueue {
    fn submit(
        &self,
        request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.requests.lock().unwrap().push((
            request.prompt.clone(),
            request.image_png.is_some(),
            request.mask_png.is_some(),
        ));
        let Some(png) = self.candidates.lock().unwrap().pop_front() else {
            return GenerativeSubmitOutcome::Rejected {
                code: "candidate_queue_empty".to_string(),
            };
        };
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: png,
            request_id: "req-exp".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(tag: &str, photo: &RgbaImage) -> (EditorService, PathBuf, PathBuf, Arc<CandidateQueue>) {
    let root = dir(tag);
    let src = root.join("photo.png");
    std::fs::write(&src, encode_png(photo)).unwrap();
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    let transport = CandidateQueue::new();
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&src)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, src, transport)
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
    panic!("候选未到达");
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

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 120,
        height: 80,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn preview_frame(service: &EditorService, seq: u64, target: RenderTarget) -> (u32, u32, Vec<u8>) {
    let decision = service
        .request_preview(seq, viewport(), target)
        .expect("请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("预览执行应成功");
    let completion = service.complete_preview(task.token, Ok(frame.clone()));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, lumicraft_service::PreviewEvent::FrameAccepted(_))),
        "同上下文帧必须被接纳"
    );
    (
        frame.pixels.width,
        frame.pixels.height,
        frame.pixels.rgba.clone(),
    )
}

fn export_png(service: &EditorService, path: &std::path::Path) -> RgbaImage {
    let snapshot = service.committed().expect("确认快照");
    let task = match service
        .submit_export(ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: path.to_path_buf(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("首个导出应被接纳"),
    };
    service.run_export(task.id).unwrap();
    image::open(path).unwrap().to_rgba8()
}

fn outpaint_input(
    description: &str,
    expand: ExpansionPixels,
    inner_seam: u32,
) -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation: GenerativeOperation::Outpaint,
        description: description.to_string(),
        mask_png_base64: None,
        protect_png_base64: None,
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: None,
        expand: Some(expand),
        inner_seam: Some(inner_seam),
        subject_node_id: None,
        mask_object_id: None,
    }
}

fn is_green(pixel: [u8; 4]) -> bool {
    pixel[1] > 150 && pixel[0] < 80 && pixel[3] == 255
}

#[test]
fn outpaint_unequal_offsets_keep_original_alpha_and_match_views_export_and_reopen() {
    let photo = RgbaImage::from_fn(64, 64, |x, y| {
        if (20..30).contains(&x) && (20..30).contains(&y) {
            image::Rgba([0, 0, 0, 0])
        } else {
            image::Rgba([60, 90, 120, 255])
        }
    });
    let (service, root, src, transport) = setup("views", &photo);
    let baseline = service.export_preview(true).unwrap();
    assert_eq!((baseline.width, baseline.height), (64, 64));
    assert_eq!(pixel(&baseline.rgba, 64, 25, 25)[3], 0, "原始透明留白");
    let revision_before = service.revision().unwrap();

    let expand = ExpansionPixels {
        left: 10,
        top: 4,
        right: 3,
        bottom: 6,
    };
    let view = service
        .generative_draft_prepare(outpaint_input("extend calm sea", expand, 0))
        .unwrap();
    assert_eq!(view.send.scope_kind, "expanded_canvas");
    assert_eq!(view.send.original_width, 64);
    assert_eq!(view.send.original_height, 64);
    assert_eq!(view.send.final_width, 77);
    assert_eq!(view.send.final_height, 74);
    assert_eq!(view.send.original_offset_x, 10);
    assert_eq!(view.send.original_offset_y, 4);
    assert_eq!(view.send.size, "1024x1024");
    assert!(view.send.scope_note.contains("左10 上4 右3 下6"));
    let error = service
        .generative_adopt_expansion(view.draft_id)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.no_candidate");

    transport.push(solid_png(1024, 1024, [0, 200, 120]));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(&service, view.draft_id);
    assert!(ready.status.candidate_ready);
    assert!(
        service
            .generative_candidate_image(view.draft_id)
            .unwrap()
            .starts_with(b"\x89PNG")
    );
    assert_eq!(
        transport.requests(),
        vec![(
            "Extend the image naturally into the transparent mask area. Continue existing lines, perspective and textures seamlessly. Preserve all content outside the transparent mask unchanged. Additional instruction: extend calm sea".to_string(),
            true,
            true
        )]
    );

    let adopted = service.generative_adopt_expansion(view.draft_id).unwrap();
    assert_eq!(adopted.revision, revision_before + 1);
    assert_eq!((adopted.original_width, adopted.original_height), (64, 64));
    assert_eq!((adopted.final_width, adopted.final_height), (77, 74));
    assert_eq!((adopted.offset_x, adopted.offset_y), (10, 4));
    assert_eq!(
        (adopted.left, adopted.top, adopted.right, adopted.bottom),
        (10, 4, 3, 6)
    );
    assert_eq!(adopted.inner_seam, 0);
    assert!(!adopted.replaced);
    assert_ne!(adopted.content_id, "");
    let segment = service.document().unwrap().generative.unwrap();
    let expansion = segment.expansion.clone().unwrap();
    assert!(expansion.enabled);
    assert_eq!(expansion.object_id, adopted.object_id);
    assert_eq!(expansion.content_id, adopted.content_id);
    assert_eq!(
        (
            expansion.left,
            expansion.top,
            expansion.right,
            expansion.bottom
        ),
        (10, 4, 3, 6)
    );
    assert_eq!(
        (expansion.basis.o_width, expansion.basis.o_height),
        (64, 64)
    );
    let error = service.generative_draft_view(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");

    let full = service.export_preview(true).unwrap();
    assert_eq!((full.width, full.height), (77, 74));
    assert!(!full.opaque, "保留原透明留白时成片带 alpha");
    // 原画面按偏移 (10,4) 原样保留：不透明点与透明留白都不变。
    assert_eq!(
        pixel(&full.rgba, 77, 10 + 5, 4 + 5),
        pixel(&baseline.rgba, 64, 5, 5)
    );
    assert_eq!(pixel(&full.rgba, 77, 10 + 25, 4 + 25)[3], 0);
    // 四侧新增区域为候选不透明图像。
    for (x, y) in [(0, 0), (9, 40), (40, 0), (76, 10), (40, 73), (76, 73)] {
        let sample = pixel(&full.rgba, 77, x, y);
        assert!(
            is_green(sample),
            "新增区域 ({x},{y}) 应为候选色：{sample:?}"
        );
    }

    // 100% 预览跨接缝取片：尺寸为请求窗口，像素与全尺寸成片逐位一致。
    let region = PixelRegion {
        x: 4,
        y: 18,
        width: 20,
        height: 14,
    };
    let (rw, rh, tile) = preview_frame(&service, 1, RenderTarget::Region(region));
    assert_eq!((rw, rh), (20, 14));
    for py in 0..14 {
        for px in 0..20 {
            let expected = pixel(&full.rgba, 77, region.x + px, region.y + py);
            let actual = pixel(&tile, 20, px, py);
            assert_eq!(actual, expected, "100% 跨缝取片 ({px},{py}) 应与全尺寸一致");
        }
    }

    // 适窗预览基于最终画幅：等比缩进 40×40，左上新增区域保持候选色，O 位置右移。
    let fit = RenderTarget::Fit {
        width: 40,
        height: 40,
    };
    let expected_fit = lumicraft_core::target_extent((77, 74), &fit);
    let (fw, fh, fit_rgba) = preview_frame(&service, 2, fit);
    assert_eq!((fw, fh), expected_fit);
    let left_new = pixel(&fit_rgba, fw, 0, fh / 2);
    assert!(
        left_new[1] > 140 && left_new[0] < 100,
        "适窗左侧应为新增底图：{left_new:?}"
    );
    let inside_original = pixel(&fit_rgba, fw, 30, 30);
    assert!(
        (i32::from(inside_original[0]) - 60).abs() < 40
            && (i32::from(inside_original[2]) - 120).abs() < 40,
        "适窗应保留原画面位置与颜色：{inside_original:?}"
    );

    // PNG 成片：最终尺寸、原像素与透明留白保留。
    let png_path = root.join("expanded.png");
    let exported = export_png(&service, &png_path);
    assert_eq!((exported.width(), exported.height()), (77, 74));
    assert!(is_green(exported.get_pixel(0, 0).0));
    let mapped = exported.get_pixel(15, 9).0;
    let base_pixel = pixel(&baseline.rgba, 64, 5, 5);
    assert_eq!(mapped, base_pixel, "导出保持原画面像素");
    assert_eq!(exported.get_pixel(35, 29).0[3], 0, "导出保留原画幅透明留白");

    // 撤销恢复原尺寸与画面；重做恢复扩展。
    service.undo().unwrap();
    let undone = service.export_preview(true).unwrap();
    assert_eq!((undone.width, undone.height), (64, 64));
    assert_eq!(undone.rgba, baseline.rgba);
    service.redo().unwrap();
    let redone = service.export_preview(true).unwrap();
    assert_eq!((redone.width, redone.height), (77, 74));
    assert_eq!(redone.rgba, full.rgba);

    // 停用后恢复原画幅，重新启用恢复扩展。
    let mut segment = service.document().unwrap().generative.unwrap();
    segment.expansion.as_mut().unwrap().enabled = false;
    service.set_generative_segment(Some(segment)).unwrap();
    service.commit().unwrap();
    let disabled = service.export_preview(true).unwrap();
    assert_eq!((disabled.width, disabled.height), (64, 64));
    assert_eq!(disabled.rgba, baseline.rgba);
    let mut segment = service.document().unwrap().generative.unwrap();
    segment.expansion.as_mut().unwrap().enabled = true;
    service.set_generative_segment(Some(segment)).unwrap();
    service.commit().unwrap();
    let enabled = service.export_preview(true).unwrap();
    assert_eq!((enabled.width, enabled.height), (77, 74));
    assert_eq!(enabled.rgba, full.rgba);

    // 断网重开：扩展对象随版本恢复，仍可离线预览成片。
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    let workspace = root.join("data").join("workspace");
    service.close_archive().unwrap();
    drop(service);
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open_group(std::slice::from_ref(&src)).unwrap();
    let reopened_preview = reopened.export_preview(true).unwrap();
    assert_eq!((reopened_preview.width, reopened_preview.height), (77, 74));
    assert_eq!(reopened_preview.rgba, full.rgba);
    let reopened_segment = reopened.document().unwrap().generative.unwrap();
    assert_eq!(
        reopened_segment.expansion.unwrap().object_id,
        adopted.object_id
    );
}

#[test]
fn patch_is_sampled_before_outpaint_and_expansion_blends_seam_over_patch() {
    let photo = RgbaImage::from_pixel(64, 64, image::Rgba([90, 110, 130, 255]));
    let (service, _root, _src, transport) = setup("seam", &photo);

    // 先采用一项补片：覆盖左侧 O 区域，供后续扩图取样并验证叠放顺序。
    let patch_view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove stripe".to_string(),
            mask_png_base64: Some(mask_png_base64(64, 64, (2, 26, 12, 12))),
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: Some(2),
            expand: None,
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    transport.push(solid_png(1024, 1024, [255, 0, 0]));
    service
        .generative_send_confirm(patch_view.draft_id, patch_view.confirmation_token.unwrap())
        .unwrap();
    let _ready = wait_candidate(&service, patch_view.draft_id);
    let patch_adopt = service.generative_adopt_patch(patch_view.draft_id).unwrap();
    assert_eq!(patch_adopt.patch_id, "g1");
    let patched = service.export_preview(true).unwrap();
    assert_eq!((patched.width, patched.height), (64, 64));
    let red = pixel(&patched.rgba, 64, 8, 32);
    assert!(red[0] > 200 && red[1] < 60, "补片应写入 O：{red:?}");

    // 扩图草稿读取扩展前的 O（已含补片）作为发送上下文。
    let expand = ExpansionPixels {
        left: 8,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let view = service
        .generative_draft_prepare(outpaint_input("extend left", expand, 4))
        .unwrap();
    assert_eq!(view.send.original_width, 64);
    assert_eq!(view.send.final_width, 72);
    assert_eq!(view.send.original_offset_x, 8);
    let sent = image::load_from_memory(
        &service
            .generative_draft_preview_image(view.draft_id)
            .unwrap(),
    )
    .unwrap()
    .to_rgba8();
    assert_eq!((sent.width(), sent.height()), (1024, 1024));
    let red_pixels = sent
        .pixels()
        .filter(|pixel| pixel[0] > 150 && pixel[1] < 80 && pixel[2] < 80)
        .count();
    assert!(red_pixels > 100, "扩图发送上下文应包含先采用的补片像素");
    transport.push(solid_png(1024, 1024, [0, 200, 120]));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let _ready = wait_candidate(&service, view.draft_id);
    let adopted = service.generative_adopt_expansion(view.draft_id).unwrap();
    assert_eq!((adopted.final_width, adopted.final_height), (72, 64));
    assert_eq!((adopted.offset_x, adopted.offset_y), (8, 0));
    assert_eq!(adopted.inner_seam, 4);
    assert!(!adopted.replaced);
    let segment = service.document().unwrap().generative.unwrap();
    assert_eq!(segment.patches.len(), 1, "补片保留");

    let full = service.export_preview(true).unwrap();
    assert_eq!((full.width, full.height), (72, 64));
    // 新增区域为候选色。
    let new_area = pixel(&full.rgba, 72, 2, 32);
    assert!(is_green(new_area), "左侧新增区域应为绿色：{new_area:?}");
    // 接缝内侧按权重混入：O 左边界覆盖 1，向内逐像素递减，接缝带外保持补片红。
    let boundary = pixel(&full.rgba, 72, 8, 32);
    assert!(is_green(boundary), "边界像素应完全混入扩展：{boundary:?}");
    let blend = pixel(&full.rgba, 72, 9, 32);
    assert!(
        blend[0] > 40 && blend[0] < 220 && blend[1] > 60 && blend[1] < 220,
        "内侧接缝应部分融合补片红与扩展绿：{blend:?}"
    );
    let outside_seam = pixel(&full.rgba, 72, 12, 32);
    assert!(
        outside_seam[0] > 200 && outside_seam[1] < 60,
        "接缝带外保留补片像素：{outside_seam:?}"
    );
    let inside_patch = pixel(&full.rgba, 72, 8 + 8, 32);
    assert!(
        inside_patch[0] > 200 && inside_patch[1] < 60,
        "补片其余区域保留"
    );
    // 接缝内侧原画面 alpha 不变。
    assert_eq!(boundary[3], 255);
    assert_eq!(blend[3], 255);

    // 调整外框时以扩展前画幅重新预览并替换旧扩展。
    let second = service
        .generative_draft_prepare(outpaint_input(
            "extend right",
            ExpansionPixels {
                left: 0,
                top: 0,
                right: 6,
                bottom: 0,
            },
            0,
        ))
        .unwrap();
    assert_eq!(second.send.original_width, 64);
    assert_eq!(second.send.final_width, 70);
    assert_eq!(second.send.original_offset_x, 0);
    transport.push(solid_png(1024, 1024, [20, 50, 220]));
    service
        .generative_send_confirm(second.draft_id, second.confirmation_token.unwrap())
        .unwrap();
    let _ready = wait_candidate(&service, second.draft_id);
    let replaced = service.generative_adopt_expansion(second.draft_id).unwrap();
    assert!(replaced.replaced);
    assert_eq!((replaced.final_width, replaced.final_height), (70, 64));
    let segment = service.document().unwrap().generative.unwrap();
    assert_eq!(segment.patches.len(), 1);
    assert_eq!(segment.patches[0].id, "g1");
    let expansion = segment.expansion.unwrap();
    assert_eq!(
        (
            expansion.left,
            expansion.top,
            expansion.right,
            expansion.bottom
        ),
        (0, 0, 6, 0)
    );
    let final_preview = service.export_preview(true).unwrap();
    assert_eq!((final_preview.width, final_preview.height), (70, 64));
    let right_new = pixel(&final_preview.rgba, 70, 67, 32);
    assert!(
        right_new[2] > 160 && right_new[0] < 80,
        "右侧新增区域应为候选蓝：{right_new:?}"
    );
    let kept_patch = pixel(&final_preview.rgba, 70, 8, 32);
    assert!(
        kept_patch[0] > 200 && kept_patch[1] < 60,
        "替换扩展后原补片仍在 O 原位生效：{kept_patch:?}"
    );
}

#[test]
fn outpaint_dimension_overflow_and_excessive_canvas_are_rejected() {
    let photo = RgbaImage::from_pixel(64, 64, image::Rgba([90, 110, 130, 255]));
    let (service, _root, _src, _transport) = setup("overflow", &photo);
    let error = service
        .generative_draft_prepare(outpaint_input(
            "huge",
            ExpansionPixels {
                left: u32::MAX,
                top: 0,
                right: 1,
                bottom: 0,
            },
            0,
        ))
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.expand_overflow");
    let error = service
        .generative_draft_prepare(outpaint_input(
            "too large",
            ExpansionPixels {
                left: 100_000,
                top: 100_000,
                right: 0,
                bottom: 0,
            },
            0,
        ))
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.expand_too_large");
}
