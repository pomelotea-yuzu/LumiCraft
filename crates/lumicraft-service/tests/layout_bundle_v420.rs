//! V4-20 任务14 定向验证：旧整幅票与完整副本。
//!
//! 覆盖：
//! - 含多场景任务、待续套版草稿、受管标识与旧整幅票的完整副本：持久依赖核对；
//! - 迁移后旧目录写保护与新目标核验；
//! - 冻结依赖失联再恢复同一对象，核对受影响行与独立行；
//! - 修改作品／模板、清缓存和重开后仍按冻结内容继续。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    BrushStroke, CanvasBackground, FrameTransform, GradientEnd, LayoutBatchDraft, LayoutBatchRow,
    LayoutDocument, LayoutNode, LayoutNodeKind, LinearRgb, LocalRegion, ParamSet, RegionGeometry,
    SliceSettings, TextContent,
};
use lumicraft_service::backup::bundle::restore::CurrentLibraryState;
use lumicraft_service::gesture::EditPatch;
use lumicraft_service::{
    EditorService, LayoutPreflightConfirmation, OpenSource, RowState, SaveState,
};

static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-bundle-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn attach(root: &Path, data_name: &str) -> (EditorService, PathBuf) {
    let data = root.join(data_name);
    let workspace = data.join("workspace");
    fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.set_data_root(data.clone());
    service.attach_archive(&workspace).unwrap();
    (service, data)
}

fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let image = RgbImage::from_fn(width, height, |_, _| image::Rgb(rgb));
    let mut out = Vec::new();
    DynamicImage::ImageRgb8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn badge_png() -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(16, 8, |x, y| {
        if (4..12).contains(&x) && (2..6).contains(&y) {
            image::Rgba([255, 255, 255, 255])
        } else {
            image::Rgba([0, 0, 0, 0])
        }
    });
    let mut out = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn fake_glyphs(dir: &Path) -> PathBuf {
    let path = dir.join("glyphs.sh");
    fs::write(
        &path,
        "#!/bin/sh\nraster=\"\"\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = \"--raster\" ]; then shift; raster=\"$1\"; fi\n  shift\ndone\nif [ -n \"$raster\" ]; then\n  printf 'LCGLYPH1 8 4\\n' > \"$raster\"\n  head -c 32 /dev/zero | LC_ALL=C tr '\\0' '\\377' >> \"$raster\"\nelse\n  printf '%s' '{\"text\":\"t\",\"size\":24,\"maxWidth\":360,\"primaryFont\":\"Helvetica\",\"lineCount\":1,\"missingGlyphs\":0,\"lines\":[{\"glyphs\":[{\"index\":1,\"x\":0,\"y\":0,\"font\":\"Helvetica\"}]}]}'\nfi\n",
    )
    .unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    path
}

fn confirmation(
    preflight: &lumicraft_service::LayoutExportPreflight,
) -> LayoutPreflightConfirmation {
    LayoutPreflightConfirmation {
        key: preflight.preflight_key.clone(),
        file_name: preflight.file_name.clone(),
        document_key: preflight.document_key.clone(),
        directory_key: preflight.directory_key.clone(),
        mode: preflight.mode.clone(),
        file_names: preflight
            .rows
            .iter()
            .map(|row| row.file_name.clone())
            .collect(),
        draft_id: preflight.draft_id.clone().unwrap_or_default(),
    }
}

fn text_node(node_id: u64, x: i32, y: i32, width: u32, height: u32) -> LayoutNode {
    LayoutNode {
        node_id,
        name: format!("文字 {node_id}"),
        kind: LayoutNodeKind::Text(TextContent {
            lines: vec!["冻结内容".to_string()],
            font_family: "system".to_string(),
            font_size: 20,
            color: LinearRgb {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            },
            ..TextContent::default()
        }),
        transform: FrameTransform {
            x,
            y,
            width,
            height,
            ..FrameTransform::default()
        },
        visible: true,
        locked: false,
        children: Vec::new(),
    }
}

/// 建立含原片绑定、手绘前景、文字、受管标识、切片与模板的完整源库。
fn seed_rich_library(root: &Path) -> (EditorService, PathBuf, String, PathBuf, PathBuf) {
    let originals = root.join("originals");
    fs::create_dir_all(&originals).unwrap();
    let source = originals.join("A.png");
    let source_b = originals.join("B.png");
    fs::write(&source, png(24, 16, [230, 40, 40])).unwrap();
    fs::write(&source_b, png(24, 16, [40, 40, 230])).unwrap();
    let badge_file = root.join("badge.png");
    fs::write(&badge_file, badge_png()).unwrap();
    let (service, data) = attach(root, "data-a");
    service.set_coretext_binary(Some(fake_glyphs(root)));
    service
        .open_group_with_source(&[source.clone(), source_b.clone()], OpenSource::Files)
        .unwrap();
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::LocalRegion(LocalRegion {
                id: 1,
                enabled: true,
                geometry: RegionGeometry::Brush {
                    strokes: vec![BrushStroke {
                        erase: false,
                        radius: 4.0,
                        feather: 0.2,
                        paths: vec![vec![GradientEnd { x: 6.0, y: 8.0 }]],
                    }],
                },
                params: ParamSet::new(),
            })],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    service.commit().unwrap();
    let saved = service.flush_saves(Duration::from_secs(5));
    assert!(matches!(saved, SaveState::Saved { .. }), "{saved:?}");
    let binding = service.layout_freeze_current_source().unwrap();

    let created = service.layout_create_blank(240, 180, "副本作品").unwrap();
    let asset_id = created.asset_id.clone();
    let (rev2, frame_id) = service
        .layout_add_frame(&asset_id, 1, binding.clone(), "副本作品")
        .unwrap();
    let rev3 = service
        .layout_edit_frame(
            &asset_id,
            rev2,
            frame_id,
            &lumicraft_core::FrameEdit {
                transform: Some(lumicraft_core::FrameTransformEdit {
                    x: Some(20),
                    y: Some(20),
                    width: Some(60),
                    height: Some(60),
                    ..lumicraft_core::FrameTransformEdit::default()
                }),
                visible: Some(false),
                ..lumicraft_core::FrameEdit::default()
            },
            "副本作品",
        )
        .unwrap();
    let candidates = service
        .layout_foreground_candidates(&asset_id, frame_id)
        .unwrap();
    let brush = candidates
        .candidates
        .iter()
        .find(|c| c.kind == "brush")
        .expect("手绘蒙版候选");
    let mask = lumicraft_core::LayoutMaskRef {
        object_id: brush.object_id.clone(),
        content_id: brush.content_id.clone(),
        enabled: true,
        inset: 0,
        feather: 0,
    };
    let (rev4, _fg_id) = service
        .layout_adopt_foreground(
            &asset_id,
            rev3,
            frame_id,
            binding.clone(),
            mask,
            None,
            "副本作品",
        )
        .unwrap();
    let (rev5, _badge_node_id) = service
        .layout_import_badge(
            &asset_id,
            rev4,
            &badge_file,
            FrameTransform {
                x: 140,
                y: 100,
                width: 40,
                height: 20,
                ..FrameTransform::default()
            },
            "副本作品",
        )
        .unwrap();
    let mut doc: LayoutDocument = service.layout_open(&asset_id).unwrap().document;
    doc.root.children.push(text_node(99, 10, 10, 120, 30));
    let rev6 = service
        .layout_commit_step(&asset_id, rev5, "副本作品", &doc, "")
        .unwrap();
    let settings = SliceSettings::grid(2, 2);
    let _ = service
        .layout_set_slice_settings(&asset_id, rev6, settings, false, "副本作品")
        .unwrap();
    // 保存个人模板。
    let (tpl_id, _) = service
        .layout_save_as_template(
            &asset_id,
            service.layout_open(&asset_id).unwrap().revision,
            "",
            0,
            "副本模板",
            &lumicraft_core::TemplateSaveOptions::default(),
        )
        .unwrap();
    // 待续套版草稿：模板快照 + 逐行绑定与作品映射。
    let archive = service.archive().unwrap();
    let mut draft = LayoutBatchDraft::new(
        "lb-copy".to_string(),
        tpl_id.clone(),
        1,
        "curation".to_string(),
    );
    draft.template_snapshot = Some(service.layout_open(&tpl_id).unwrap().document);
    let mut row = LayoutBatchRow::new(
        "lb-copy:r0".to_string(),
        binding.content_id.clone(),
        binding.variant_id.clone(),
        binding.revision,
        "A.png".to_string(),
    );
    row.item_id = "item-a".to_string();
    row.source_photo_id = "photo-a".to_string();
    row.binding = Some(binding.clone());
    row.work_asset_id.clone_from(&asset_id);
    draft.rows.push(row);
    let mut row2 = LayoutBatchRow::new(
        "lb-copy:r1".to_string(),
        "missing-content".to_string(),
        String::new(),
        0,
        "B.png".to_string(),
    );
    row2.item_id = "item-b".to_string();
    row2.usable = false;
    row2.reason = Some("source.missing".to_string());
    draft.rows.push(row2);
    archive.create_layout_batch_draft(&mut draft).unwrap();
    drop(archive);
    (service, data, asset_id, badge_file, originals)
}

#[test]
fn full_copy_carries_legacy_and_multi_scene_tickets_batch_draft_and_badge() {
    let root = temp_dir("fullcopy");
    let (service_a, _data_a, asset_id, _badge_file, _originals) = seed_rich_library(&root);
    let out_a = root.join("out-a");
    fs::create_dir_all(&out_a).unwrap();

    // 旧整幅票：模拟 V3-27 旧格式（无冻结普通文字字形标记、单场景）。
    let whole_pre = service_a
        .layout_export_preflight(&asset_id, &out_a, 240, "png", "旧整幅", "whole")
        .unwrap();
    let mut legacy_ticket = service_a
        .layout_export_freeze_preflighted(
            &asset_id,
            &out_a,
            240,
            "png",
            "旧整幅",
            &confirmation(&whole_pre),
        )
        .unwrap();
    legacy_ticket.scene.text_glyphs.clear();
    legacy_ticket.scene.text_glyphs_frozen = false;
    service_a
        .archive()
        .unwrap()
        .put_layout_ticket(&legacy_ticket, "running")
        .unwrap();

    // 切片票（共享整幅规格与场景）。
    let slice_pre = service_a
        .layout_export_preflight(&asset_id, &out_a, 240, "png", "副本切片", "slice")
        .unwrap();
    let slice_ticket = service_a
        .layout_export_freeze_slices_preflighted(
            &asset_id,
            &out_a,
            240,
            "png",
            "副本切片",
            &confirmation(&slice_pre),
        )
        .unwrap();
    assert!(slice_ticket.is_slice());

    // 多场景套版票：两个独立作品各自冻结场景。
    let work2 = service_a.layout_create_blank(100, 60, "第二作品").unwrap();
    let opened = service_a.layout_open(&work2.asset_id).unwrap();
    let mut doc2 = opened.document;
    doc2.background = CanvasBackground::Solid(LinearRgb {
        r: 0.0,
        g: 0.8,
        b: 0.2,
    });
    doc2.root.children.push(text_node(3, 10, 10, 60, 20));
    let _rev2 = service_a
        .layout_commit_step(&work2.asset_id, opened.revision, "第二作品", &doc2, "")
        .unwrap();
    let archive = service_a.archive().unwrap();
    let mut batch_draft = LayoutBatchDraft::new(
        "lb-multiscene".to_string(),
        "tpl".to_string(),
        1,
        "curation".to_string(),
    );
    let mut r1 = LayoutBatchRow::new(
        "lb-multiscene:r1".to_string(),
        "cid-1".to_string(),
        String::new(),
        0,
        "一.png".to_string(),
    );
    r1.work_asset_id.clone_from(&asset_id);
    let mut r2 = LayoutBatchRow::new(
        "lb-multiscene:r3".to_string(),
        "cid-2".to_string(),
        String::new(),
        0,
        "三.png".to_string(),
    );
    r2.work_asset_id = work2.asset_id.clone();
    batch_draft.rows = vec![r1, r2];
    archive.create_layout_batch_draft(&mut batch_draft).unwrap();
    drop(archive);
    let batch_pre = service_a
        .layout_batch_export_preflight("lb-multiscene", &out_a, 240, "png", "多场景")
        .unwrap();
    let batch_ticket = service_a
        .layout_export_freeze_batch_preflighted(
            "lb-multiscene",
            &out_a,
            240,
            "png",
            "多场景",
            &confirmation(&batch_pre),
        )
        .unwrap();
    assert_eq!(batch_ticket.scenes.len(), 2);

    let bundle_dir = root.join("backup.bundle");
    service_a
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    service_a.close_archive().unwrap();
    drop(service_a);

    let restored_originals = root.join("restored-originals");
    fs::create_dir_all(&restored_originals).unwrap();
    let (service_b, data_b) = attach(&root, "data-b");
    let summary = service_b.bundle_precheck(&bundle_dir).unwrap();
    assert!(matches!(
        summary.current_state,
        CurrentLibraryState::Present(_)
    ));
    service_b
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&restored_originals),
        )
        .unwrap();
    service_b.boot_and_attach(&data_b).unwrap();
    service_b.set_coretext_binary(Some(fake_glyphs(&root)));

    // 副本持久依赖：套版草稿、模板快照、受管标识、前景与三类票。
    let draft = service_b.layout_batch_open("lb-copy").unwrap();
    assert_eq!(draft.rows.len(), 2);
    assert_eq!(draft.rows[0].work_asset_id, asset_id);
    assert_eq!(draft.rows[0].item_id, "item-a");
    assert_eq!(draft.rows[1].reason.as_deref(), Some("source.missing"));
    assert!(draft.template_snapshot.is_some());
    assert!(
        service_b
            .archive()
            .unwrap()
            .load_layout_asset(&draft.template_id)
            .unwrap()
            .is_some()
    );
    let badge_resolution = service_b.layout_badge_resolution(&asset_id).unwrap();
    assert_eq!(badge_resolution.len(), 1);
    assert_eq!(badge_resolution[0]["resolvable"], true);
    let fg_diag = service_b.layout_foreground_diagnostics(&asset_id).unwrap();
    assert_eq!(fg_diag.len(), 1);
    assert!(fg_diag[0].resolvable, "{:?}", fg_diag[0]);
    assert!(
        service_b
            .layout_foreground_candidates(&asset_id, 2)
            .unwrap()
            .candidates
            .iter()
            .any(|c| c.kind == "brush")
    );

    let archive_b = service_b.archive().unwrap();
    let legacy = archive_b
        .load_layout_ticket(&legacy_ticket.batch_id)
        .unwrap()
        .unwrap();
    assert!(!legacy.scene.text_glyphs_frozen, "旧整幅票保持旧格式");
    assert_eq!(legacy.scene.source_refs, legacy_ticket.scene.source_refs);
    let slice = archive_b
        .load_layout_ticket(&slice_ticket.batch_id)
        .unwrap()
        .unwrap();
    assert!(slice.is_slice());
    assert_eq!((slice.scene_width, slice.scene_height), (240, 180));
    let batch = archive_b
        .load_layout_ticket(&batch_ticket.batch_id)
        .unwrap()
        .unwrap();
    assert_eq!(batch.scenes.len(), 2);
    assert_eq!(
        batch.rows.iter().map(|r| r.scene_index).collect::<Vec<_>>(),
        vec![0, 1]
    );
    drop(archive_b);

    // 旧整幅票与切片票在副本上仍按冻结内容继续（旧票沿用运行时装配回退）。
    let legacy_status = service_b
        .layout_export_status(&legacy_ticket.batch_id)
        .unwrap();
    assert!(
        !legacy_status.scene.text_glyphs_frozen,
        "旧整幅票在副本中保持旧格式"
    );
    assert_eq!(
        legacy_status.scene.source_refs,
        legacy_ticket.scene.source_refs
    );
    let slice_status = service_b
        .layout_export_status(&slice_ticket.batch_id)
        .unwrap();
    assert!(slice_status.is_slice());
    assert_eq!(
        (slice_status.scene_width, slice_status.scene_height),
        (240, 180)
    );

    // 迁移后的旧目录写保护与新目标核验（对 V4-20 多场景票）。
    let old_out = root.join("out-a");
    let before_old = fs::read_dir(&old_out).unwrap().count();
    let snapshot_old: Vec<_> = fs::read_dir(&old_out)
        .unwrap()
        .flatten()
        .map(|entry| (entry.file_name(), fs::read(entry.path()).unwrap()))
        .collect();
    let new_target = root.join("out-new");
    fs::create_dir_all(&new_target).unwrap();
    let plan = service_b
        .bundle_migration_plan_target("layout", &batch_ticket.batch_id, &new_target)
        .unwrap();
    let _confirmed = service_b
        .bundle_migration_confirm_target(
            "layout",
            &batch_ticket.batch_id,
            &new_target,
            &plan.plan_digest,
        )
        .unwrap();
    let run = service_b.layout_export_run(&batch_ticket.batch_id).unwrap();
    assert!(
        run.rows.iter().all(|row| row.state == RowState::Published),
        "{:?}",
        run.rows
            .iter()
            .map(|r| (&r.state, &r.reason))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        fs::read_dir(&old_out).unwrap().count(),
        before_old,
        "迁移后旧目录不被写入"
    );
    let after_old: Vec<_> = fs::read_dir(&old_out)
        .unwrap()
        .flatten()
        .map(|entry| (entry.file_name(), fs::read(entry.path()).unwrap()))
        .collect();
    assert_eq!(snapshot_old, after_old, "旧目录既有字节不变");
    assert_eq!(
        fs::read_dir(&new_target).unwrap().count(),
        2,
        "新目标目录写出两行"
    );
    assert!(service_b.bundle_migration_status().is_ok());
    service_b.close_archive().unwrap();
    drop(service_b);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn frozen_dependency_loss_recovery_and_work_template_edits_clear_cache() {
    let root = temp_dir("frozenloss");
    let (service_a, data_a, asset_id, _badge_file, _originals) = seed_rich_library(&root);
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    // 冻结带标识的切片票与独立整幅票。
    let slice_pre = service_a
        .layout_export_preflight(&asset_id, &out, 240, "png", "标识切片", "slice")
        .unwrap();
    let slice_ticket = service_a
        .layout_export_freeze_slices_preflighted(
            &asset_id,
            &out,
            240,
            "png",
            "标识切片",
            &confirmation(&slice_pre),
        )
        .unwrap();

    let plain = service_a.layout_create_blank(120, 80, "独立作品").unwrap();
    let opened = service_a.layout_open(&plain.asset_id).unwrap();
    let mut plain_doc = opened.document;
    plain_doc.background = CanvasBackground::Solid(LinearRgb {
        r: 0.9,
        g: 0.1,
        b: 0.1,
    });
    let plain_rev = service_a
        .layout_commit_step(&plain.asset_id, opened.revision, "独立作品", &plain_doc, "")
        .unwrap();
    let plain_pre = service_a
        .layout_export_preflight(&plain.asset_id, &out, 120, "png", "独立整幅", "whole")
        .unwrap();
    let plain_ticket = service_a
        .layout_export_freeze_preflighted(
            &plain.asset_id,
            &out,
            120,
            "png",
            "独立整幅",
            &confirmation(&plain_pre),
        )
        .unwrap();
    assert_eq!(plain_rev, 2);

    // 基线：标识切片与独立整幅都能写出。
    let base_slice = service_a.layout_export_run(&slice_ticket.batch_id).unwrap();
    assert!(
        base_slice
            .rows
            .iter()
            .all(|r| r.state == RowState::Published)
    );
    let base_plain = service_a.layout_export_run(&plain_ticket.batch_id).unwrap();
    assert_eq!(base_plain.rows[0].state, RowState::Published);
    let baseline_plain_bytes = fs::read(out.join(&base_plain.rows[0].file_name)).unwrap();
    let baseline_slice_bytes: Vec<Vec<u8>> = base_slice
        .rows
        .iter()
        .map(|row| fs::read(out.join(&row.file_name)).unwrap())
        .collect();

    // 在标识在位、原作品未改时冻结待续票，后续用于验证失联与恢复。
    let loss_pre = service_a
        .layout_export_preflight(&asset_id, &out, 240, "png", "失联切片", "slice")
        .unwrap();
    let loss_ticket = service_a
        .layout_export_freeze_slices_preflighted(
            &asset_id,
            &out,
            240,
            "png",
            "失联切片",
            &confirmation(&loss_pre),
        )
        .unwrap();

    // 修改原作品与模板（后续确认才生效），清缓存并重开。
    let opened = service_a.layout_open(&asset_id).unwrap();
    let mut edited = opened.document;
    edited.background = CanvasBackground::Solid(LinearRgb {
        r: 0.0,
        g: 0.0,
        b: 1.0,
    });
    service_a
        .layout_commit_step(&asset_id, opened.revision, "改后作品", &edited, "")
        .unwrap();
    let template_id = service_a
        .layout_list(lumicraft_service::LayoutAssetKind::Template)
        .unwrap()[0]
        .asset_id
        .clone();
    let template_rev = service_a.layout_open(&template_id).unwrap().revision;
    service_a
        .layout_rename_template(&template_id, template_rev, "改后模板")
        .unwrap();
    service_a.close_archive().unwrap();
    drop(service_a);
    // 清缓存（移除生成预览/临时文件）后重开同数据根。
    let _ = fs::remove_dir_all(data_a.join("cache"));
    let (service, data_a_again) = attach(&root, "data-a");
    assert_eq!(data_a_again, data_a);
    service.set_coretext_binary(Some(fake_glyphs(&root)));

    // 模拟冻结依赖失联：使用标识的行受阻，独立行继续。
    let managed_dir = data_a.join("composition-assets");
    let managed_badge = fs::read_dir(&managed_dir)
        .unwrap()
        .flatten()
        .find(|entry| entry.path().is_file())
        .expect("受管标识文件")
        .path();
    let moved_badge = root.join("badge-hidden.png");
    fs::rename(&managed_badge, &moved_badge).unwrap();
    let loss_slice = service.layout_export_run(&loss_ticket.batch_id).unwrap();
    assert!(
        loss_slice.rows.iter().all(|r| r.state == RowState::Failed),
        "{:?}",
        loss_slice
            .rows
            .iter()
            .map(|r| (&r.state, &r.reason))
            .collect::<Vec<_>>()
    );
    assert!(
        loss_slice.rows[0]
            .reason
            .as_deref()
            .unwrap_or("")
            .contains("badge_missing")
    );
    let loss_plain = service.layout_export_run(&plain_ticket.batch_id).unwrap();
    assert_eq!(
        loss_plain.rows[0].state,
        RowState::Published,
        "独立行不受影响"
    );
    assert_eq!(
        fs::read(out.join(&loss_plain.rows[0].file_name)).unwrap(),
        baseline_plain_bytes
    );

    // 恢复同一受管标识对象：只补失败行，逐字节与冻结基线一致。
    fs::rename(&moved_badge, &managed_badge).unwrap();
    let recovered = service.layout_export_run(&loss_ticket.batch_id).unwrap();
    assert!(
        recovered
            .rows
            .iter()
            .all(|r| r.state == RowState::Published),
        "{:?}",
        recovered.rows.iter().map(|r| &r.reason).collect::<Vec<_>>()
    );
    for (row, expected) in recovered.rows.iter().zip(baseline_slice_bytes.iter()) {
        assert_eq!(
            fs::read(out.join(&row.file_name)).unwrap(),
            *expected,
            "重开与改作品/模板后仍按冻结内容输出"
        );
    }
    service.close_archive().unwrap();
    drop(service);
    let _ = fs::remove_dir_all(&root);
}
