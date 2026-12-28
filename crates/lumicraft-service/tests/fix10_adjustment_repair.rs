//! FIX10 · 任务 11：根/组/层调整、改目标与范围投影、旧图层修复记录与普通修复入口。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "服务集成测试按场景顺序展开断言"
)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use image::RgbaImage;
use lumicraft_core::{
    AdjustmentParams, AutoSelectKind, BlendOp, ComponentGeometry, CoverageRect, EdgeAdjust,
    GradientEnd, LayerBlendMode, LayerComposition, LayerKind, LayerMaskRef, LayerNode, ManualMask,
    ManualMaskSegment, MaskComponent, NodeTransform, ParamSet, PhotoSource, PixelRegion,
    RANGE_GEOMETRY_VERSION, RANGE_OBJECT_SCHEMA_VERSION, ROOT_NODE_ID, RangeKind, RangeObjectRef,
    RenderTarget, RepairRef, RepairSpot, SolidColor,
};
use lumicraft_service::archive::StoredRangeObject;
use lumicraft_service::layer_adjustment::{CopyManualMaskReq, ProjectAdjustmentMaskReq};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    ViewportSignature,
};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, context_for};

static VIEW_INTENT: AtomicU64 = AtomicU64::new(1);
static FRAME_SEQ: AtomicU64 = AtomicU64::new(1);

fn write_colored_png(root: &Fix10Root, name: &str, width: u32, height: u32) -> PathBuf {
    let path = root.photos().join(name);
    let image = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            (40u32.wrapping_add(x.wrapping_mul(7)) % 256) as u8,
            (70u32.wrapping_add(y.wrapping_mul(5)) % 256) as u8,
            (110u32.wrapping_add((x + y).wrapping_mul(3)) % 256) as u8,
            255,
        ])
    });
    image.save(&path).unwrap();
    path
}

fn photo_node(id: u64) -> LayerNode {
    LayerNode {
        id,
        name: "主图".to_string(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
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

fn solid_node(id: u64, color: [f32; 3]) -> LayerNode {
    LayerNode {
        id,
        name: format!("纯色-{id}"),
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
        background_for: None,
        children: Vec::new(),
    }
}

fn adjustment_node(id: u64, params: AdjustmentParams) -> LayerNode {
    LayerNode {
        id,
        name: format!("调整-{id}"),
        kind: LayerKind::Adjustment(params),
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

fn group_node(id: u64, scale: u16, children: Vec<LayerNode>) -> LayerNode {
    LayerNode {
        id,
        name: "组".to_string(),
        kind: LayerKind::Group,
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform {
            scale_percent: scale,
            ..NodeTransform::default()
        },
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children,
    }
}

fn put_range(
    service: &EditorService,
    object_id: &str,
    source_hex: &str,
    source_size: (u32, u32),
    width: u32,
    height: u32,
    sample: impl Fn(u32, u32) -> f32,
) -> (String, String) {
    let reference = RangeObjectRef {
        object_id: object_id.to_string(),
        kind: RangeKind::Auto(AutoSelectKind::Subject),
        schema: RANGE_OBJECT_SCHEMA_VERSION,
        source_hex: source_hex.to_string(),
        source_size,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: source_size.0,
            y1: source_size.1,
        },
        width,
        height,
        content_id: String::new(),
        geometry_interpretation: RANGE_GEOMETRY_VERSION,
        object_version: 1,
    };
    let mut samples = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            samples.push(sample(x, y).clamp(0.0, 1.0));
        }
    }
    let coverage =
        lumicraft_core::build_range_coverage(&reference, width, height, samples.into()).unwrap();
    let content_id = coverage.content_id().to_string();
    let mut stored_ref = reference;
    stored_ref.content_id.clone_from(&content_id);
    let stored = StoredRangeObject::new(stored_ref, &coverage);
    service
        .archive()
        .unwrap()
        .put_range_object(&stored)
        .unwrap();
    (object_id.to_string(), content_id)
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

fn detached_mask_ref(object_id: &str, content_id: &str) -> LayerMaskRef {
    LayerMaskRef {
        detached_transform: Some(Box::new(NodeTransform::default())),
        ..mask_ref(object_id, content_id)
    }
}

fn preview_region(service: &EditorService, region: PixelRegion) -> lumicraft_io::Srgb8 {
    let intent = VIEW_INTENT.fetch_add(1, Ordering::SeqCst);
    let seq = FRAME_SEQ.fetch_add(1, Ordering::SeqCst);
    let published = service
        .publish_viewport(
            intent,
            ViewportSignature {
                width: 64,
                height: 48,
                dpr_milli: 1000,
                pan_x: 0,
                pan_y: 0,
            },
        )
        .unwrap();
    let decision = service
        .request_preview_published_scoped(
            seq,
            published,
            RenderTarget::Region(region),
            Observation::After,
            None,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).unwrap().pixels
}

fn crop_rgba(full: &lumicraft_io::Srgb8, region: PixelRegion) -> Vec<u8> {
    let stride = full.width as usize * 4;
    let row_len = region.width as usize * 4;
    let mut out = Vec::with_capacity(row_len * region.height as usize);
    for row in 0..region.height {
        let start = (region.y as usize + row as usize) * stride + region.x as usize * 4;
        out.extend_from_slice(&full.rgba[start..start + row_len]);
    }
    out
}

fn pixel_at(image: &lumicraft_io::Srgb8, x: u32, y: u32) -> [u8; 4] {
    let index = ((y * image.width + x) * 4) as usize;
    [
        image.rgba[index],
        image.rgba[index + 1],
        image.rgba[index + 2],
        image.rgba[index + 3],
    ]
}

fn grayish(px: [u8; 4]) -> bool {
    let max = px[0].max(px[1]).max(px[2]);
    let min = px[0].min(px[1]).min(px[2]);
    max - min <= 2
}

#[test]
fn root_group_and_layer_adjustments_share_preview_export_band_region_and_undo() {
    const W: u32 = 1024;
    const H: u32 = 260;
    let root = Fix10Root::new("adj-scopes");
    let service = root.service();
    let photo = write_colored_png(&root, "photo.png", W, H);
    root.open_group(&service, std::slice::from_ref(&photo));
    let source_hex = service.current_binding().unwrap().sha256;
    let source_size = (W, H);
    let (layer_mask_id, layer_mask_content) = put_range(
        &service,
        "adj-layer-mask",
        &source_hex,
        source_size,
        W,
        H,
        |x, _| if x < W / 2 { 1.0 } else { 0.0 },
    );
    let (root_mask_id, root_mask_content) = put_range(
        &service,
        "adj-root-mask",
        &source_hex,
        source_size,
        W,
        H,
        |x, _| if x >= W / 2 { 1.0 } else { 0.0 },
    );
    let mut base = LayerComposition::new();
    let group = group_node(10, 50, vec![solid_node(11, [0.8, 0.2, 0.1])]);
    base.root.children = vec![photo_node(2), group];
    assert!(base.validate().is_ok());
    service
        .confirm_layer_tree(Some(base.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let baseline = service.export_preview(true).unwrap();

    let mut adjusted = base.clone();
    adjusted.root.children[0].children.push(adjustment_node(
        20,
        AdjustmentParams {
            exposure_ev: 1.0,
            ..AdjustmentParams::default()
        },
    ));
    adjusted.root.children[0].children[0].mask =
        Some(mask_ref(&layer_mask_id, &layer_mask_content));
    adjusted.root.children[1].children.push(adjustment_node(
        12,
        AdjustmentParams {
            saturation: -1.0,
            ..AdjustmentParams::default()
        },
    ));
    adjusted.root.children.push(adjustment_node(
        14,
        AdjustmentParams {
            saturation: -1.0,
            ..AdjustmentParams::default()
        },
    ));
    adjusted.root.children[2].mask = Some(mask_ref(&root_mask_id, &root_mask_content));
    assert!(adjusted.validate().is_ok(), "调整树应满足结构约束");
    let receipt = service
        .confirm_layer_tree(
            Some(adjusted.clone()),
            &context_for(&service, Some(1), Some(2)),
        )
        .unwrap();
    assert_eq!(receipt.revision, 2);
    let full = service.export_preview(true).unwrap();
    assert_eq!((full.width, full.height), (W, H));

    let left_top = pixel_at(&full, 10, 10);
    let base_left_top = pixel_at(&baseline, 10, 10);
    assert!(
        left_top[0..3].iter().map(|v| u32::from(*v)).sum::<u32>()
            > base_left_top[0..3]
                .iter()
                .map(|v| u32::from(*v))
                .sum::<u32>()
                + 40,
        "层内调整只提亮照片左侧: base={base_left_top:?} adjusted={left_top:?}"
    );
    assert!(
        !grayish(left_top),
        "组内与整幅调整不外溢到组外左侧: {left_top:?}"
    );
    let center_left = pixel_at(&full, W / 2 - 5, H / 2);
    let base_center = pixel_at(&baseline, W / 2 - 5, H / 2);
    assert!(
        !grayish(base_center),
        "基线组内纯色应保有颜色: {base_center:?}"
    );
    assert!(
        grayish(center_left),
        "组内调整只去饱和组内结果: {center_left:?}"
    );
    let right_top = pixel_at(&full, W - 10, 10);
    assert!(
        grayish(right_top),
        "根调整在合成后去饱和右半成片: {right_top:?}"
    );

    // 区域取片与整幅同源。
    let region = PixelRegion {
        x: W / 2 - 20,
        y: 40,
        width: 80,
        height: 60,
    };
    let region_frame = preview_region(&service, region);
    assert_eq!(
        region_frame.rgba,
        crop_rgba(&full, region),
        "区域预览应与整幅像素一致"
    );

    // 整幅 PNG 导出（宽度 1024 时 260 行跨 2 个行带）应与预览回读一致。
    let target = root.out().join("adjusted.png");
    let task = match service
        .submit_export(ExportSpec {
            snapshot: service.committed().unwrap(),
            format: OutputFormat::Png,
            target: target.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("导出槽不应忙"),
    };
    service.run_export(task.id).unwrap();
    let exported = image::open(&target).unwrap().to_rgba8();
    assert_eq!((exported.width(), exported.height()), (W, H));
    assert_eq!(exported.as_raw(), &full.rgba, "整幅分带导出应与预览一致");

    service.undo().unwrap();
    assert_eq!(service.document().unwrap().layer_composition, Some(base));
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        baseline.rgba,
        "一次撤销恢复调整前画面"
    );
    service.close_archive().unwrap();
}

#[test]
fn masked_adjustment_retarget_projects_range_and_undo_restores_original() {
    const W: u32 = 40;
    const H: u32 = 30;
    let root = Fix10Root::new("adj-retarget");
    let service = root.service();
    let photo = write_colored_png(&root, "photo.png", W, H);
    root.open_group(&service, std::slice::from_ref(&photo));
    let source_hex = service.current_binding().unwrap().sha256;
    let (mask_id, mask_content) = put_range(
        &service,
        "retarget-source-mask",
        &source_hex,
        (W, H),
        W,
        H,
        |x, _| if x < W / 2 { 1.0 } else { 0.0 },
    );
    let mut tree = LayerComposition::new();
    let mut primary = photo_node(2);
    let mut adjustment = adjustment_node(
        3,
        AdjustmentParams {
            exposure_ev: 1.0,
            ..AdjustmentParams::default()
        },
    );
    adjustment.mask = Some(mask_ref(&mask_id, &mask_content));
    primary.children.push(adjustment);
    tree.root.children.push(primary);
    assert!(tree.validate().is_ok());
    service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let before = service.export_preview(true).unwrap();
    assert!(
        pixel_at(&before, 5, 15)[1] > pixel_at(&before, 35, 15)[1],
        "原蒙版只提亮左半"
    );

    // 投影只写范围对象不改确认文档；过期身份拒绝。
    let stale = service
        .project_adjustment_mask(&ProjectAdjustmentMaskReq {
            confirm: context_for(&service, Some(0), Some(2)),
            adjustment_id: 3,
            target_id: ROOT_NODE_ID,
        })
        .unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.revision");
    let projected = service
        .project_adjustment_mask(&ProjectAdjustmentMaskReq {
            confirm: context_for(&service, Some(1), Some(2)),
            adjustment_id: 3,
            target_id: ROOT_NODE_ID,
        })
        .unwrap();
    assert!(projected.object_id.starts_with("layer-mask-"));
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&projected.object_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.reference.source_size,
        (W, H),
        "投影绑定新目标输出网格"
    );

    let mut moved = tree.clone();
    let mut adjustment = moved.root.children[0].children.remove(0);
    adjustment.mask = Some(detached_mask_ref(
        &projected.object_id,
        &projected.content_id,
    ));
    moved.root.children.push(adjustment);
    assert!(moved.validate().is_ok());
    let receipt = service
        .confirm_layer_tree(
            Some(moved.clone()),
            &context_for(&service, Some(1), Some(3)),
        )
        .unwrap();
    assert_eq!(receipt.revision, 2);
    let after = service.export_preview(true).unwrap();
    assert_eq!(
        after.rgba, before.rgba,
        "投影到新目标输出网格后可见范围保持一致"
    );

    service.undo().unwrap();
    assert_eq!(service.document().unwrap().layer_composition, Some(tree));
    assert_eq!(service.export_preview(true).unwrap().rgba, before.rgba);
    service.close_archive().unwrap();
}

#[test]
fn named_manual_mask_can_be_projected_to_adjustment_target_range() {
    const W: u32 = 40;
    const H: u32 = 30;
    let root = Fix10Root::new("adj-copy-range");
    let service = root.service();
    let photo = write_colored_png(&root, "photo.png", W, H);
    root.open_group(&service, std::slice::from_ref(&photo));
    let segment = ManualMaskSegment::new(vec![ManualMask {
        id: 1,
        name: "左半范围".to_string(),
        enabled: true,
        components: vec![MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Lasso {
                points: vec![
                    GradientEnd { x: 0.0, y: 0.0 },
                    GradientEnd { x: 20.0, y: 0.0 },
                    GradientEnd { x: 20.0, y: 30.0 },
                    GradientEnd { x: 0.0, y: 30.0 },
                ],
                feather: 0.0,
            },
        }],
        edge: EdgeAdjust::default(),
        refine: Vec::new(),
        inverted: false,
        params: ParamSet::default(),
        boundary: None,
        protection: None,
    }]);
    service.set_manual_masks(Some(segment)).unwrap();
    service.commit().unwrap();
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        photo_node(2),
        adjustment_node(
            3,
            AdjustmentParams {
                saturation: -1.0,
                ..AdjustmentParams::default()
            },
        ),
    ];
    assert!(tree.validate().is_ok());
    service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(1), Some(1)))
        .unwrap();
    let before = service.export_preview(true).unwrap();
    assert!(grayish(pixel_at(&before, 8, 15)), "未带范围时整幅去饱和");
    assert!(
        grayish(pixel_at(&before, 34, 15)),
        "未带范围时右半同样去饱和"
    );

    let projected = service
        .copy_manual_mask_to_layer(&CopyManualMaskReq {
            confirm: context_for(&service, Some(2), Some(2)),
            node_id: 3,
            manual_mask_id: Some(1),
        })
        .unwrap();
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&projected.object_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        stored.reference.source_size,
        (W, H),
        "整幅调整目标绑定输出网格"
    );

    let mut with_mask = tree;
    with_mask.root.children[1].mask = Some(detached_mask_ref(
        &projected.object_id,
        &projected.content_id,
    ));
    service
        .confirm_layer_tree(Some(with_mask), &context_for(&service, Some(2), Some(3)))
        .unwrap();
    let after = service.export_preview(true).unwrap();
    assert!(
        grayish(pixel_at(&after, 8, 15)),
        "命名蒙版投影到整幅调整左半后只去饱和左半"
    );
    assert!(!grayish(pixel_at(&after, 34, 15)), "蒙版外右半保持原色");
    service.close_archive().unwrap();
}

#[test]
fn legacy_layer_repair_record_is_preserved_by_ordinary_repair_and_undo() {
    const W: u32 = 48;
    const H: u32 = 32;
    let root = Fix10Root::new("adj-repair-legacy");
    let service = root.service();
    let photo = write_colored_png(&root, "photo.png", W, H);
    root.open_group(&service, std::slice::from_ref(&photo));
    let mut tree = LayerComposition::new();
    let mut primary = photo_node(2);
    primary.children.push(LayerNode {
        id: 3,
        name: "旧修复".to_string(),
        kind: LayerKind::Repair(RepairRef {
            photo_id: 2,
            object_id: "legacy-repair".to_string(),
            content_id: "legacy-content".to_string(),
            enabled: true,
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
    tree.root.children.push(primary);
    assert!(tree.validate().is_ok());
    service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let baseline = service.export_preview(true).unwrap();

    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::RepairSpot(RepairSpot {
                id: 1,
                center: GradientEnd { x: 24.5, y: 16.5 },
                radius: 6,
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let doc = service.document().unwrap();
    assert_eq!(doc.repair_spots.len(), 1, "普通修复进入主图配方");
    assert_eq!(
        doc.layer_composition,
        Some(tree.clone()),
        "普通修复不改写旧图层修复记录及其所属照片"
    );
    let repaired = service.export_preview(true).unwrap();
    assert_ne!(repaired.rgba, baseline.rgba, "普通修复应改变成片像素");

    service.undo().unwrap();
    let undone = service.document().unwrap();
    assert!(undone.repair_spots.is_empty(), "撤销移除普通修复");
    assert_eq!(
        undone.layer_composition,
        Some(tree),
        "撤销后旧图层修复记录仍保留"
    );
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);
    service.close_archive().unwrap();
}

#[test]
fn masked_adjustment_root_to_photo_projection_preserves_visible_range() {
    const W: u32 = 40;
    const H: u32 = 30;
    let root = Fix10Root::new("adj-retarget-photo");
    let service = root.service();
    let photo = write_colored_png(&root, "photo.png", W, H);
    root.open_group(&service, std::slice::from_ref(&photo));
    let source_hex = service.current_binding().unwrap().sha256;
    let (mask_id, mask_content) = put_range(
        &service,
        "root-source-mask",
        &source_hex,
        (W, H),
        W,
        H,
        |x, _| if x >= W / 2 { 1.0 } else { 0.0 },
    );
    let mut tree = LayerComposition::new();
    let mut adjustment = adjustment_node(
        3,
        AdjustmentParams {
            saturation: -1.0,
            ..AdjustmentParams::default()
        },
    );
    adjustment.mask = Some(mask_ref(&mask_id, &mask_content));
    tree.root.children = vec![photo_node(2), adjustment];
    assert!(tree.validate().is_ok());
    service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let before = service.export_preview(true).unwrap();
    assert!(grayish(pixel_at(&before, 32, 15)), "整幅调整右半去饱和");
    assert!(!grayish(pixel_at(&before, 8, 15)), "整幅调整左半保持原色");

    let projected = service
        .project_adjustment_mask(&ProjectAdjustmentMaskReq {
            confirm: context_for(&service, Some(1), Some(2)),
            adjustment_id: 3,
            target_id: 2,
        })
        .unwrap();
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&projected.object_id)
        .unwrap()
        .unwrap();
    assert_eq!(stored.reference.source_size, (W, H), "投影绑定主图源网格");

    let mut moved = tree.clone();
    let mut adjustment = moved.root.children.pop().unwrap();
    adjustment.mask = Some(detached_mask_ref(
        &projected.object_id,
        &projected.content_id,
    ));
    moved.root.children[0].children.push(adjustment);
    assert!(moved.validate().is_ok());
    service
        .confirm_layer_tree(Some(moved), &context_for(&service, Some(1), Some(3)))
        .unwrap();
    let after = service.export_preview(true).unwrap();
    assert_eq!(
        after.rgba, before.rgba,
        "整幅范围投影到主图网格后可见范围保持一致"
    );
    service.close_archive().unwrap();
}
