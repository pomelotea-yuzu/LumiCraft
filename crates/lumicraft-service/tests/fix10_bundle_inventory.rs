//! FIX10 · 任务 14：经正式服务入口盘点完整备份清单的版本、历史、保存点与冻结票依赖。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "集成测试按场景顺序展开断言"
)]

use std::time::Duration;

use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use lumicraft_core::{
    CompositionAssetRef, LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform,
    PhotoSource, SnapshotRef,
};
use lumicraft_service::batch_export::{BatchStart, ExportScope};
use lumicraft_service::version_snapshot_flow::RenderSavedVersionSnapshotReq;
use lumicraft_service::{ParamValue, VariantRequest};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, batch_request, context_for};

fn write_rgba(path: &std::path::Path, width: u32, height: u32) {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        Rgba([
            u8::try_from(40 + (x * 7) % 200).unwrap(),
            u8::try_from(60 + (y * 5) % 180).unwrap(),
            150,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn managed_node(id: u64, asset: CompositionAssetRef) -> LayerNode {
    LayerNode {
        id,
        name: format!("照片-{id}"),
        kind: LayerKind::Photo(PhotoSource::ManagedImage { asset }),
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

fn snapshot_node(id: u64, snapshot: SnapshotRef) -> LayerNode {
    LayerNode {
        id,
        name: format!("固定画面-{id}"),
        kind: LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot }),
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

#[test]
fn bundle_inventory_counts_managed_dependencies_from_real_documents() {
    let root = Fix10Root::new("bundle-inventory");
    let service = root.service();
    let photo = root.write_png("photo.png", 55, 24, 16);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);

    // 固定版本画面与受管合成素材：真实发布，分别进入受管目录。
    let variant = service.variant_list().unwrap().into_iter().next().unwrap();
    let ctx = context_for(&service, None, None);
    let snapshot = service
        .render_saved_version_snapshot(&RenderSavedVersionSnapshotReq {
            activation_id: service.activation_id(),
            workspace_id: ctx.workspace_id.clone(),
            photo_id: ctx.photo_id.clone(),
            variant_id: variant.variant_id.clone(),
            revision_token: Some(variant.revision_token.clone()),
        })
        .unwrap();
    let asset_path = root.photos().join("badge.png");
    write_rgba(&asset_path, 8, 8);
    let asset = service
        .import_composition_asset(&asset_path, "badge")
        .unwrap();

    // 图层树文档同时引用受管素材与固定画面，并建立保存点与第二个版本。
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        primary_node(2),
        managed_node(3, asset),
        snapshot_node(4, snapshot),
    ];
    let revision = service.revision().unwrap_or(0);
    service
        .confirm_layer_tree(Some(tree), &context_for(&service, Some(revision), Some(1)))
        .unwrap();
    root.flush_saved(&service, 2);
    service.save_point_create("起点").unwrap();

    let workspace = service.workspace_snapshot().unwrap();
    let info = service.variant_info().unwrap();
    service
        .variant_save_as(VariantRequest {
            workspace_id: workspace.id.clone(),
            photo_id: workspace.current.clone().unwrap(),
            activation_id: service.activation_id(),
            variant_id: Some(info.variant_id.clone()),
            name: Some("版本 B".to_string()),
            abandon: false,
            target_variant_id: None,
        })
        .unwrap();
    let _ = service.flush_saves(Duration::from_secs(15));

    // 冻结队列也引用同一份版本文档。
    let out = root.root().join("out-inventory");
    std::fs::create_dir_all(&out).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&batch_request(&service, &out, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();

    let summary = service.bundle_inventory().unwrap();
    let count = |kind: &str| summary.by_kind.get(kind).copied().unwrap_or(0);
    assert!(
        count("composition_asset") >= 1,
        "版本/历史/冻结票文档引用的受管合成素材必须归集: {:?}",
        summary.by_kind
    );
    assert!(
        count("version_snapshot") >= 1,
        "文档引用的固定版本快照必须归集: {:?}",
        summary.by_kind
    );
    assert!(
        count("original") >= 1,
        "原片绑定必须保留: {:?}",
        summary.by_kind
    );
    assert!(summary.dependency_count >= 3);
    service.close_archive().unwrap();
}
