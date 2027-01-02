//! FIX10 · 任务 9：换底草稿绑定、呈现凭据门禁、取消/切图失效与主动光色匹配。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    reason = "服务集成测试按场景顺序展开断言"
)]

use lumicraft_core::{
    AutoSelectKind, CoverageRect, LayerBlendMode, LayerComposition, LayerKind, LayerMaskRef,
    LayerNode, NodeTransform, PhotoSource, RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION,
    RangeKind, RangeObjectRef, RenderTarget,
};
use lumicraft_service::archive::StoredRangeObject;
use lumicraft_service::background_candidate::{
    BackgroundAdoptRequest, BackgroundCandidateUpdateReq, BackgroundMatchEstimateReq,
    BackgroundMatchPatch,
};
use lumicraft_service::{EditorService, Observation, PreviewDecision, ViewportSignature};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, context_for};

const WIDTH: u32 = 48;
const HEIGHT: u32 = 32;
static VIEW_INTENT: AtomicU64 = AtomicU64::new(1);
static FRAME_SEQ: AtomicU64 = AtomicU64::new(1);

fn put_subject_mask(service: &EditorService, source_hex: &str) -> (String, String) {
    let reference = RangeObjectRef {
        object_id: "mask-subject".to_string(),
        kind: RangeKind::Auto(AutoSelectKind::Subject),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: source_hex.to_string(),
        source_size: (WIDTH, HEIGHT),
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: WIDTH,
            y1: HEIGHT,
        },
        width: WIDTH,
        height: HEIGHT,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    let mut samples = Vec::with_capacity((WIDTH * HEIGHT) as usize);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let _ = y;
            samples.push(if x < WIDTH / 2 { 1.0 } else { 0.0 });
        }
    }
    let coverage =
        lumicraft_core::build_range_coverage(&reference, WIDTH, HEIGHT, samples.into()).unwrap();
    let content_id = coverage.content_id().to_string();
    let mut stored_ref = reference;
    stored_ref.content_id.clone_from(&content_id);
    let stored = StoredRangeObject::new(stored_ref, &coverage);
    service
        .archive()
        .unwrap()
        .put_range_object(&stored)
        .unwrap();
    ("mask-subject".to_string(), content_id)
}

fn mask_ref(object_id: &str, content_id: &str) -> LayerMaskRef {
    LayerMaskRef {
        object_id: object_id.to_string(),
        content_id: content_id.to_string(),
        enabled: true,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    }
}

fn masked_tree(mask: LayerMaskRef) -> LayerComposition {
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "主体".to_string(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: Some(mask),
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    });
    tree
}

fn solid_node(name: &str, color: [f32; 3]) -> LayerNode {
    LayerNode {
        id: 99,
        name: name.to_string(),
        kind: LayerKind::Solid(lumicraft_core::SolidColor {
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
        background_for: None,
        children: Vec::new(),
    }
}

fn setup(tag: &str) -> (Fix10Root, EditorService) {
    let root = Fix10Root::new(tag);
    let service = root.service();
    let photo = root.write_png("photo.png", 24, WIDTH, HEIGHT);
    root.open_group(&service, std::slice::from_ref(&photo));
    let source_hex = service.current_binding().unwrap().sha256;
    let (object_id, content_id) = put_subject_mask(&service, &source_hex);
    let first = service
        .confirm_layer_tree(
            Some(masked_tree(mask_ref(&object_id, &content_id))),
            &context_for(&service, Some(0), Some(1)),
        )
        .unwrap();
    assert_eq!(first.revision, 1);
    root.flush_saved(&service, 1);
    (root, service)
}

fn update(
    service: &EditorService,
    background: &LayerNode,
    check_base: &str,
    intent: u64,
) -> lumicraft_service::background_candidate::BackgroundCandidateAck {
    service
        .update_background_candidate(&BackgroundCandidateUpdateReq {
            confirm: context_for(service, Some(service.revision().unwrap()), Some(intent)),
            subject_node_id: 2,
            background: serde_json::to_value(background).unwrap(),
            match_patch: None,
            check_base: check_base.to_string(),
        })
        .unwrap()
}

fn preview(
    service: &EditorService,
    generation: u64,
) -> Result<lumicraft_service::PreviewFrame, lumicraft_service::ServiceError> {
    let intent = VIEW_INTENT.fetch_add(1, Ordering::SeqCst);
    let seq = FRAME_SEQ.fetch_add(1, Ordering::SeqCst);
    let published = service
        .publish_viewport(
            intent,
            ViewportSignature {
                width: WIDTH,
                height: HEIGHT,
                dpr_milli: 1000,
                pan_x: 0,
                pan_y: 0,
            },
        )
        .unwrap();
    let decision = service.request_preview_published_scoped_candidates(
        seq,
        published,
        RenderTarget::Fit {
            width: WIDTH,
            height: HEIGHT,
        },
        Observation::After,
        None,
        false,
        Some(generation),
        None,
    )?;
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task)
}

fn adopt(
    service: &EditorService,
    generation: u64,
    frame: &lumicraft_service::PreviewFrame,
    intent: u64,
    revision: u64,
) -> Result<lumicraft_service::ConfirmReceipt, lumicraft_service::ServiceError> {
    service.adopt_background_candidate(&BackgroundAdoptRequest {
        confirm: context_for(service, Some(revision), Some(intent)),
        subject_node_id: 2,
        candidate_generation: generation,
        frame_plan_id: frame.plan_id.clone(),
        frame_seq: frame.seq,
        frame_revision: revision,
        frame_edit_generation: None,
    })
}

#[test]
fn background_candidate_requires_latest_presented_normal_frame_and_replays_intent() {
    let (_root, service) = setup("bg-candidate");
    let blue = solid_node("蓝色背景", [0.1, 0.2, 0.8]);
    let confirmed_tree = service.document().unwrap().layer_composition.unwrap();
    assert_eq!(confirmed_tree.root.children.len(), 1, "候选更新前不入树");

    let ack = update(&service, &blue, "none", 2);
    assert_eq!(ack.background_node_id, 3);
    assert_ne!(ack.mask_content_id, "");
    assert_eq!(service.revision().unwrap(), 1, "草稿不推进确认头");
    assert_eq!(
        service.document().unwrap().layer_composition.unwrap(),
        confirmed_tree,
        "草稿不改确认文档"
    );

    // 过期/错误代次预览被拒，不拿确认画面冒充候选。
    let stale = preview(&service, ack.generation + 99).unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.background.candidate");

    let frame = preview(&service, ack.generation).unwrap();
    assert!(frame.pixels.width > 0 && frame.pixels.height > 0);
    // 错误呈现凭据被拒。
    let mut wrong = BackgroundAdoptRequest {
        confirm: context_for(&service, Some(1), Some(10)),
        subject_node_id: 2,
        candidate_generation: ack.generation,
        frame_plan_id: "wrong-plan".to_string(),
        frame_seq: frame.seq,
        frame_revision: 1,
        frame_edit_generation: None,
    };
    let rejected = service.adopt_background_candidate(&wrong).unwrap_err();
    assert_eq!(
        rejected.stable_code(),
        "service.stale.background.adopt_frame"
    );
    wrong.frame_plan_id = frame.plan_id.clone();
    wrong.candidate_generation = ack.generation + 1;
    let rejected = service.adopt_background_candidate(&wrong).unwrap_err();
    assert_eq!(rejected.stable_code(), "service.stale.background.candidate");

    // 切到检查底：新代次没有正常候选帧，不能解锁采用。
    let dark = update(&service, &blue, "dark", 3);
    let dark_frame = preview(&service, dark.generation).unwrap();
    let dark_adopt = adopt(&service, dark.generation, &dark_frame, 11, 1).unwrap_err();
    assert_eq!(
        dark_adopt.stable_code(),
        "service.stale.background.adopt_frame"
    );

    // 回到正常候选并重新呈现：采用为一步可撤销提交，原意图重放不增步。
    let normal = update(&service, &blue, "none", 4);
    let frame = preview(&service, normal.generation).unwrap();
    let receipt = adopt(&service, normal.generation, &frame, 12, 1).unwrap();
    assert_eq!(receipt.status, "confirmed");
    assert_eq!(receipt.revision, 2);
    assert!(!receipt.replayed);
    let tree = service.document().unwrap().layer_composition.unwrap();
    assert_eq!(
        tree.root.children.iter().map(|n| n.id).collect::<Vec<_>>(),
        vec![3, 2],
        "背景应插在主体正下方"
    );
    assert_eq!(tree.root.children[0].background_for, Some(2));
    assert_eq!(service.undo_depth(), 2);

    let replay_req = BackgroundAdoptRequest {
        confirm: context_for(&service, Some(1), Some(12)),
        subject_node_id: 2,
        candidate_generation: normal.generation,
        frame_plan_id: frame.plan_id.clone(),
        frame_seq: frame.seq,
        frame_revision: 1,
        frame_edit_generation: None,
    };
    let replay = service.adopt_background_candidate(&replay_req).unwrap();
    assert!(replay.replayed, "原意图重复查询回放原回执");
    assert_eq!(replay.revision, 2);
    assert_eq!(service.undo_depth(), 2, "重放不新增历史步");

    service.undo().unwrap();
    let undone = service.document().unwrap().layer_composition.unwrap();
    assert_eq!(undone.root.children.len(), 1);
    assert_eq!(service.revision(), Some(3));
    service.close_archive().unwrap();
}

#[test]
fn background_candidate_invalidates_after_revision_or_activation_change() {
    let (root, service) = setup("bg-switch");
    let blue = solid_node("蓝色背景", [0.1, 0.2, 0.8]);
    let ack = update(&service, &blue, "none", 2);
    let frame = preview(&service, ack.generation).unwrap();

    // 修订变化使旧候选失效。
    let mut changed = masked_tree(mask_ref("mask-subject", &ack.mask_content_id));
    changed.root.children[0].name = "主体二".to_string();
    service
        .confirm_layer_tree(Some(changed), &context_for(&service, Some(1), Some(3)))
        .unwrap();
    let stale = preview(&service, ack.generation).unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.background.candidate");
    let rejected = adopt(&service, ack.generation, &frame, 13, 2).unwrap_err();
    assert_eq!(rejected.stable_code(), "service.stale.background.candidate");

    // 新候选后切图：旧激活的预览与采用均失效。
    let fresh = update(&service, &blue, "none", 4);
    let fresh_frame = preview(&service, fresh.generation).unwrap();
    let other = root.write_png("other.png", 31, WIDTH, HEIGHT);
    root.open_group(&service, std::slice::from_ref(&other));
    let stale = preview(&service, fresh.generation).unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.background.candidate");
    let rejected = service
        .adopt_background_candidate(&BackgroundAdoptRequest {
            confirm: context_for(&service, None, Some(14)),
            subject_node_id: 2,
            candidate_generation: fresh.generation,
            frame_plan_id: fresh_frame.plan_id.clone(),
            frame_seq: fresh_frame.seq,
            frame_revision: 2,
            frame_edit_generation: None,
        })
        .unwrap_err();
    assert_ne!(rejected.stable_code(), "");
    service.close_archive().unwrap();
}

#[test]
fn background_match_estimate_reports_availability_and_uses_candidate() {
    let (root, service) = setup("bg-match");
    let blue = solid_node("蓝色背景", [0.1, 0.2, 0.8]);
    let ack = update(&service, &blue, "none", 2);
    let estimate = service
        .estimate_background_match(&BackgroundMatchEstimateReq {
            confirm: context_for(&service, Some(1), Some(3)),
            subject_node_id: 2,
            candidate_generation: Some(ack.generation),
        })
        .unwrap();
    assert!(estimate.reliable, "纯色底仍可估计明暗: {estimate:?}");
    assert!(estimate.exposure_available);
    assert!(!estimate.color_available, "纯色底不判环境色");
    assert_eq!(estimate.reason, "single_color");
    assert_eq!(estimate.temperature, 0.0);
    assert_eq!(estimate.tint, 0.0);
    assert!(estimate.exposure_ev.is_finite());

    // 换成有颜色变化的受管照片背景：色彩分项可用。
    let bg_path = root.write_png("warm-bg.png", 77, WIDTH, HEIGHT);
    let asset = service
        .import_composition_asset(&bg_path, "暖色背景")
        .unwrap();
    let mut managed = solid_node("暖色背景", [0.5, 0.4, 0.3]);
    managed.kind = LayerKind::Photo(PhotoSource::ManagedImage { asset });
    let ack2 = update(&service, &managed, "none", 4);
    let estimate2 = service
        .estimate_background_match(&BackgroundMatchEstimateReq {
            confirm: context_for(&service, Some(1), Some(5)),
            subject_node_id: 2,
            candidate_generation: Some(ack2.generation),
        })
        .unwrap();
    assert!(estimate2.reliable, "多样本照片底应可估计: {estimate2:?}");
    assert!(estimate2.exposure_available);
    assert!(estimate2.color_available, "有环境色变化时色彩分项可用");
    assert_eq!(estimate2.reason, "");
    assert!(estimate2.temperature.is_finite() && estimate2.tint.is_finite());
    service.close_archive().unwrap();
}

#[test]
fn background_candidate_applies_selected_match_and_disables_old_match() {
    let root = Fix10Root::new("bg-match-adopt");
    let service = root.service();
    let photo = root.write_png("photo.png", 24, WIDTH, HEIGHT);
    root.open_group(&service, std::slice::from_ref(&photo));
    let source_hex = service.current_binding().unwrap().sha256;
    let (object_id, content_id) = put_subject_mask(&service, &source_hex);
    let mut tree = masked_tree(mask_ref(&object_id, &content_id));
    tree.root.children[0].children.push(LayerNode {
        id: 9,
        name: "匹配光色 · 旧底".to_string(),
        kind: LayerKind::Adjustment(lumicraft_core::AdjustmentParams {
            exposure_ev: 0.5,
            match_source: "旧底".to_string(),
            ..lumicraft_core::AdjustmentParams::default()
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
        background_for: None,
        children: Vec::new(),
    });
    service
        .confirm_layer_tree(Some(tree), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    root.flush_saved(&service, 1);
    let blue = solid_node("蓝色背景", [0.1, 0.2, 0.8]);
    let ack = service
        .update_background_candidate(&BackgroundCandidateUpdateReq {
            confirm: context_for(&service, Some(1), Some(2)),
            subject_node_id: 2,
            background: serde_json::to_value(&blue).unwrap(),
            match_patch: Some(BackgroundMatchPatch {
                exposure_ev: 0.4,
                temperature: 0.2,
                tint: -0.1,
                use_exposure: true,
                use_color: false,
                source_mark: "新底".to_string(),
            }),
            check_base: "none".to_string(),
        })
        .unwrap();
    assert!(ack.match_applied);
    let frame = preview(&service, ack.generation).unwrap();
    let receipt = adopt(&service, ack.generation, &frame, 10, 1).unwrap();
    assert_eq!(receipt.revision, 2);
    let tree = service.document().unwrap().layer_composition.unwrap();
    let subject = tree.root.children.iter().find(|node| node.id == 2).unwrap();
    let old = subject.children.iter().find(|node| node.id == 9).unwrap();
    assert!(!old.visible, "再次换底默认停用旧匹配");
    if let LayerKind::Adjustment(params) = &old.kind {
        assert_eq!(params.exposure_ev, 0.5);
        assert_eq!(params.match_source, "旧底");
    } else {
        panic!("旧匹配行应保留");
    }
    let added = subject
        .children
        .iter()
        .find(|node| node.id != 9)
        .expect("应加入新的匹配行");
    match &added.kind {
        LayerKind::Adjustment(params) => {
            assert_eq!(params.match_source, "新底");
            assert!((params.exposure_ev - 0.4).abs() < 1e-6);
            assert_eq!(params.temperature, 0.0, "未选色彩分项不写入");
            assert_eq!(params.tint, 0.0);
        }
        other => panic!("期望匹配调整行，得到 {other:?}"),
    }
    service.undo().unwrap();
    let restored = service.document().unwrap().layer_composition.unwrap();
    let old = restored
        .root
        .children
        .iter()
        .find(|node| node.id == 2)
        .unwrap()
        .children
        .iter()
        .find(|node| node.id == 9)
        .unwrap();
    assert!(old.visible, "一次撤销恢复旧匹配启用");
    service.close_archive().unwrap();
}
