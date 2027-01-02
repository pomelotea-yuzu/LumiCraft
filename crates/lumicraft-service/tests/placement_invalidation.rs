//! V3-25/3.2 · 空间关系变更：受影响项预览停用、确认与停用同一步、撤销还原、
//! 调色后固定像素保持，以及预设仅复用现有参数内容。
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
use lumicraft_core::{
    CropRect, LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    PixelRegion, RenderTarget,
};
use lumicraft_service::generative::{
    ExpansionPixels, GenerativeDraftInput, GenerativeDraftView, GenerativeOperation,
    GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport,
    MemoryCredentialStore,
};
use lumicraft_service::{
    CommitOutcome, EditPatch, EditorService, ExportSpec, ExportStart, OutputFormat, ParamValue,
    PreviewDecision, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-place-{tag}-{}-{n}",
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
}

impl CandidateQueue {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn push(&self, png: Vec<u8>) {
        self.candidates.lock().unwrap().push_back(png);
    }
}

impl GenerativeTransport for CandidateQueue {
    fn submit(
        &self,
        _request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        let Some(png) = self.candidates.lock().unwrap().pop_front() else {
            return GenerativeSubmitOutcome::Rejected {
                code: "candidate_queue_empty".to_string(),
            };
        };
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: png,
            request_id: "req-place".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(tag: &str) -> (EditorService, PathBuf, Arc<CandidateQueue>) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let photo = RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([60, (x * 3) as u8, (y * 3) as u8, 255])
    });
    std::fs::write(&src, encode_png(&photo)).unwrap();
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
    (service, root, transport)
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

fn adopt_patch(service: &EditorService, transport: &CandidateQueue) -> String {
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Erase,
            description: "remove mark".to_string(),
            mask_png_base64: Some(mask_png_base64(64, 64, (12, 16, 20, 20))),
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
        })
        .unwrap();
    transport.push(encode_png(&RgbaImage::from_pixel(
        1024,
        1024,
        image::Rgba([255, 0, 0, 255]),
    )));
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(service, view.draft_id);
    service
        .generative_adopt_patch_checked(view.draft_id, ready.status.candidate_revision)
        .unwrap()
        .patch_id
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
        .expect("预览请求应被接纳");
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

#[test]
fn crop_change_previews_disabled_patch_confirms_in_one_step_and_undo_restores() {
    let (service, root, transport) = setup("crop");
    let patch_id = adopt_patch(&service, &transport);
    let baseline = service.export_preview(true).unwrap();
    assert!(pixel(&baseline.rgba, 64, 22, 26)[0] > 200, "基线含红色补片");
    let revision_before = service.revision().unwrap();

    let crop = CropRect {
        x: 8,
        y: 4,
        width: 40,
        height: 36,
    };
    let token = service.begin_gesture().unwrap();
    let draft = service
        .draft_apply(token, &[EditPatch::Crop(Some(crop))])
        .unwrap();
    assert_eq!(draft.crop, Some(crop));
    assert!(
        draft.generative.as_ref().unwrap().patches[0].enabled,
        "草稿候选仍保留未确认状态"
    );
    let conflicts = service
        .generative_placement_conflicts_for_document(&draft)
        .unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].kind, "patch");
    assert_eq!(conflicts[0].id, patch_id);

    // 草稿预览：画幅已被裁框改变，补片按停用旁路（预览无红色补片）。
    let (dw, dh, draft_rgba) = preview_frame(&service, 1, RenderTarget::Full);
    assert_eq!((dw, dh), (40, 36));
    let draft_center = pixel(&draft_rgba, 40, 22 - 8, 26 - 4);
    assert!(
        !(draft_center[0] > 200 && draft_center[1] < 80),
        "预览应显示受影响补片已停用：{draft_center:?}"
    );
    let draft_region = preview_frame(
        &service,
        2,
        RenderTarget::Region(PixelRegion {
            x: 0,
            y: 0,
            width: 40,
            height: 36,
        }),
    );
    assert_eq!(draft_region.2, draft_rgba, "100% 预览与整幅一致");

    // 取消：原构图与补片状态完整保留。
    service.draft_cancel(token).unwrap();
    assert_eq!(service.revision().unwrap(), revision_before);
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);
    assert_eq!(
        service.generative_placement_conflicts().unwrap(),
        Vec::<lumicraft_service::GenerativePlacementConflict>::new()
    );

    // 再次修改并确认：裁剪与停用补片落在同一步历史。
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(token, &[EditPatch::Crop(Some(crop))])
        .unwrap();
    let outcome = service.draft_commit(token).unwrap();
    assert!(
        matches!(outcome, CommitOutcome::Committed { revision, .. } if revision == revision_before + 1)
    );
    let document = service.document().unwrap();
    assert_eq!(document.crop, Some(crop));
    let segment = document.generative.unwrap();
    assert!(
        !segment.patches[0].enabled,
        "确认时补片随构图变更在同一步停用"
    );
    assert_eq!(service.revision().unwrap(), revision_before + 1);
    assert_eq!(
        service.generative_placement_conflicts().unwrap(),
        Vec::<lumicraft_service::GenerativePlacementConflict>::new()
    );
    let committed_preview = service.export_preview(true).unwrap();
    assert_eq!(
        (committed_preview.width, committed_preview.height),
        (40, 36)
    );
    assert_eq!(
        committed_preview.rgba, draft_rgba,
        "确认后预览与草稿停用预览一致"
    );
    let exported = export_png(&service, &root.join("crop.png"));
    assert_eq!((exported.width(), exported.height()), (40, 36));
    assert_eq!(exported.as_raw(), &committed_preview.rgba, "成片与预览一致");

    // 撤销：构图与补片启用状态一起恢复；重做恢复停用。
    service.undo().unwrap();
    let undone = service.export_preview(true).unwrap();
    assert_eq!((undone.width, undone.height), (64, 64));
    assert_eq!(undone.rgba, baseline.rgba);
    assert!(service.document().unwrap().generative.unwrap().patches[0].enabled);
    service.redo().unwrap();
    assert!(!service.document().unwrap().generative.unwrap().patches[0].enabled);
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        committed_preview.rgba
    );
}

#[test]
fn color_adjustment_keeps_fixed_patch_pixels_and_export_matches_preview() {
    let (service, root, transport) = setup("color");
    adopt_patch(&service, &transport);
    let baseline = service.export_preview(true).unwrap();
    let center_before = pixel(&baseline.rgba, 64, 22, 26);
    let outside_before = pixel(&baseline.rgba, 64, 5, 5);
    assert!(center_before[0] > 200 && center_before[1] < 80);

    service
        .set_param("exposure.ev", ParamValue::F32(1.0))
        .unwrap();
    service.commit().unwrap();
    assert!(
        service.generative_placement_conflicts().unwrap().is_empty(),
        "调色不改变空间关系"
    );
    assert!(service.document().unwrap().generative.unwrap().patches[0].enabled);
    let adjusted = service.export_preview(true).unwrap();
    assert_eq!(
        pixel(&adjusted.rgba, 64, 22, 26),
        center_before,
        "已采用补片保持固定像素，不跟随基础曝光变化"
    );
    let outside_after = pixel(&adjusted.rgba, 64, 5, 5);
    assert_ne!(outside_after, outside_before, "补片外基础画面随调色变化");

    let exported = export_png(&service, &root.join("color.png"));
    assert_eq!(exported.width(), 64);
    assert_eq!(exported.as_raw(), &adjusted.rgba, "成片与预览逐字节一致");
}

#[test]
fn layer_spatial_change_and_outpaint_conflict_disable_and_undo_restore() {
    let (service, _root, transport) = setup("layer");
    adopt_patch(&service, &transport);
    let baseline = service.export_preview(true).unwrap();
    let revision_before = service.revision().unwrap();

    // 图层加变化：候选草稿预览停用补片，提交与停用同一步。
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "当前照片".to_string(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform {
            scale_percent: 80,
            ..NodeTransform::default()
        },
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    service.set_layer_composition(Some(tree.clone())).unwrap();
    let draft_doc = service.draft_document().unwrap();
    let conflicts = service
        .generative_placement_conflicts_for_document(&draft_doc)
        .unwrap();
    assert_eq!(conflicts.len(), 1, "图层变换使补片空间关系失效");
    let (dw, dh, draft_rgba) = preview_frame(&service, 1, RenderTarget::Full);
    assert_eq!((dw, dh), (64, 64));
    let center = pixel(&draft_rgba, 64, 22, 26);
    assert!(
        !(center[0] > 200 && center[1] < 80),
        "图层变化预览应停用补片"
    );
    service.commit().unwrap();
    assert_eq!(service.revision().unwrap(), revision_before + 1);
    let document = service.document().unwrap();
    assert!(document.layer_composition.is_some());
    assert!(!document.generative.unwrap().patches[0].enabled);
    assert_eq!(service.export_preview(true).unwrap().rgba, draft_rgba);
    service.undo().unwrap();
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);
    assert!(service.document().unwrap().generative.unwrap().patches[0].enabled);

    // 扩图也受同一放置依据约束：裁框变化预览恢复未扩展画幅，确认停用，撤销恢复扩展。
    let (service2, _root2, transport2) = setup("outpaint");
    let view = service2
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Outpaint,
            description: "extend left".to_string(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: Some(ExpansionPixels {
                left: 8,
                top: 0,
                right: 0,
                bottom: 0,
            }),
            inner_seam: None,
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    transport2.push(encode_png(&RgbaImage::from_pixel(
        1024,
        1024,
        image::Rgba([0, 200, 120, 255]),
    )));
    service2
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(&service2, view.draft_id);
    service2
        .generative_adopt_expansion_checked(view.draft_id, ready.status.candidate_revision)
        .unwrap();
    assert_eq!(service2.export_preview(true).unwrap().width, 72);
    let token = service2.begin_gesture().unwrap();
    service2
        .draft_apply(
            token,
            &[EditPatch::Crop(Some(CropRect {
                x: 8,
                y: 4,
                width: 40,
                height: 36,
            }))],
        )
        .unwrap();
    let conflicts = service2.generative_placement_conflicts().unwrap();
    assert!(conflicts.is_empty(), "确认文档尚未提交变更");
    let draft_doc = service2.draft_document().unwrap();
    let conflicts = service2
        .generative_placement_conflicts_for_document(&draft_doc)
        .unwrap();
    assert_eq!(conflicts[0].kind, "expansion");
    let (dw, dh, _) = preview_frame(&service2, 1, RenderTarget::Full);
    assert_eq!((dw, dh), (40, 36), "扩展停用预览恢复原画幅再按裁框输出");
    let outcome = service2.draft_commit(token).unwrap();
    assert!(matches!(outcome, CommitOutcome::Committed { .. }));
    let seg = service2.document().unwrap().generative.unwrap();
    assert!(!seg.expansion.unwrap().enabled);
    let committed = service2.export_preview(true).unwrap();
    assert_eq!((committed.width, committed.height), (40, 36));
    service2.undo().unwrap();
    assert_eq!(service2.export_preview(true).unwrap().width, 72);
    assert!(
        service2
            .document()
            .unwrap()
            .generative
            .unwrap()
            .expansion
            .unwrap()
            .enabled
    );
}

#[test]
fn preset_captures_only_reusable_parameters_not_generative_items() {
    let (service, _root, transport) = setup("preset");
    adopt_patch(&service, &transport);
    service
        .set_param("exposure.ev", ParamValue::F32(0.75))
        .unwrap();
    service.commit().unwrap();
    let saved = service
        .save_preset("含生成项", &["exposure.ev".to_string()], None, None)
        .unwrap();
    let loaded = service.load_preset(&saved.id).unwrap();
    let json = serde_json::to_string(&loaded.patch).unwrap();
    assert!(!json.contains("generative"), "预设不携带生成段：{json}");
    assert!(!json.contains("object_id"), "预设不携带库内生成对象引用");
    assert_eq!(
        loaded.patch.entries.get("exposure.ev"),
        Some(&lumicraft_service::PatchValue::Set(ParamValue::F32(0.75)))
    );
}
