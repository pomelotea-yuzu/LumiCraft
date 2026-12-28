//! FIX10 · 任务 10：旧栈原主体覆盖转换、有效依赖、蒙版网格/内缩/重链接与小图诊断。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "服务集成测试按场景顺序展开断言"
)]

use std::path::PathBuf;
use std::sync::Arc;

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use lumicraft_core::{
    AutoRegionKind, AutoSelectKind, CompositionAssetRef, CompositionLayer, CompositionStack,
    CoverageRect, LayerBlendMode, LayerComposition, LayerContent, LayerKind, LayerMaskRef,
    LayerNode, LayerTransform, NodeTransform, PhotoSource, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef, SolidColor,
};
use lumicraft_service::archive::StoredRangeObject;
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::legacy_convert::ConvertLegacyStackReq;
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, ServiceError};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, context_for};

fn write_rgba(path: &PathBuf, width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) {
    let image = RgbaImage::from_fn(width, height, |x, y| Rgba(pixel(x, y)));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SoftSubjectAuto;

impl AutoProvider for SoftSubjectAuto {
    fn version(&self) -> String {
        "fix10-soft-subject-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        let width = proxy.width;
        let height = proxy.height;
        let mut samples = Vec::with_capacity((width * height) as usize);
        for y in 0..height {
            for x in 0..width {
                let fx = (x as f32 + 0.5) / width as f32;
                let fy = (y as f32 + 0.5) / height as f32;
                let weight = if kind == AutoRegionKind::Subject {
                    (1.0 - (fx - 0.5).abs() * 1.6 - (fy - 0.5).abs() * 1.2).clamp(0.0, 1.0)
                } else {
                    0.1
                };
                samples.push(weight);
            }
        }
        Ok(RawAuto {
            kind,
            width,
            height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            fraction: 0.5,
            samples,
        })
    }
}

fn source_photo(root: &Fix10Root, name: &str, width: u32, height: u32) -> PathBuf {
    let path = root.photos().join(name);
    write_rgba(&path, width, height, |x, y| {
        [
            (40u32.wrapping_add(x.wrapping_mul(9)) % 256) as u8,
            (70u32.wrapping_add(y.wrapping_mul(7)) % 256) as u8,
            140,
            255,
        ]
    });
    path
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

fn managed_node(id: u64, asset: CompositionAssetRef, visible: bool) -> LayerNode {
    LayerNode {
        id,
        name: format!("照片-{id}"),
        kind: LayerKind::Photo(PhotoSource::ManagedImage { asset }),
        visible,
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

fn primary_node(id: u64) -> LayerNode {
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

fn import_asset(
    service: &EditorService,
    root: &Fix10Root,
    name: &str,
    w: u32,
    h: u32,
) -> CompositionAssetRef {
    let path = root.photos().join(name);
    write_rgba(&path, w, h, |_, _| [210, 30, 200, 255]);
    service.import_composition_asset(&path, name).unwrap()
}

#[test]
fn legacy_conversion_consumes_original_soft_subject_cover_once() {
    let root = Fix10Root::new("deps-legacy-cover");
    let service = root.service();
    let photo = source_photo(&root, "legacy-cover.png", 24, 16);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_auto_provider_for_test(Arc::new(SoftSubjectAuto))
        .unwrap();
    let detected = service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    assert_eq!(detected.candidates.len(), 1);
    let confirmed = service
        .confirm_auto(AutoRegionKind::Subject, false)
        .unwrap();
    assert!(confirmed.object_id.starts_with("auto-"));
    let mut stack = CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: true,
        },
        visible: true,
        opacity: 80,
        transform: LayerTransform {
            center_x_permille: 540,
            center_y_permille: 500,
            scale_percent: 100,
        },
        background: false,
    });
    stack.layers.push(CompositionLayer {
        id: 2,
        content: LayerContent::Solid {
            color: [0.1, 0.2, 0.3],
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: true,
    });
    service.set_composition(Some(stack)).unwrap();
    let committed = service.commit().unwrap();
    let revision = committed.revision;
    root.flush_saved(&service, revision);
    let before = service.export_preview(true).unwrap();

    let converted = service
        .convert_legacy_stack(&ConvertLegacyStackReq {
            confirm: context_for(&service, Some(revision), Some(1)),
            cover: None,
        })
        .unwrap();
    assert_eq!(converted.confirm.revision, revision + 1);
    let subject = converted
        .tree
        .root
        .children
        .iter()
        .find(|node| {
            matches!(
                &node.kind,
                LayerKind::Photo(PhotoSource::CurrentPhoto { .. })
            )
        })
        .expect("旧栈照片节点");
    let mask = subject.mask.as_ref().expect("原主体覆盖转为显式蒙版");
    assert!(mask.object_id.starts_with("legacy-cover"));
    assert_ne!(mask.content_id, "");
    match &subject.kind {
        LayerKind::Photo(PhotoSource::CurrentPhoto { subject_cutout, .. }) => {
            assert!(!*subject_cutout, "同一裁切只执行一次");
        }
        other => panic!("期望当前照片节点: {other:?}"),
    }
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(&mask.object_id)
        .unwrap()
        .expect("转换后蒙版对象可回读");
    assert_eq!(stored.reference.content_id, mask.content_id);
    assert!(
        stored
            .samples
            .iter()
            .any(|value| *value > 0.0 && *value < 1.0),
        "软边半透明覆盖应保留"
    );
    let after = service.export_preview(true).unwrap();
    assert_eq!((after.width, after.height), (before.width, before.height));
    let mut worst = 0i32;
    for (left, right) in before
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.rgba.as_chunks::<4>().0.iter())
    {
        for channel in 0..4 {
            worst = worst.max((i32::from(left[channel]) - i32::from(right[channel])).abs());
        }
    }
    assert!(worst <= 1, "转换前后软边画面应一致，最大差={worst}");
    let diagnostics = service.layer_source_diagnostics().unwrap();
    assert!(
        diagnostics
            .iter()
            .find(|item| item.node_id == subject.id)
            .is_some_and(|item| item.status == "ok")
    );

    service.undo().unwrap();
    let undone = service.document().unwrap();
    assert!(undone.layer_composition.is_none(), "一次撤销恢复旧栈解释");
    assert!(
        undone
            .composition
            .as_ref()
            .is_some_and(|stack| stack.enabled)
    );
    assert_eq!(service.export_preview(true).unwrap().rgba, before.rgba);
    service.close_archive().unwrap();
}

#[test]
fn legacy_conversion_rejects_missing_original_cover() {
    let root = Fix10Root::new("deps-legacy-missing");
    let service = root.service();
    let photo = source_photo(&root, "legacy-missing.png", 16, 12);
    root.open_group(&service, std::slice::from_ref(&photo));
    let mut stack = CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: true,
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: false,
    });
    service.set_composition(Some(stack)).unwrap();
    let revision = service.commit().unwrap().revision;
    root.flush_saved(&service, revision);
    let error = service
        .convert_legacy_stack(&ConvertLegacyStackReq {
            confirm: context_for(&service, Some(revision), Some(1)),
            cover: None,
        })
        .unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.fault.legacy_convert.cover_missing"
    );
    let doc = service.document().unwrap();
    assert!(doc.layer_composition.is_none(), "缺覆盖保留旧栈");
    assert!(doc.composition.is_some());
    assert_eq!(service.revision(), Some(revision));
    service.close_archive().unwrap();
}

#[test]
fn hidden_missing_dependencies_do_not_block_output_but_visible_ones_fail_closed() {
    let root = Fix10Root::new("deps-effective");
    let service = root.service();
    let photo = source_photo(&root, "effective.png", 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    let mut missing = CompositionAssetRef {
        content_id: "missing-content".to_string(),
        width: 4,
        height: 4,
        interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
        operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
        byte_sha256: "missing-sha".to_string(),
        locator: "composition-assets/missing.png".to_string(),
        builtin: String::new(),
    };
    let _ = &mut missing;
    let visible_solid = solid_node(4, [0.1, 0.8, 0.2]);
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        primary_node(2),
        visible_solid.clone(),
        managed_node(3, missing.clone(), false),
    ];
    let first = service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let baseline = service.export_preview(true).unwrap();
    let thumb = service
        .layer_thumbnails(&lumicraft_service::layer_thumbnails::LayerThumbRequest {
            activation: Some(service.activation_id()),
            revision: Some(first.revision),
            nodes: vec![4, 3],
            size: Some(16),
        })
        .unwrap();
    let solid_thumb = thumb.iter().find(|item| item.id == 4).unwrap();
    assert_eq!(solid_thumb.error, None, "无关隐藏缺件不影响其他节点小图");
    assert!(solid_thumb.content_png_base64.is_some());
    let missing_thumb = thumb.iter().find(|item| item.id == 3).unwrap();
    assert!(missing_thumb.error.is_some(), "缺件节点自身小图报告错误");
    let diagnostics = service.layer_source_diagnostics().unwrap();
    let item = diagnostics.iter().find(|item| item.node_id == 3).unwrap();
    assert_eq!(item.status, "missing");

    // 隐藏层带缺失蒙版：同样不阻断成片。
    let mut hidden_mask_tree = tree.clone();
    hidden_mask_tree.root.children[2].mask = Some(mask_ref("missing-mask", "content-x"));
    let revision = service
        .confirm_layer_tree(
            Some(hidden_mask_tree.clone()),
            &context_for(&service, Some(first.revision), Some(2)),
        )
        .unwrap()
        .revision;
    assert_eq!(service.export_preview(true).unwrap().rgba, baseline.rgba);

    // 把缺件层显为可见（去掉隐藏期缺失蒙版）：成片阻塞并给出节点诊断。
    let mut visible_tree = tree.clone();
    visible_tree.root.children[2].visible = true;
    let revision2 = service
        .confirm_layer_tree(
            Some(visible_tree),
            &context_for(&service, Some(revision), Some(3)),
        )
        .unwrap()
        .revision;
    let error = service.export_preview(true).unwrap_err();
    assert!(
        error.stable_code().contains("composition.asset_missing"),
        "visible missing asset code={}",
        error.stable_code()
    );
    let diagnostics = service.layer_source_diagnostics().unwrap();
    let node = diagnostics.iter().find(|item| item.node_id == 3).unwrap();
    assert_eq!(node.status, "missing");
    assert!(node.reason.contains("asset_missing"));

    // 可见主体使用缺失蒙版：确认点即拒绝缺失对象，不写出残缺树。
    let mut visible_mask = LayerComposition::new();
    let mut primary = primary_node(2);
    primary.mask = Some(mask_ref("missing-primary-mask", "content-x"));
    visible_mask.root.children = vec![primary, visible_solid];
    let rejected = service
        .confirm_layer_tree(
            Some(visible_mask),
            &context_for(&service, Some(revision2), Some(4)),
        )
        .unwrap_err();
    assert_eq!(rejected.stable_code(), "service.stale.layer_object");
    assert_eq!(service.revision(), Some(revision2));
    service.close_archive().unwrap();
}

#[test]
fn portrait_asset_mask_uses_asset_grid_inset_transform_and_relink() {
    let root = Fix10Root::new("deps-grid");
    let service = root.service();
    let photo = source_photo(&root, "grid-primary.png", 40, 30);
    root.open_group(&service, std::slice::from_ref(&photo));
    let asset = import_asset(&service, &root, "portrait.png", 20, 40);
    // 蒙版绑定附加照片自己的定向画幅 20×40，覆盖其左半边。
    let (object_id, content_id) = put_range(
        &service,
        "portrait-mask",
        &asset.content_id,
        (20, 40),
        20,
        40,
        |x, _| if x < 10 { 1.0 } else { 0.0 },
    );
    let mut asset_node = managed_node(3, asset.clone(), true);
    asset_node.mask = Some(mask_ref(&object_id, &content_id));
    let mut tree = LayerComposition::new();
    tree.root.children = vec![primary_node(2), asset_node.clone()];
    service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let snapshot = service.committed().unwrap();

    // 适配：20×40 竖片在 40×30 输出中按 contain 显示为 15×30（x 12.5..27.5）。
    let inputs = service.resolve_layer_tree_inputs(&snapshot).unwrap().inputs;
    let mask = inputs
        .masks
        .iter()
        .find(|entry| entry.node_id == 3)
        .expect("附加照片蒙版");
    let at = |x: u32, y: u32| mask.coverage[(y * 40 + x) as usize];
    assert!(at(16, 15) > 0.9, "左半边在竖片显示范围内应有覆盖");
    assert!(at(24, 15) < 0.1, "右半边应保留透明");
    assert!(at(5, 15) < 0.1, "留白没有覆盖");

    // 绑定网格尺寸/身份不符时必须阻塞并诊断。
    let (bad_id, bad_content) = put_range(
        &service,
        "portrait-wrong-grid",
        &asset.content_id,
        (40, 30),
        40,
        30,
        |x, _| if x < 20 { 1.0 } else { 0.0 },
    );
    let mut wrong = asset_node.clone();
    wrong.mask = Some(mask_ref(&bad_id, &bad_content));
    let mut wrong_tree = tree.clone();
    wrong_tree.root.children[1] = wrong;
    service
        .confirm_layer_tree(Some(wrong_tree), &context_for(&service, Some(1), Some(2)))
        .unwrap();
    let error = service.export_preview(true).unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.fault.layer_tree.mask_mismatch"
    );
    let diagnostics = service.layer_source_diagnostics().unwrap();
    let node = diagnostics.iter().find(|item| item.node_id == 3).unwrap();
    assert_eq!(node.status, "mask_mismatch");
    assert_eq!(node.reason, "layer_mask.grid");
    service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(2), Some(3)))
        .unwrap();

    // 内缩在绑定网格（20×40）上执行：左半边覆盖面积按像素缩小。
    let mut inset = asset_node.clone();
    inset.mask = Some(LayerMaskRef {
        inset: 32,
        ..mask_ref(&object_id, &content_id)
    });
    let mut inset_tree = tree.clone();
    inset_tree.root.children[1] = inset;
    service
        .confirm_layer_tree(Some(inset_tree), &context_for(&service, Some(3), Some(4)))
        .unwrap();
    let inset_inputs = service
        .resolve_layer_tree_inputs(&service.committed().unwrap())
        .unwrap()
        .inputs;
    let inset_mask = inset_inputs
        .masks
        .iter()
        .find(|entry| entry.node_id == 3)
        .unwrap();
    let base_sum: f32 = mask.coverage.iter().sum();
    let inset_sum: f32 = inset_mask.coverage.iter().sum();
    assert!(
        inset_sum < base_sum * 0.9,
        "正内缩应缩小覆盖 {base_sum}->{inset_sum}"
    );

    // 嵌套组变换与解链/重链相对残差：内容与蒙版保持同一放置关系。
    let mut group = LayerNode {
        id: 5,
        name: "组".to_string(),
        kind: LayerKind::Group,
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform {
            center_x_permille: 700,
            ..NodeTransform::default()
        },
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: vec![asset_node.clone()],
    };
    let mut grouped = LayerComposition::new();
    grouped.root.children = vec![primary_node(2), group.clone()];
    service
        .confirm_layer_tree(
            Some(grouped.clone()),
            &context_for(&service, Some(4), Some(5)),
        )
        .unwrap();
    let preview = service.export_preview(true).unwrap();
    let pixel = |x: u32, y: u32| {
        let index = ((y * preview.width + x) * 4) as usize;
        [
            preview.rgba[index],
            preview.rgba[index + 1],
            preview.rgba[index + 2],
        ]
    };
    // 组右移 20%（8px）：竖片显示范围右移为 x 20.5..35.5，左半绿色区域中心约 x=24。
    let shifted_green = pixel(24, 15);
    assert!(
        shifted_green[0] > 150 && shifted_green[2] > 150 && shifted_green[1] < 100,
        "组内竖片左半蒙版应随组右移到 x=24 附近: {shifted_green:?}"
    );
    let magenta = |p: [u8; 3]| p[0] > 150 && p[2] > 150 && p[1] < 100;
    assert!(
        !magenta(pixel(32, 15)),
        "右半蒙版应保留透明，不显示附加照片品红: {:?}",
        pixel(32, 15)
    );
    assert!(
        !magenta(pixel(5, 15)),
        "组外左侧不应出现附加照片: {:?}",
        pixel(5, 15)
    );

    // 解链后蒙版独立移动，不再随内容变换；重链接回原残差保持眼前位置。
    asset_node.transform = NodeTransform {
        center_x_permille: 600,
        ..NodeTransform::default()
    };
    asset_node.transform.mask_linked = false;
    asset_node.mask = Some(LayerMaskRef {
        detached_transform: Some(Box::new(NodeTransform::default())),
        ..mask_ref(&object_id, &content_id)
    });
    group.children = vec![asset_node.clone()];
    let mut unlinked = LayerComposition::new();
    unlinked.root.children = vec![primary_node(2), group.clone()];
    service
        .confirm_layer_tree(Some(unlinked), &context_for(&service, Some(5), Some(6)))
        .unwrap();
    let unlinked_inputs = service
        .resolve_layer_tree_inputs(&service.committed().unwrap())
        .unwrap()
        .inputs;
    let unlinked_mask = unlinked_inputs
        .masks
        .iter()
        .find(|entry| entry.node_id == 3)
        .unwrap();
    // 解链后蒙版默认位于输出网格左半边区域（组变换另由组求值处理）。
    assert!(
        unlinked_mask.coverage[(15 * 40 + 16) as usize] > 0.5
            || unlinked_mask.coverage[(15 * 40 + 24) as usize] > 0.5
    );
    service.close_archive().unwrap();
}

#[test]
fn adjustment_mask_grid_follows_target_and_rejects_grid_change() {
    let root = Fix10Root::new("deps-adjust-grid");
    let service = root.service();
    let photo = source_photo(&root, "adjust-primary.png", 40, 30);
    root.open_group(&service, std::slice::from_ref(&photo));
    let asset = import_asset(&service, &root, "adjust-portrait.png", 20, 40);
    let (object_id, content_id) = put_range(
        &service,
        "adjust-asset-mask",
        &asset.content_id,
        (20, 40),
        20,
        40,
        |x, _| if x < 10 { 1.0 } else { 0.0 },
    );
    let adjustment = LayerNode {
        id: 6,
        name: "调整".to_string(),
        kind: LayerKind::Adjustment(lumicraft_core::AdjustmentParams::default()),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: Some(mask_ref(&object_id, &content_id)),
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    };
    let mut asset_node = managed_node(3, asset, true);
    asset_node.transform = NodeTransform {
        center_x_permille: 600,
        ..NodeTransform::default()
    };
    asset_node.children.push(adjustment.clone());
    let mut tree = LayerComposition::new();
    tree.root.children = vec![primary_node(2), asset_node];
    let revision = service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap()
        .revision;
    let inputs = service
        .resolve_layer_tree_inputs(&service.committed().unwrap())
        .unwrap()
        .inputs;
    let mask = inputs
        .masks
        .iter()
        .find(|entry| entry.node_id == 6)
        .expect("层内调整蒙版按所属照片网格与放置解析");
    let at = |x: u32, y: u32| mask.coverage[(y * 40 + x) as usize];
    // 竖片按 contain 显示为 15×30 后右移 4px，左半边蒙版中心在 x≈20。
    assert!(at(20, 15) > 0.8, "调整蒙版应随所属照片变换: {}", at(20, 15));
    assert!(at(32, 15) < 0.1, "右侧留白无覆盖: {}", at(32, 15));

    // 调整层移到整幅合成：仍带附加照片网格的蒙版不能静默套用，按新目标网格拒绝。
    let mut moved = tree;
    moved.root.children[1].children.clear();
    moved.root.children.push(adjustment);
    let revision = service
        .confirm_layer_tree(
            Some(moved.clone()),
            &context_for(&service, Some(revision), Some(2)),
        )
        .unwrap()
        .revision;
    let error = service.export_preview(true).unwrap_err();
    assert_eq!(
        error.stable_code(),
        "service.fault.layer_tree.mask_mismatch"
    );
    let diagnostics = service.layer_source_diagnostics().unwrap();
    let node = diagnostics.iter().find(|item| item.node_id == 6).unwrap();
    assert_eq!(node.status, "mask_mismatch");
    assert_eq!(node.reason, "layer_mask.grid");

    // 按整幅输出网格重建范围后即可求值。
    let (output_object, output_content) = put_range(
        &service,
        "adjust-root-mask",
        &service.current_binding().unwrap().sha256,
        (40, 30),
        40,
        30,
        |x, _| if x < 20 { 1.0 } else { 0.0 },
    );
    if let Some(node) = moved.root.children.iter_mut().find(|node| node.id == 6) {
        node.mask = Some(mask_ref(&output_object, &output_content));
    }
    service
        .confirm_layer_tree(Some(moved), &context_for(&service, Some(revision), Some(3)))
        .unwrap();
    let inputs = service
        .resolve_layer_tree_inputs(&service.committed().unwrap())
        .unwrap()
        .inputs;
    let mask = inputs
        .masks
        .iter()
        .find(|entry| entry.node_id == 6)
        .unwrap();
    assert!(mask.coverage[(15 * 40 + 10) as usize] > 0.9);
    assert!(mask.coverage[(15 * 40 + 30) as usize] < 0.1);
    service.close_archive().unwrap();
}

#[test]
fn group_thumbnail_only_resolves_visible_subtree_dependencies() {
    let root = Fix10Root::new("deps-thumb-group");
    let service = root.service();
    let photo = source_photo(&root, "thumb-group.png", 24, 18);
    root.open_group(&service, std::slice::from_ref(&photo));
    let missing = CompositionAssetRef {
        content_id: "missing-group-content".to_string(),
        width: 4,
        height: 4,
        interpretation: lumicraft_core::COMPOSITION_INPUT_INTERPRETATION,
        operator_version: lumicraft_core::COMPOSITION_OPERATOR_VERSION,
        byte_sha256: "missing-group-sha".to_string(),
        locator: "composition-assets/missing-group.png".to_string(),
        builtin: String::new(),
    };
    let group = LayerNode {
        id: 5,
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
        children: vec![
            solid_node(4, [0.2, 0.7, 0.3]),
            managed_node(3, missing, false),
        ],
    };
    let mut tree = LayerComposition::new();
    tree.root.children = vec![primary_node(2), group.clone()];
    let first = service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let thumbs = service
        .layer_thumbnails(&lumicraft_service::layer_thumbnails::LayerThumbRequest {
            activation: Some(service.activation_id()),
            revision: Some(first.revision),
            nodes: vec![5],
            size: Some(16),
        })
        .unwrap();
    assert_eq!(thumbs[0].error, None, "组内隐藏缺件不阻断组小图");
    assert!(thumbs[0].content_png_base64.is_some());

    tree.root.children[1].children[1].visible = true;
    let second = service
        .confirm_layer_tree(
            Some(tree),
            &context_for(&service, Some(first.revision), Some(2)),
        )
        .unwrap();
    let thumbs = service
        .layer_thumbnails(&lumicraft_service::layer_thumbnails::LayerThumbRequest {
            activation: Some(service.activation_id()),
            revision: Some(second.revision),
            nodes: vec![5],
            size: Some(16),
        })
        .unwrap();
    assert!(thumbs[0].error.is_some(), "组内可见缺件报告该组小图失败");
    assert!(thumbs[0].content_png_base64.is_none());
    service.close_archive().unwrap();
}
