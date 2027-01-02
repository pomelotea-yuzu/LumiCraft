//! V3-25/2.3 · 生成背景：纯文本候选预览、受管背景层采用、主体原色、旧底替换、
//! 旧匹配停用与锁定冲突。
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

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    AdjustmentParams, LayerBlendMode, LayerComposition, LayerKind, LayerMaskRef, LayerNode,
    NodeTransform, PhotoSource, SolidColor,
};
use lumicraft_service::generative::{
    GenerativeDraftInput, GenerativeDraftView, GenerativeOperation, GenerativeReply,
    GenerativeRequest, GenerativeSubmitOutcome, GenerativeTransport, MemoryCredentialStore,
};
use lumicraft_service::{EditorService, SaveState, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v325-bgflow-{tag}-{}-{n}",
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

/// 记录最后一次请求摘要并返回纯色候选（尺寸与请求规格一致）。
#[derive(Debug)]
struct SolidCandidateTransport {
    width: u32,
    height: u32,
    color: [u8; 3],
    requests: Mutex<Vec<(String, bool, bool)>>,
}

impl SolidCandidateTransport {
    fn new(width: u32, height: u32, color: [u8; 3]) -> Arc<Self> {
        Arc::new(Self {
            width,
            height,
            color,
            requests: Mutex::new(Vec::new()),
        })
    }

    fn requests(&self) -> Vec<(String, bool, bool)> {
        self.requests.lock().unwrap().clone()
    }
}

impl GenerativeTransport for SolidCandidateTransport {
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
        let image = RgbaImage::from_pixel(
            self.width,
            self.height,
            image::Rgba([self.color[0], self.color[1], self.color[2], 255]),
        );
        GenerativeSubmitOutcome::Ready(GenerativeReply {
            image_bytes: encode_png(&image),
            request_id: "req-bg".to_string(),
        })
    }

    fn download(&self, _url: &str) -> Result<Vec<u8>, ServiceError> {
        Err(ServiceError::Generative("download_failed".to_string()))
    }
}

fn setup(tag: &str) -> (EditorService, PathBuf, PathBuf) {
    let root = dir(tag);
    let src = root.join("photo.png");
    let photo = RgbaImage::from_pixel(160, 160, image::Rgba([60, 90, 120, 255]));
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

fn subject_node(scale_percent: u16, children: Vec<LayerNode>) -> LayerNode {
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
            scale_percent,
            ..NodeTransform::default()
        },
        mask: Some(white_mask()),
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children,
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

fn match_adjustment(id: u64, locked: bool) -> LayerNode {
    let params = AdjustmentParams {
        exposure_ev: 0.5,
        match_source: "旧底".to_string(),
        ..AdjustmentParams::default()
    };
    LayerNode {
        id,
        name: "匹配光色 · 旧底".to_string(),
        kind: LayerKind::Adjustment(params),
        visible: true,
        locked,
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

fn find_node(node: &LayerNode, id: u64) -> Option<&LayerNode> {
    if node.id == id {
        return Some(node);
    }
    node.children.iter().find_map(|child| find_node(child, id))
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

fn wait_candidate(service: &EditorService, draft_id: u64) -> GenerativeDraftView {
    for _ in 0..400 {
        if let Ok(view) = service.generative_draft_view(draft_id)
            && view.status.phase == "candidate"
        {
            return view;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("背景候选未到达");
}

fn background_input(subject_id: u64, description: &str) -> GenerativeDraftInput {
    GenerativeDraftInput {
        operation: GenerativeOperation::Background,
        description: description.to_string(),
        mask_png_base64: None,
        protect_png_base64: None,
        target_shape: None,
        protect_shape: None,
        target_mask_id: None,
        shape_frame: None,
        blend_radius: None,
        expand: None,
        inner_seam: None,
        subject_node_id: Some(subject_id),
        mask_object_id: None,
    }
}

#[test]
fn background_adopts_as_managed_layer_replaces_old_background_and_disables_old_match() {
    let (service, root, src) = setup("replace");
    let tree_before = {
        let mut tree = LayerComposition::new();
        let subject = subject_node(80, vec![match_adjustment(5, false)]);
        let old_background = solid_node(3, [0.0, 0.25, 1.0], Some(2));
        let independent = solid_node(6, [0.2, 0.8, 0.1], None);
        // 独立层在底部；旧背景写在主体之后，由求值器落到主体正下方。
        tree.root.children = vec![independent, subject, old_background];
        tree
    };
    tree_before.validate().unwrap();
    service
        .set_layer_composition(Some(tree_before.clone()))
        .unwrap();
    service.commit().unwrap();
    let baseline = service.export_preview(true).unwrap();
    assert!(
        baseline.rgba[2] > 180 && baseline.rgba[0] < 60,
        "旧底应为蓝色"
    );
    let before_center = pixel(&baseline.rgba, baseline.width, 80, 80);
    let revision_before = service.revision().unwrap();

    let transport = SolidCandidateTransport::new(1024, 1024, [220, 40, 20]);
    service.set_generative_transport(transport.clone());
    let view = service
        .generative_draft_prepare(background_input(2, "sunset over the ocean"))
        .unwrap();
    assert_eq!(view.send.request_kind, "text_only");
    assert!(!view.send.has_image && !view.send.has_mask);
    let error = service
        .generative_adopt_background(view.draft_id)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.no_candidate");

    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let ready = wait_candidate(&service, view.draft_id);
    assert!(ready.status.candidate_ready);
    let candidate_bytes = service.generative_candidate_image(view.draft_id).unwrap();
    assert!(candidate_bytes.starts_with(b"\x89PNG"));
    assert_eq!(
        transport.requests(),
        vec![("sunset over the ocean".to_string(), false, false)],
        "背景请求只含文字与规格，不发送照片或蒙版"
    );

    let adopted = service.generative_adopt_background(view.draft_id).unwrap();
    assert_eq!(adopted.revision, revision_before + 1);
    assert_eq!(adopted.background_node_id, 3);
    assert!(adopted.replaced);
    assert_eq!(adopted.disabled_matches, vec![5]);
    assert!(adopted.object_id.starts_with("gen-"));
    assert_ne!(adopted.content_id, "");
    let error = service.generative_draft_view(view.draft_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.generative_draft");

    let document = service.document().unwrap();
    let tree = document.layer_composition.clone().unwrap();
    tree.validate().unwrap();
    assert_eq!(tree.root.children.len(), 3, "不增减内容层");
    let subject = find_node(&tree.root, 2).unwrap();
    assert_eq!(subject.mask, Some(white_mask()), "主体原有修边保留");
    let old_match = find_node(&tree.root, 5).unwrap();
    assert!(!old_match.visible, "旧匹配行默认停用");
    match &old_match.kind {
        LayerKind::Adjustment(params) => {
            assert_eq!(params.exposure_ev, 0.5, "停用不改参数");
            assert_eq!(params.match_source, "旧底", "来源标记保留");
        }
        _ => panic!("旧匹配应为调整行"),
    }
    assert_eq!(
        find_node(&tree.root, 6).unwrap(),
        &solid_node(6, [0.2, 0.8, 0.1], None),
        "独立图层保持原样"
    );
    let background = find_node(&tree.root, 3).unwrap();
    assert_eq!(background.background_for, Some(2));
    match &background.kind {
        LayerKind::Photo(PhotoSource::ManagedImage { asset }) => {
            assert_eq!(
                asset.builtin,
                lumicraft_core::GENERATIVE_LAYER_ASSET_BUILTIN
            );
            assert_eq!(asset.locator, adopted.object_id);
            assert_eq!(asset.content_id, adopted.content_id);
            assert_eq!((asset.width, asset.height), (1024, 1024));
        }
        _ => panic!("旧底应被替换为受管生成素材"),
    }

    let adopted_preview = service.export_preview(true).unwrap();
    let center = pixel(&adopted_preview.rgba, adopted_preview.width, 80, 80);
    // V4-18/9：调整行现按参数在共享求值中生效；基线里启用的旧匹配提亮主体，
    // 采用新底时旧匹配默认停用，主体中心回到原色（设计 §5）。
    assert!(before_center[0] > center[0], "基线启用的旧匹配应提亮主体");
    assert!(
        (i32::from(center[0]) - 60).abs() <= 2
            && (i32::from(center[1]) - 90).abs() <= 2
            && (i32::from(center[2]) - 120).abs() <= 2,
        "主体保持原有颜色：{center:?}"
    );
    let corner = pixel(&adopted_preview.rgba, adopted_preview.width, 4, 4);
    assert!(
        corner[0] > 180 && corner[1] < 70 && corner[2] < 60,
        "主体透明边外应露出新生成底图：{corner:?}"
    );

    // 撤销恢复旧底与旧匹配状态；重做恢复新底。
    assert!(matches!(
        service.flush_saves(Duration::from_secs(5)),
        SaveState::Saved { .. }
    ));
    service.undo().unwrap();
    assert_eq!(
        service.document().unwrap().layer_composition,
        Some(tree_before.clone())
    );
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);
    service.redo().unwrap();
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        adopted_preview.rgba
    );

    // 断网重开：新底作为档库受管对象随版本恢复。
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
    let reopened_tree = reopened.document().unwrap().layer_composition.unwrap();
    assert_eq!(reopened_tree, tree);
    assert_eq!(
        reopened.export_preview(true).unwrap().rgba,
        adopted_preview.rgba
    );
}

#[test]
fn background_inserts_below_subject_in_its_group_when_no_associated_background() {
    let (service, _root, _src) = setup("insert");
    let mut tree = LayerComposition::new();
    let subject = subject_node(80, Vec::new());
    let group = LayerNode {
        id: 4,
        name: "组".to_string(),
        kind: LayerKind::Group,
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
        children: vec![subject],
    };
    let independent = solid_node(6, [0.2, 0.8, 0.1], None);
    tree.root.children = vec![independent, group];
    service.set_layer_composition(Some(tree)).unwrap();
    service.commit().unwrap();
    let revision_before = service.revision().unwrap();

    service.set_generative_transport(SolidCandidateTransport::new(1024, 1024, [220, 40, 20]));
    let view = service
        .generative_draft_prepare(background_input(2, "plain warm backdrop"))
        .unwrap();
    service
        .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
        .unwrap();
    let _ready = wait_candidate(&service, view.draft_id);
    let adopted = service.generative_adopt_background(view.draft_id).unwrap();
    assert_eq!(adopted.revision, revision_before + 1);
    assert!(!adopted.replaced);
    assert_eq!(adopted.disabled_matches, Vec::<u64>::new());

    let tree = service.document().unwrap().layer_composition.unwrap();
    tree.validate().unwrap();
    let group = find_node(&tree.root, 4).unwrap();
    // 新背景插入在主体所在组内、主体正下方（自底向上列表：背景在前，主体在后）。
    assert_eq!(group.children.len(), 2);
    assert_eq!(group.children[1].id, 2, "主体位置随之下移，关联仍指向主体");
    let inserted = &group.children[0];
    assert_eq!(inserted.id, adopted.background_node_id);
    assert_eq!(inserted.background_for, Some(2));
    assert!(matches!(
        &inserted.kind,
        LayerKind::Photo(PhotoSource::ManagedImage { .. })
    ));
    assert_eq!(
        find_node(&tree.root, 6).unwrap(),
        &solid_node(6, [0.2, 0.8, 0.1], None),
        "组外独立图层不变"
    );
    let preview = service.export_preview(true).unwrap();
    let corner = pixel(&preview.rgba, preview.width, 4, 4);
    assert!(corner[0] > 180 && corner[1] < 70, "新底应可见：{corner:?}");
}

#[test]
fn subject_lock_blocks_prepare_and_old_background_or_match_lock_blocks_adoption() {
    // 主体锁定：不能发起生成草稿。
    let (service, _root, _src) = setup("locks-subject");
    let mut tree = LayerComposition::new();
    let mut subject = subject_node(80, vec![match_adjustment(5, false)]);
    subject.locked = true;
    tree.root.children = vec![subject, solid_node(3, [0.0, 0.25, 1.0], Some(2))];
    service.set_layer_composition(Some(tree)).unwrap();
    service.commit().unwrap();
    service.set_generative_transport(SolidCandidateTransport::new(1024, 1024, [220, 40, 20]));
    let error = service
        .generative_draft_prepare(background_input(2, "sunset"))
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.generative.subject_locked");

    // 旧底锁定：草稿可生成候选，但采用被拒且不改文档、草稿保留。
    for lock_match in [false, true] {
        let (service, _root, _src) = setup(if lock_match { "lock-match" } else { "lock-bg" });
        let mut tree = LayerComposition::new();
        let subject = subject_node(80, vec![match_adjustment(5, lock_match)]);
        let mut background = solid_node(3, [0.0, 0.25, 1.0], Some(2));
        background.locked = !lock_match;
        tree.root.children = vec![subject, background];
        service.set_layer_composition(Some(tree.clone())).unwrap();
        service.commit().unwrap();
        let revision_before = service.revision().unwrap();
        let preview_before = service.export_preview(true).unwrap().rgba;
        service.set_generative_transport(SolidCandidateTransport::new(1024, 1024, [220, 40, 20]));
        let view = service
            .generative_draft_prepare(background_input(2, "sunset"))
            .unwrap();
        service
            .generative_send_confirm(view.draft_id, view.confirmation_token.unwrap())
            .unwrap();
        let _ready = wait_candidate(&service, view.draft_id);
        let error = service
            .generative_adopt_background(view.draft_id)
            .unwrap_err();
        assert_eq!(
            error.stable_code(),
            if lock_match {
                "service.generative.match_locked"
            } else {
                "service.generative.background_locked"
            }
        );
        assert_eq!(service.revision().unwrap(), revision_before);
        assert_eq!(service.document().unwrap().layer_composition, Some(tree));
        assert_eq!(service.export_preview(true).unwrap().rgba, preview_before);
        let still = service.generative_draft_view(view.draft_id).unwrap();
        assert_eq!(still.status.phase, "candidate", "锁定冲突不丢草稿");
    }
}
