//! FIX10 · 任务 12：从确切保存版本渲染固定画面；受管素材与画面对象完整身份与原子发布。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::assert_is_empty,
    reason = "服务集成测试按场景顺序展开断言"
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Barrier};
use std::time::Duration;

use image::{DynamicImage, RgbaImage};
use lumicraft_core::{
    COMPOSITION_INPUT_INTERPRETATION, COMPOSITION_OPERATOR_VERSION, CompositionAssetRef,
    LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    SnapshotRef,
};
use lumicraft_service::budget::{BudgetConfig, ResourceBudget};
use lumicraft_service::compositing::{CompositionAssetProvider, RawLayerAsset};
use lumicraft_service::composition_asset::{
    LocalFileCompositionProvider, decode_content_id, decode_managed_content_id,
    managed_asset_content_id,
};
use lumicraft_service::version_snapshot::{load_version_snapshot, version_snapshot_content_id};
use lumicraft_service::version_snapshot_flow::RenderSavedVersionSnapshotReq;
use lumicraft_service::{EditorService, ParamValue, SaveState};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::{Fix10Root, context_for};

fn managed_node(id: u64, asset: CompositionAssetRef) -> LayerNode {
    LayerNode {
        id,
        name: "受管素材".to_string(),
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
        name: "固定版本".to_string(),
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

fn variant_request(service: &EditorService, name: &str) -> lumicraft_service::VariantRequest {
    let ws = service.workspace_snapshot().unwrap();
    let info = service.variant_info().unwrap();
    lumicraft_service::VariantRequest {
        workspace_id: ws.id,
        photo_id: ws.current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: Some(info.variant_id),
        name: Some(name.to_string()),
        abandon: false,
        target_variant_id: None,
    }
}

#[test]
fn saved_version_snapshot_renders_exact_revision_and_survives_edits_cold_open_and_replacement() {
    let root = Fix10Root::new("snapshot-saved");
    let service = root.service();
    let photo = root.write_png("photo.png", 11, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let saved_preview = service.export_preview(true).unwrap();
    let variant = service.variant_list().unwrap().into_iter().next().unwrap();
    assert_eq!(variant.revision, 1);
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
    assert_eq!(snapshot.revision, 1);
    assert_eq!((snapshot.width, snapshot.height), (32, 24));
    let source = snapshot.source.clone().expect("固定画面保留来源身份");
    assert!(!source.photo_id.is_empty());
    assert_eq!(source.version_id, variant.variant_id);
    assert_eq!(source.revision_token, variant.revision_token);
    assert_eq!(
        load_version_snapshot(root.data_root(), &snapshot)
            .unwrap()
            .samples
            .len(),
        32 * 24 * 4
    );

    // 同一画面另存为第二个命名版本：共享像素对象，但保留各自的版本身份与修订令牌。
    let second = service
        .variant_save_as(variant_request(&service, "副本"))
        .unwrap();
    let duplicate = service
        .render_saved_version_snapshot(&RenderSavedVersionSnapshotReq {
            activation_id: service.activation_id(),
            workspace_id: ctx.workspace_id.clone(),
            photo_id: ctx.photo_id.clone(),
            variant_id: second.variant.variant_id.clone(),
            revision_token: Some(second.variant.revision_token.clone()),
        })
        .unwrap();
    assert_eq!(
        duplicate.object_id, snapshot.object_id,
        "同画面复用像素对象"
    );
    assert_eq!(duplicate.content_id, snapshot.content_id);
    let duplicate_source = duplicate.source.clone().unwrap();
    assert_ne!(duplicate_source.version_id, source.version_id);
    assert_ne!(duplicate_source.revision_token, source.revision_token);
    assert_eq!(duplicate_source.photo_id, source.photo_id);
    assert_eq!(
        load_version_snapshot(root.data_root(), &duplicate)
            .unwrap()
            .samples,
        load_version_snapshot(root.data_root(), &snapshot)
            .unwrap()
            .samples
    );

    // 当前版继续改版后：旧修订令牌渲染被拒，原快照对象仍保持原像素。
    service
        .set_param("exposure.ev", ParamValue::F32(1.5))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 2);
    let stale = service
        .render_saved_version_snapshot(&RenderSavedVersionSnapshotReq {
            activation_id: service.activation_id(),
            workspace_id: ctx.workspace_id.clone(),
            photo_id: ctx.photo_id.clone(),
            variant_id: second.variant.variant_id.clone(),
            revision_token: Some(second.variant.revision_token.clone()),
        })
        .unwrap_err();
    assert_eq!(stale.stable_code(), "service.stale.variant_revision");
    let latest = service
        .render_saved_version_snapshot(&RenderSavedVersionSnapshotReq {
            activation_id: service.activation_id(),
            workspace_id: ctx.workspace_id.clone(),
            photo_id: ctx.photo_id.clone(),
            variant_id: second.variant.variant_id.clone(),
            revision_token: None,
        })
        .unwrap();
    assert_ne!(latest.content_id, snapshot.content_id, "新修订画面身份改变");
    assert_ne!(latest.object_id, snapshot.object_id);

    // 用固定画面添层：当前文档改版不影响图层画面，预览与所选保存修订一致。
    let mut tree = LayerComposition::new();
    tree.root.children.push(snapshot_node(2, snapshot.clone()));
    assert!(tree.validate().is_ok());
    service
        .confirm_layer_tree(Some(tree.clone()), &context_for(&service, Some(2), Some(1)))
        .unwrap();
    let fixed_preview = service.export_preview(true).unwrap();
    assert_eq!(
        fixed_preview.rgba, saved_preview.rgba,
        "固定版本图层保持所选修订画面"
    );

    // 显式换内容：保留层 ID 与放置，改为新修订画面并一步撤销。
    let mut replaced = tree.clone();
    replaced.root.children[0] = snapshot_node(2, latest.clone());
    service
        .confirm_layer_tree(Some(replaced), &context_for(&service, Some(3), Some(2)))
        .unwrap();
    let replaced_preview = service.export_preview(true).unwrap();
    assert_ne!(replaced_preview.rgba, fixed_preview.rgba, "替换后画面改变");
    assert_eq!(
        load_version_snapshot(root.data_root(), &snapshot)
            .unwrap()
            .samples
            .len(),
        32 * 24 * 4,
        "旧快照对象仍可读取"
    );
    service.undo().unwrap();
    assert_eq!(
        service.export_preview(true).unwrap().rgba,
        fixed_preview.rgba,
        "一次撤销恢复旧固定画面"
    );

    // 保存并冷开（新服务实例、内存缓存清空）：仍按固定版本对象出图。
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(
        matches!(saved, SaveState::Saved { .. }),
        "保存未落定: {saved:?}"
    );
    service.close_archive().unwrap();
    let reopened = root.service();
    reopened.open(&photo).unwrap();
    assert_eq!(
        reopened
            .document()
            .unwrap()
            .layer_composition
            .unwrap()
            .root
            .children[0]
            .kind,
        LayerKind::Photo(PhotoSource::VersionSnapshot {
            snapshot: snapshot.clone()
        })
    );
    assert_eq!(
        reopened.export_preview(true).unwrap().rgba,
        fixed_preview.rgba,
        "冷开后固定版本画面一致"
    );
    reopened.close_archive().unwrap();
}

#[test]
fn managed_assets_publish_with_complete_identity_atomically_and_read_legacy_objects() {
    let root = Fix10Root::new("asset-complete");
    let data_root = root.data_root().to_path_buf();
    let provider = Arc::new(LocalFileCompositionProvider::new(
        &data_root,
        Arc::new(ResourceBudget::new(BudgetConfig::default())),
    ));

    // 像素序列相同但宽高不同：内容身份与对象路径必须区分，互不覆盖。
    let wide_path = root.photos().join("wide.png");
    let square_path = root.photos().join("square.png");
    for (path, w, h) in [(&wide_path, 1u32, 4u32), (&square_path, 2, 2)] {
        let image =
            DynamicImage::ImageRgba8(RgbaImage::from_pixel(w, h, image::Rgba([180, 90, 40, 255])));
        image.save(path).unwrap();
    }
    let wide = provider.import_asset(&wide_path, "wide").unwrap();
    let square = provider.import_asset(&square_path, "square").unwrap();
    assert_ne!(wide.content_id, square.content_id, "宽高进入素材完整身份");
    assert_ne!(wide.locator, square.locator, "同像素异尺寸不争用对象路径");
    let wide_raw = provider
        .load(1, &wide.content_id, "", &wide.locator)
        .unwrap();
    let square_raw = provider
        .load(1, &square.content_id, "", &square.locator)
        .unwrap();
    assert!(wide_raw.matches_ref(&wide));
    assert!(square_raw.matches_ref(&square));
    assert!(!wide_raw.matches_ref(&square), "异尺寸不得按旧摘要误配");

    // 像素与宽高相同、解释/算子不同：身份必须不同，引用核对拒绝。
    let interpretation_two = managed_asset_content_id(
        wide_raw.width,
        wide_raw.height,
        wide_raw.interpretation + 1,
        wide_raw.operator_version,
        &wide_raw.source_kind,
        &wide_raw.rgba,
    );
    assert_ne!(interpretation_two, wide.content_id, "解释进入完整身份");
    let mut wrong_interp = wide.clone();
    wrong_interp.interpretation += 1;
    assert!(!wide_raw.matches_ref(&wrong_interp));

    // 同一源并发导入：全部复用同一完整对象，不残留临时文件。
    let concurrent_source = root.photos().join("concurrent.png");
    DynamicImage::ImageRgba8(RgbaImage::from_pixel(
        6,
        5,
        image::Rgba([20, 200, 120, 255]),
    ))
    .save(&concurrent_source)
    .unwrap();
    let barrier = Arc::new(Barrier::new(6));
    let mut handles = Vec::new();
    for _ in 0..6 {
        let provider = Arc::clone(&provider);
        let source = concurrent_source.clone();
        let barrier = Arc::clone(&barrier);
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            provider.import_asset(&source, "concurrent").unwrap()
        }));
    }
    let refs: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();
    let first = &refs[0];
    for reference in &refs[1..] {
        assert_eq!(reference.content_id, first.content_id);
        assert_eq!(reference.locator, first.locator);
    }
    let loaded = provider
        .load(1, &first.content_id, "", &first.locator)
        .unwrap();
    assert!(loaded.matches_ref(first));

    // 模拟旧对象/损坏最终文件与残留临时文件：重导原子替换完整对象，旧临时不阻塞。
    let assets_dir = data_root.join("composition-assets");
    let file_name = first.locator.rsplit('/').next().unwrap().to_string();
    let final_path = assets_dir.join(&file_name);
    std::fs::write(&final_path, b"partial-interrupted").unwrap();
    let stale_tmp = assets_dir.join(format!(".{file_name}.stale.tmp"));
    std::fs::write(&stale_tmp, b"stale").unwrap();
    let repaired = provider
        .import_asset(&concurrent_source, "concurrent")
        .unwrap();
    assert_eq!(repaired.content_id, first.content_id);
    assert_eq!(repaired.locator, first.locator);
    assert!(
        provider
            .load(1, &repaired.content_id, "", &repaired.locator)
            .unwrap()
            .matches_ref(&repaired)
    );
    let tmp_count = std::fs::read_dir(&assets_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(tmp_count, 1, "旧临时文件保留，新发布不残留临时文件");

    // 旧对象兼容：按旧像素摘要命名与索引的文件仍能读取并通过字段核对。
    let legacy_bytes = std::fs::read(&wide_path).unwrap();
    let legacy_id = decode_content_id(&legacy_bytes).unwrap();
    let complete_id = decode_managed_content_id(&legacy_bytes).unwrap();
    assert_eq!(complete_id, wide.content_id, "解码完整身份与导入一致");
    let legacy_locator = format!(
        "composition-assets/{}.png",
        legacy_id.chars().take(24).collect::<String>()
    );
    let legacy_path = data_root.join(&legacy_locator);
    if let Some(parent) = legacy_path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&legacy_path, &legacy_bytes).unwrap();
    let legacy_ref = CompositionAssetRef {
        content_id: legacy_id.clone(),
        width: 1,
        height: 4,
        interpretation: COMPOSITION_INPUT_INTERPRETATION,
        operator_version: COMPOSITION_OPERATOR_VERSION,
        byte_sha256: wide.byte_sha256.clone(),
        locator: legacy_locator.clone(),
        builtin: String::new(),
    };
    let legacy_raw = provider.load(1, &legacy_id, "", &legacy_locator).unwrap();
    assert!(legacy_raw.matches_ref(&legacy_ref));
    let raw_desc = RawLayerAsset {
        width: 1,
        height: 4,
        rgba: legacy_raw.rgba.clone(),
        byte_sha256: String::new(),
        interpretation: COMPOSITION_INPUT_INTERPRETATION,
        operator_version: COMPOSITION_OPERATOR_VERSION,
        source_kind: "file".to_string(),
        hold: None,
    };
    assert!(raw_desc.matches_ref(&legacy_ref));
    std::fs::remove_file(&stale_tmp).unwrap();
}

#[test]
fn snapshot_identity_includes_dimensions_and_interpretation_for_new_objects() {
    let samples = vec![
        0.1f32, 0.2, 0.3, 1.0, 0.1, 0.2, 0.3, 1.0, 0.1, 0.2, 0.3, 1.0, 0.1, 0.2, 0.3, 1.0,
    ];
    assert_ne!(
        version_snapshot_content_id(4, 1, 1, &samples),
        version_snapshot_content_id(2, 2, 1, &samples)
    );
    assert_ne!(
        version_snapshot_content_id(2, 2, 1, &samples),
        version_snapshot_content_id(2, 2, 2, &samples)
    );
}

#[test]
fn fixed_snapshot_and_managed_asset_restore_from_full_backup_only() {
    let root = Fix10Root::new("bundle-snapshot");
    let service = root.service();
    let photo = root.write_png("photo.png", 17, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let ctx = context_for(&service, None, None);
    let variant = service.variant_list().unwrap().into_iter().next().unwrap();
    let snapshot = service
        .render_saved_version_snapshot(&RenderSavedVersionSnapshotReq {
            activation_id: service.activation_id(),
            workspace_id: ctx.workspace_id.clone(),
            photo_id: ctx.photo_id.clone(),
            variant_id: variant.variant_id.clone(),
            revision_token: Some(variant.revision_token.clone()),
        })
        .unwrap();
    let asset_source = root.write_rgba("overlay.png", 8, 8, |x, y| {
        if (x + y) % 2 == 0 {
            [40, 210, 90, 160]
        } else {
            [200, 40, 140, 90]
        }
    });
    let asset = service
        .import_composition_asset(&asset_source, "叠加")
        .unwrap();
    let mut tree = LayerComposition::new();
    tree.root.children = vec![
        snapshot_node(2, snapshot.clone()),
        managed_node(3, asset.clone()),
    ];
    assert!(tree.validate().is_ok());
    service
        .confirm_layer_tree(Some(tree), &context_for(&service, Some(1), Some(1)))
        .unwrap();
    root.flush_saved(&service, 2);
    let baseline = service.export_preview(true).unwrap();

    // 完整备份携带原片、固定版本画面与受管素材。
    let bundle_dir = root.out().join("bundle");
    let published = service
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    let payloads: Vec<&str> = published
        .manifest
        .payload
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    assert!(
        payloads
            .iter()
            .any(|path| path.starts_with("payload/version_snapshot-")),
        "完整备份应携带固定版本画面: {payloads:?}"
    );
    assert!(
        payloads
            .iter()
            .any(|path| path.starts_with("payload/composition_asset-")),
        "完整备份应携带受管素材: {payloads:?}"
    );
    assert!(published.manifest.missing.is_empty());
    service.close_archive().unwrap();
    drop(service);

    // 恢复到全新数据根，并移除旧数据根、旧原片与备份包，只允许消费恢复结果。
    let data_b = root.root().join("restored-data");
    let ws_b = data_b.join("workspace");
    std::fs::create_dir_all(&ws_b).unwrap();
    let target = EditorService::new();
    target.set_data_root(data_b.clone());
    let summary = target.bundle_precheck(&bundle_dir).unwrap();
    let ticket = summary.ticket.clone();
    let digest = summary.snapshot_digest.clone();
    std::fs::remove_dir_all(&bundle_dir).unwrap();
    std::fs::remove_dir_all(root.data_root()).unwrap();
    std::fs::remove_dir_all(root.photos()).unwrap();
    let originals_target = root.root().join("restored-originals");
    target
        .bundle_confirm_at(&ticket, &digest, Some(&originals_target))
        .unwrap();
    drop(target);

    let reopened = EditorService::new();
    reopened.set_data_root(data_b.clone());
    let boot = reopened.boot_and_attach(&data_b).unwrap();
    assert!(boot.archive_attached);
    let restored_photo = std::fs::read_dir(&originals_target)
        .unwrap()
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .next()
        .expect("备份应恢复原片");
    reopened.open(&restored_photo).unwrap();
    let restored_doc = reopened.document().unwrap();
    let restored_tree = restored_doc.layer_composition.expect("恢复后应保留图层树");
    assert_eq!(restored_tree.root.children.len(), 2);
    assert!(matches!(
        restored_tree.root.children[0].kind,
        LayerKind::Photo(PhotoSource::VersionSnapshot { snapshot: ref snap }) if snap == &snapshot
    ));
    assert!(matches!(
        restored_tree.root.children[1].kind,
        LayerKind::Photo(PhotoSource::ManagedImage { asset: ref restored_asset })
            if restored_asset == &asset
    ));
    assert_eq!(
        reopened.export_preview(true).unwrap().rgba,
        baseline.rgba,
        "仅从完整备份恢复后，固定版本与受管素材画面一致"
    );
    let diagnostics = reopened.layer_source_diagnostics().unwrap();
    assert!(
        diagnostics.iter().all(|item| item.status == "ok"),
        "恢复后的固定版本与受管素材均应可核验: {diagnostics:?}"
    );
    reopened.close_archive().unwrap();
}
