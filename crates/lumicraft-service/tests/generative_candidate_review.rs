//! V4-24/3.1-3.3 · 候选原位呈现、稳定来源核对与带呈现帧凭据的三类条件采用。
//! 呈现文档与采用/出片共用放置与融合口径；未呈现、旧帧、旧代次与来源冲突均不可采用。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::io::Cursor;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    LayerBlendMode, LayerComposition, LayerKind, LayerMaskRef, LayerNode, NodeTransform,
    PhotoSource, SolidColor,
};
use lumicraft_service::generative::{
    ExpansionPixels, GenerativeAdoptPresent, GenerativeDraftInput, GenerativeDraftView,
    GenerativeOperation, GenerativeReply, GenerativeRequest, GenerativeSubmitOutcome,
    GenerativeTransport, GenerativeTrimInput, MemoryCredentialStore,
};
use lumicraft_service::{
    EditorService, Observation, PreviewDecision, RenderTarget, ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v424-review-{tag}-{}-{n}",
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

fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * width + x) * 4) as usize;
    [
        rgba[index],
        rgba[index + 1],
        rgba[index + 2],
        rgba[index + 3],
    ]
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

/// 按请求的声明尺寸返回可解码 PNG，覆盖补片/换底/扩图三种请求格式。
#[derive(Debug, Default)]
struct SizeMatchedTransport {
    submissions: AtomicU64,
    color: Mutex<[u8; 3]>,
}

impl SizeMatchedTransport {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }
    fn set_color(&self, color: [u8; 3]) {
        *self.color.lock().unwrap() = color;
    }
    fn count(&self) -> u64 {
        self.submissions.load(Ordering::SeqCst)
    }
}

impl GenerativeTransport for SizeMatchedTransport {
    fn submit(
        &self,
        request: &GenerativeRequest,
        _cancel: &dyn Fn() -> bool,
    ) -> GenerativeSubmitOutcome {
        self.submissions.fetch_add(1, Ordering::SeqCst);
        let (w, h) = request
            .size
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .unwrap_or((1024, 1024));
        let color = *self.color.lock().unwrap();
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: solid_png(w, h, color),
            request_id: format!("req-{}", self.submissions.load(Ordering::SeqCst)),
        })
    }
    fn query(
        &self,
        _request_id: &str,
        _cancel: &dyn Fn() -> bool,
    ) -> lumicraft_service::generative::GenerativeQueryOutcome {
        lumicraft_service::generative::GenerativeQueryOutcome::Pending
    }
    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("unexpected_download".to_string()))
    }
}

fn setup(tag: &str) -> (EditorService, PathBuf, Arc<SizeMatchedTransport>) {
    let root = dir(tag);
    let photo = root.join("photo.png");
    let image = RgbaImage::from_fn(64, 64, |x, y| {
        image::Rgba([90, (x * 3) as u8, (y * 3) as u8, 255])
    });
    std::fs::write(&photo, encode_png(&image)).unwrap();
    let transport = SizeMatchedTransport::new();
    let service = EditorService::new();
    service.set_generative_credential_store(Arc::new(MemoryCredentialStore::new()));
    service.set_generative_transport(transport.clone());
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    service.open_group(std::slice::from_ref(&photo)).unwrap();
    service.generative_set_enabled(true).unwrap();
    service
        .generative_set_credential(&format!("sk-proj-{}", "k".repeat(32)))
        .unwrap();
    (service, root, transport)
}

fn wait_candidate(service: &EditorService, draft_id: u64) -> GenerativeDraftView {
    for _ in 0..600 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && view.status.phase == "candidate"
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("candidate did not arrive");
}

fn patch_input(operation: GenerativeOperation, protect: bool) -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation,
        description: "remove the sign".to_string(),
        mask_png_base64: Some(mask_png_base64(64, 64, &[(12, 16, 24, 20)])),
        protect_png_base64: protect.then(|| mask_png_base64(64, 64, &[(20, 20, 8, 8)])),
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

fn confirm(service: &EditorService, draft_id: u64) {
    let view = service.generative_draft_view(draft_id).unwrap();
    service
        .generative_send_confirm(draft_id, view.confirmation_token.unwrap())
        .unwrap();
}

fn preview(
    service: &EditorService,
    generation: Option<u64>,
    observation: Observation,
) -> lumicraft_service::PreviewFrame {
    let intent = SEQ.fetch_add(1, Ordering::SeqCst);
    let seq = SEQ.fetch_add(1, Ordering::SeqCst);
    let published = service
        .publish_viewport(
            intent,
            ViewportSignature {
                width: 128,
                height: 128,
                dpr_milli: 1000,
                pan_x: 0,
                pan_y: 0,
            },
        )
        .unwrap();
    let decision = service
        .request_preview_published_scoped_candidates(
            seq,
            published,
            RenderTarget::Fit {
                width: 128,
                height: 128,
            },
            observation,
            None,
            false,
            None,
            generation,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap()
}

fn claim(
    service: &EditorService,
    ack: &lumicraft_service::generative::GenerativePresentAck,
    frame: &lumicraft_service::PreviewFrame,
) -> GenerativeAdoptPresent {
    let activation = service.generative_task_view().unwrap().unwrap().activation;
    GenerativeAdoptPresent {
        draft_id: ack.draft_id,
        candidate_revision: ack.candidate_revision,
        present_generation: ack.generation,
        frame_plan_id: frame.plan_id.clone(),
        frame_seq: frame.seq,
        frame_revision: service.revision().unwrap(),
        frame_edit_generation: frame.identity.edit_generation,
        frame_activation: activation,
    }
}

#[test]
fn patch_presentation_shares_protection_and_presented_adoption_requires_normal_frame() {
    let (service, _root, transport) = setup("patch-protect");
    let view = service
        .generative_draft_prepare(patch_input(GenerativeOperation::Erase, true))
        .unwrap();
    let draft_id = view.draft_id;
    confirm(&service, draft_id);
    assert_eq!(
        service.generative_task_view().unwrap().unwrap().draft_id,
        Some(draft_id),
        "接纳后的任务必须给出可呈现的草稿身份"
    );
    let ready = wait_candidate(&service, draft_id);
    transport.set_color([220, 40, 40]);

    let ack = service.generative_candidate_present(draft_id).unwrap();
    let coverage = ack.coverage.clone();
    assert_eq!(coverage.frame_width, 64);
    assert_eq!(coverage.frame_height, 64);
    assert_eq!(coverage.original_rect.width, 64);
    let sent = coverage.sent_rect.unwrap();
    let editable = coverage.editable_rect.unwrap();
    assert!(sent.width > 0 && editable.width > 0);
    assert!(editable.width <= sent.width && editable.height <= sent.height);
    assert_eq!(coverage.frame_width, ready.send.original_width);

    // 仅装配候选、画布尚未呈现时不得采用。
    let fake = GenerativeAdoptPresent {
        draft_id,
        candidate_revision: ack.candidate_revision,
        present_generation: ack.generation,
        frame_plan_id: "none".to_string(),
        frame_seq: 1,
        frame_revision: 1,
        frame_edit_generation: 1,
        frame_activation: service.generative_task_view().unwrap().unwrap().activation,
    };
    assert_eq!(
        service
            .generative_adopt_patch_presented(&fake)
            .unwrap_err()
            .stable_code(),
        "service.stale.generative.present"
    );

    // 「前」对照帧不记录采用凭据；迟到旧帧 rejects。
    let before = preview(&service, None, Observation::Before);
    assert_eq!(
        service
            .generative_adopt_patch_presented(&claim(&service, &ack, &before))
            .unwrap_err()
            .stable_code(),
        "service.stale.generative.present"
    );
    assert_eq!(service.revision().unwrap(), 0, "未采用不进历史");

    let frame = preview(&service, Some(ack.generation), Observation::After);
    // 修边推进候选代次后旧帧不可采用；重新呈现并按新帧采用。
    let trimmed = service
        .generative_draft_trim(
            draft_id,
            GenerativeTrimInput {
                edge_feather: Some(3),
                ..GenerativeTrimInput::default()
            },
        )
        .unwrap();
    assert_eq!(
        service
            .generative_adopt_patch_presented(&claim(&service, &ack, &frame))
            .unwrap_err()
            .stable_code(),
        "service.stale.generative_candidate"
    );
    let ack2 = service.generative_candidate_present(draft_id).unwrap();
    assert_eq!(ack2.candidate_revision, trimmed.status.candidate_revision);
    let frame2 = preview(&service, Some(ack2.generation), Observation::After);
    let adopted = service
        .generative_adopt_patch_presented(&claim(&service, &ack2, &frame2))
        .unwrap();
    assert_eq!(adopted.revision, service.revision().unwrap());
    assert_eq!(service.revision().unwrap(), 1);
    assert!(service.generative_task_view().unwrap().is_none());
    assert_eq!(transport.count(), 1, "复核与修边不重复提交");
    service.close_archive().unwrap();
}

#[test]
fn expansion_presentation_keeps_original_aspect_and_adopts_with_presented_frame() {
    let (service, _root, _transport) = setup("outpaint");
    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Outpaint,
            description: "extend sides".to_string(),
            mask_png_base64: None,
            protect_png_base64: None,
            target_shape: None,
            protect_shape: None,
            target_mask_id: None,
            shape_frame: None,
            blend_radius: None,
            expand: Some(ExpansionPixels {
                left: 10,
                top: 5,
                right: 20,
                bottom: 15,
            }),
            inner_seam: Some(4),
            subject_node_id: None,
            mask_object_id: None,
        })
        .unwrap();
    let draft_id = view.draft_id;
    confirm(&service, draft_id);
    wait_candidate(&service, draft_id);

    let ack = service.generative_candidate_present(draft_id).unwrap();
    assert_eq!(ack.operation, GenerativeOperation::Outpaint);
    assert_eq!(ack.coverage.frame_width, 94);
    assert_eq!(ack.coverage.frame_height, 84);
    assert_eq!(ack.coverage.original_rect.x, 10);
    assert_eq!(ack.coverage.original_rect.y, 5);
    assert_eq!(ack.coverage.original_rect.width, 64);
    assert_eq!(ack.coverage.original_rect.height, 64);
    assert_eq!(ack.coverage.sent_rect.unwrap().width, 94);

    let frame = preview(&service, Some(ack.generation), Observation::After);
    assert_eq!(frame.pixels.rgba.len() as u32, 94 * 84 * 4);
    let adopted = service
        .generative_adopt_expansion_presented(&claim(&service, &ack, &frame))
        .unwrap();
    assert_eq!(adopted.original_width, 64);
    assert_eq!(adopted.final_width, 94);
    assert_eq!(adopted.final_height, 84);
    assert_eq!(adopted.offset_x, 10);
    assert_eq!(adopted.offset_y, 5);
    assert_eq!(adopted.revision, service.revision().unwrap());
    service.close_archive().unwrap();
}

#[test]
fn source_conflict_rejects_old_candidate_and_preserves_history() {
    let (service, _root, _transport) = setup("source-conflict");
    let view = service
        .generative_draft_prepare(patch_input(GenerativeOperation::Erase, false))
        .unwrap();
    let draft_id = view.draft_id;
    confirm(&service, draft_id);
    wait_candidate(&service, draft_id);
    let ack = service.generative_candidate_present(draft_id).unwrap();
    let frame = preview(&service, Some(ack.generation), Observation::After);
    let claim_value = claim(&service, &ack, &frame);
    let baseline_revision = service.revision().unwrap();
    let baseline_doc = service.document().unwrap();

    // 确认编辑改动后，旧候选呈现凭据与草稿均不可采用，历史与文档不变。
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.4))
        .unwrap();
    let committed = service.commit().unwrap();
    assert_eq!(committed.revision, baseline_revision + 1);
    assert_ne!(service.document().unwrap(), baseline_doc);
    assert_eq!(
        service
            .generative_adopt_patch_presented(&claim_value)
            .unwrap_err()
            .stable_code(),
        "service.stale.generative.present"
    );
    assert!(service.generative_draft_view(draft_id).is_err());
    assert_eq!(service.revision().unwrap(), baseline_revision + 1);
    service.close_archive().unwrap();
}

fn white_mask() -> LayerMaskRef {
    LayerMaskRef {
        object_id: "builtin:white".to_string(),
        content_id: "builtin:white".to_string(),
        enabled: true,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    }
}

fn subject_node() -> LayerNode {
    LayerNode {
        id: 2,
        name: "人物".to_string(),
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
        mask: Some(white_mask()),
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    }
}

fn solid_node(id: u64, color: [f32; 3], background_for: Option<u64>) -> LayerNode {
    LayerNode {
        id,
        name: format!("内容-{id}"),
        kind: LayerKind::Solid(SolidColor {
            color,
            interpretation: 1,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for,
        children: Vec::new(),
    }
}

#[test]
fn background_presentation_shares_layer_plan_and_adopt_receipt_replays_and_undoes() {
    let (service, _root, transport) = setup("background-presented");
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        solid_node(6, [0.2, 0.8, 0.1], None),
        subject_node(),
        solid_node(3, [0.0, 0.25, 1.0], Some(2)),
    ];
    tree.validate().unwrap();
    service.set_layer_composition(Some(tree)).unwrap();
    service.commit().unwrap();
    let baseline_revision = service.revision().unwrap();
    let baseline_doc = service.document().unwrap();

    let view = service
        .generative_draft_prepare(GenerativeDraftInput {
            operation: GenerativeOperation::Background,
            description: "sunset over the ocean".to_string(),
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
    let draft_id = view.draft_id;
    confirm(&service, draft_id);
    wait_candidate(&service, draft_id);
    transport.set_color([220, 40, 20]);

    let ack = service.generative_candidate_present(draft_id).unwrap();
    assert_eq!(ack.operation, GenerativeOperation::Background);
    assert_eq!(ack.coverage.frame_width, 64);
    assert_eq!(ack.coverage.sent_rect, None, "换底只外发文字");
    let before = preview(&service, None, Observation::After);
    let frame = preview(&service, Some(ack.generation), Observation::After);
    // 主体临时补擦：中心主体像素保持，角落背景像素换成候选。
    assert_eq!(
        pixel(&before.pixels.rgba, 64, 32, 32),
        pixel(&frame.pixels.rgba, 64, 32, 32)
    );
    assert_ne!(
        pixel(&before.pixels.rgba, 64, 2, 2),
        pixel(&frame.pixels.rgba, 64, 2, 2)
    );
    let claim = claim(&service, &ack, &frame);
    let adopted = service
        .generative_adopt_background_presented(&claim)
        .unwrap();
    assert_eq!(adopted.background_node_id, 3);
    assert!(adopted.replaced);
    assert_eq!(adopted.revision, baseline_revision + 1);
    assert_eq!(service.revision().unwrap(), baseline_revision + 1);

    // 丢回执重试按同一采用身份回放，不增加历史步骤。
    let replay = service
        .generative_adopt_background_presented(&claim)
        .unwrap();
    assert_eq!(replay, adopted);
    assert_eq!(service.revision().unwrap(), baseline_revision + 1);
    assert_eq!(transport.count(), 1);

    let adopted_doc = service.document().unwrap();
    let _undone = service.undo().unwrap();
    assert_eq!(service.document().unwrap(), baseline_doc);
    let _redone = service.redo().unwrap();
    assert_eq!(service.document().unwrap(), adopted_doc);
    service.close_archive().unwrap();
}

#[test]
fn saved_revision_rebinds_but_layer_order_or_archive_change_conflicts() {
    let (service, root, _transport) = setup("saved-rebind");
    let second = root.join("second.png");
    std::fs::write(
        &second,
        encode_png(&RgbaImage::from_pixel(
            64,
            64,
            image::Rgba([30, 30, 30, 255]),
        )),
    )
    .unwrap();
    service
        .open_group(&[root.join("photo.png"), second])
        .unwrap();
    // 已保存修订基线（非未建版本原片基线）。
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.2))
        .unwrap();
    let saved = service.commit().unwrap();
    let saved_revision = saved.revision;
    let photo_ids: Vec<String> = (0..2)
        .map(|index| {
            service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();

    let view = service
        .generative_draft_prepare(patch_input(GenerativeOperation::Erase, false))
        .unwrap();
    let draft_id = view.draft_id;
    confirm(&service, draft_id);
    let ready = wait_candidate(&service, draft_id);
    let ack = service.generative_candidate_present(draft_id).unwrap();
    let frame = preview(&service, Some(ack.generation), Observation::After);
    let claim = claim(&service, &ack, &frame);

    // 切到同组另一张再回到已保存修订：草稿重绑，候选与修边代次保留。
    service.activate_photo(&photo_ids[1]).unwrap();
    assert!(service.generative_draft_view(draft_id).is_err());
    service.activate_photo(&photo_ids[0]).unwrap();
    let rebound = service.generative_draft_view(draft_id).unwrap();
    assert_eq!(
        rebound.status.candidate_revision,
        ready.status.candidate_revision
    );
    assert_eq!(service.revision().unwrap(), saved_revision);

    // 层序变更：旧呈现凭据与草稿均按冲突拒绝，历史与修订不回退。
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        solid_node(6, [0.2, 0.8, 0.1], None),
        subject_node(),
        solid_node(3, [0.0, 0.25, 1.0], Some(2)),
    ];
    tree.validate().unwrap();
    service.set_layer_composition(Some(tree)).unwrap();
    service.commit().unwrap();
    assert_eq!(
        service
            .generative_adopt_patch_presented(&claim)
            .unwrap_err()
            .stable_code(),
        "service.stale.generative.present"
    );
    assert!(service.generative_draft_view(draft_id).is_err());

    // 换档库后旧来源彻底失效，候选绝不进入新库。
    let other = dir("other-archive");
    service.close_archive().unwrap();
    service
        .attach_archive(&other.join("data").join("workspace"))
        .unwrap();
    assert!(service.generative_task_view().unwrap().is_none());
    service.close_archive().unwrap();
}

#[test]
fn pending_crop_or_mask_draft_blocks_old_candidate_without_touching_history() {
    let (service, _root, _transport) = setup("pending-draft");
    let view = service
        .generative_draft_prepare(patch_input(GenerativeOperation::Erase, false))
        .unwrap();
    let draft_id = view.draft_id;
    confirm(&service, draft_id);
    wait_candidate(&service, draft_id);
    let ack = service.generative_candidate_present(draft_id).unwrap();
    let frame = preview(&service, Some(ack.generation), Observation::After);
    let claim = claim(&service, &ack, &frame);
    let doc_before = service.document().unwrap();

    // 未确认的裁剪/蒙版等草稿使活动画布身份与候选基线冲突。
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.5))
        .unwrap();
    assert_eq!(
        service
            .generative_adopt_patch_presented(&claim)
            .unwrap_err()
            .stable_code(),
        "service.stale.generative.present"
    );
    assert!(service.generative_draft_view(draft_id).is_err());
    assert_eq!(service.document().unwrap(), doc_before, "草稿不进确认文档");
    assert_eq!(service.undo_depth(), 0, "旧候选未产生历史");
    service.close_archive().unwrap();
}

#[test]
fn save_failure_keeps_last_complete_revision_and_candidate_can_be_adopted_after_retry() {
    let (service, _root, _transport) = setup("save-failure");
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.1))
        .unwrap();
    service.commit().unwrap();
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        lumicraft_service::SaveState::Saved { revision: 1 }
    );
    let view = service
        .generative_draft_prepare(patch_input(GenerativeOperation::Replace, false))
        .unwrap();
    let draft_id = view.draft_id;
    confirm(&service, draft_id);
    wait_candidate(&service, draft_id);
    let ack = service.generative_candidate_present(draft_id).unwrap();
    let frame = preview(&service, Some(ack.generation), Observation::After);
    let claim = claim(&service, &ack, &frame);
    let revision_before = service.revision().unwrap();

    service
        .archive()
        .unwrap()
        .inject_write_failure(true)
        .unwrap();
    let adopted = service.generative_adopt_patch_presented(&claim).unwrap();
    let failed_state = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(failed_state, lumicraft_service::SaveState::Failed { .. }),
        "预期采用提交写失败，实际 {failed_state:?}"
    );
    assert_eq!(service.save_view().revision, Some(adopted.revision));
    assert!(
        service.save_view().last_saved_at.is_some(),
        "保留最近成功保存时间"
    );
    assert!(service.save_view().failure_reason.is_some());
    assert_eq!(service.revision().unwrap(), adopted.revision);
    assert!(revision_before < adopted.revision);

    service
        .archive()
        .unwrap()
        .inject_write_failure(false)
        .unwrap();
    let projection = service.save_retry_projection().unwrap();
    assert!(projection.available);
    assert_eq!(
        service.retry_save_exact(projection.token, projection.activation_id),
        Ok(adopted.revision)
    );
    assert_eq!(
        service.flush_saves(Duration::from_secs(5)),
        lumicraft_service::SaveState::Saved {
            revision: adopted.revision
        }
    );
    assert!(service.generative_task_view().unwrap().is_none());
    service.close_archive().unwrap();
}
