//! FIX10 · 任务 8：编组、解组、剪贴与同父背景约束的层序、输出像素与一次撤销。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "服务集成测试按场景顺序展开断言"
)]

use lumicraft_core::{
    LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource, SolidColor,
    TreeInputs, compose_tree_on_o_grid,
};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, context_for};

fn photo_node(id: u64) -> LayerNode {
    LayerNode {
        id,
        name: format!("照片-{id}"),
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

fn solid_node(id: u64, color: [f32; 3], opacity: u8) -> LayerNode {
    LayerNode {
        id,
        name: format!("纯色-{id}"),
        kind: LayerKind::Solid(SolidColor {
            color,
            interpretation: 1,
        }),
        visible: true,
        locked: false,
        opacity,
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

fn base_tree() -> LayerComposition {
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        photo_node(2),
        solid_node(3, [0.8, 0.1, 0.1], 100),
        solid_node(4, [0.1, 0.1, 0.8], 60),
    ];
    tree
}

fn group_node(children: Vec<LayerNode>) -> LayerNode {
    LayerNode {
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
        children,
    }
}

fn grouped_tree() -> LayerComposition {
    let base = base_tree();
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        base.root.children[0].clone(),
        group_node(base.root.children[1..].to_vec()),
    ];
    tree.validate().expect("编组树应满足同父与剪贴约束");
    tree
}

#[test]
fn grouping_and_ungrouping_preserve_order_pixels_and_single_undo() {
    let root = Fix10Root::new("layer-group-pixels");
    let service = root.service();
    let photo = root.write_png("photo.png", 16, 48, 32);
    root.open_group(&service, std::slice::from_ref(&photo));

    let base = base_tree();
    let first = service
        .confirm_layer_tree(Some(base.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    assert_eq!(first.revision, 1);
    let before = service.export_preview(true).unwrap();

    let grouped = grouped_tree();
    let second = service
        .confirm_layer_tree(
            Some(grouped.clone()),
            &context_for(&service, Some(1), Some(2)),
        )
        .unwrap();
    assert_eq!(second.revision, 2);
    let after = service.export_preview(true).unwrap();
    assert_eq!((after.width, after.height), (before.width, before.height));
    assert_eq!(after.rgba, before.rgba, "无损编组前后成片像素应一致");

    let doc = service.document().unwrap();
    let tree = doc.layer_composition.expect("确认文档应保留图层树");
    assert_eq!(
        tree.root
            .children
            .iter()
            .map(|node| node.id)
            .collect::<Vec<_>>(),
        vec![2, 5],
        "组应落在原整体层序位置"
    );
    assert_eq!(
        tree.root.children[1]
            .children
            .iter()
            .map(|node| node.id)
            .collect::<Vec<_>>(),
        vec![3, 4],
        "组内相对层序应与原列表一致"
    );
    assert_eq!(service.undo_depth(), 2);

    service.undo().unwrap();
    assert_eq!(
        service.document().unwrap().layer_composition,
        Some(base.clone()),
        "一次撤销恢复未编组的原层序"
    );
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        before.rgba,
        "撤销后实际输出像素恢复"
    );

    service.redo().unwrap();
    assert_eq!(
        service.document().unwrap().layer_composition,
        Some(grouped.clone())
    );
    let revision = service.revision().unwrap();
    let ungrouped = service
        .confirm_layer_tree(
            Some(base.clone()),
            &context_for(&service, Some(revision), Some(3)),
        )
        .unwrap();
    assert_eq!(ungrouped.revision, revision + 1);
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        before.rgba,
        "无损解组前后成片像素应一致"
    );
    service.undo().unwrap();
    assert_eq!(
        service.document().unwrap().layer_composition,
        Some(grouped),
        "一次撤销恢复整个组"
    );
    service.close_archive().unwrap();
}

#[test]
fn consecutive_clip_layers_share_base_and_undo_as_one_step() {
    let root = Fix10Root::new("layer-clip-pixels");
    let service = root.service();
    let photo = root.write_png("photo.png", 19, 48, 32);
    root.open_group(&service, std::slice::from_ref(&photo));

    let mut base = LayerComposition::new();
    base.root.children = vec![photo_node(2), solid_node(3, [0.8, 0.3, 0.2], 100)];
    assert!(base.validate().is_ok());
    service
        .confirm_layer_tree(Some(base.clone()), &context_for(&service, Some(0), Some(1)))
        .unwrap();
    let before = service.export_preview(true).unwrap();

    let mut clipped = base.clone();
    let mut first = solid_node(4, [0.3, 0.8, 0.4], 100);
    first.clip_to = Some(3);
    let mut second = solid_node(5, [0.5, 0.5, 0.5], 100);
    second.clip_to = Some(3);
    second.blend = LayerBlendMode::Multiply;
    clipped.root.children.push(first);
    clipped.root.children.push(second);
    clipped.validate().expect("连续剪贴应共享同一底层");
    let receipt = service
        .confirm_layer_tree(
            Some(clipped.clone()),
            &context_for(&service, Some(1), Some(2)),
        )
        .unwrap();
    assert_eq!(receipt.revision, 2);
    let after = service.export_preview(true).unwrap();
    assert_ne!(after.rgba, before.rgba, "两层剪贴应实际改变成片像素");

    service.undo().unwrap();
    assert_eq!(
        service.document().unwrap().layer_composition,
        Some(base),
        "连续剪贴与解除作为一次可撤销步"
    );
    assert_eq!(service.export_preview(true).unwrap().rgba, before.rgba);
    service.close_archive().unwrap();
}

#[test]
fn core_clip_evaluator_and_validator_agree_on_consecutive_layers() {
    let mut tree = LayerComposition::new();
    let mut base = solid_node(2, [0.8, 0.8, 0.8], 100);
    base.mask = Some(lumicraft_core::LayerMaskRef {
        object_id: "mask-1".to_string(),
        content_id: "c-mask-1".to_string(),
        enabled: true,
        inset: 0,
        smooth: 0,
        feather: 0,
        defringe: false,
        detached_transform: None,
        relative_transform: None,
    });
    let mut first = solid_node(3, [0.5, 0.5, 0.5], 100);
    first.clip_to = Some(2);
    let mut second = solid_node(4, [0.5, 0.5, 0.5], 100);
    second.clip_to = Some(2);
    second.blend = LayerBlendMode::Multiply;
    tree.root.children = vec![base, first, second];
    tree.validate().expect("连续剪贴树应合法");
    let inputs = TreeInputs {
        masks: vec![lumicraft_core::NodeMask {
            node_id: 2,
            coverage: vec![0.4],
        }],
        ..TreeInputs::default()
    };
    let mut frame = vec![0.0; 4];
    compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
    assert!(
        (frame[3] - 0.4).abs() < 1e-5,
        "底层轮廓 alpha 保持={frame:?}"
    );
    assert!(
        (frame[0] - 0.25).abs() < 1e-5,
        "两层剪贴应连续写回成片={frame:?}"
    );
}
