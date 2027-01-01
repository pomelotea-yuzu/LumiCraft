//! V4-22/任务 8–9 · 选择性恢复发布、单档库事务写入、回执与重复/过期确认。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lumicraft_core::{LOCAL_LUT_INTERPRETATION, LocalLutRef};
use lumicraft_service::backup::selective::{
    DependencyKind, PlanAction, SelectiveConfirmReq, SelectiveOpenResultReq, SelectivePlanReq,
    SelectiveReconnect,
};
use lumicraft_service::{EditorService, ParamValue, SaveState};
use rusqlite::{Connection, params};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v422-commit-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
    use image::{DynamicImage, ImageFormat, RgbImage};
    let img = RgbImage::from_fn(width, height, |_, _| image::Rgb(rgb));
    let mut bytes = Vec::new();
    DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn cube_text() -> String {
    let mut out = String::from("LUT_3D_SIZE 2\n");
    for r in 0..2u8 {
        for g in 0..2u8 {
            for b in 0..2u8 {
                let _ = writeln!(
                    out,
                    "{:.4} {:.4} {:.4}",
                    f32::from(r) * 0.5 + 0.1,
                    f32::from(g) * 0.4 + 0.2,
                    f32::from(b) * 0.3 + 0.15
                );
            }
        }
    }
    out
}

fn flush_saved(service: &EditorService) -> u64 {
    match service.flush_saves(Duration::from_secs(15)) {
        SaveState::Saved { revision } => revision,
        other => panic!("保存未落定: {other:?}"),
    }
}

fn workspace_db(workspace: &Path) -> PathBuf {
    workspace.join("lumicraft.edits.sqlite3")
}

fn count(workspace: &Path, sql: &str) -> i64 {
    let conn = Connection::open(workspace_db(workspace)).unwrap();
    conn.query_row(sql, [], |row| row.get(0)).unwrap()
}

struct Prepared {
    dir: PathBuf,
    bundle: PathBuf,
    target: EditorService,
    workspace: PathBuf,
    source_sha_placeholder: String,
    lut_sha: String,
}

fn prepare(tag: &str) -> Prepared {
    let dir = workdir(tag);
    let shared = dir.join("shared");
    fs::create_dir_all(&shared).unwrap();
    let shot = shared.join("photo.png");
    let shot_bytes = png(24, 16, [40, 60, 80]);
    fs::write(&shot, &shot_bytes).unwrap();
    let source_sha_placeholder = lumicraft_service::backup::file_sha256_from_bytes(&shot_bytes);
    let cube = dir.join("look.cube");
    fs::write(&cube, cube_text()).unwrap();

    // 备份来源库。
    let source_root = dir.join("source-data");
    let source = EditorService::new();
    source.boot_and_attach(&source_root).unwrap();
    source.open(&shot).unwrap();
    let imported = source
        .lut_library()
        .unwrap()
        .import(&cube, "恢复LUT")
        .unwrap();
    let lut_sha = imported.asset.content_sha256.clone();
    let reference = LocalLutRef::new(
        imported.asset.content_sha256.clone(),
        LOCAL_LUT_INTERPRETATION,
        75,
    )
    .unwrap();
    source.apply_lut_patch(&reference).unwrap();
    flush_saved(&source);
    let binding = source.layout_freeze_current_source().unwrap();
    let created = source.layout_create_blank(200, 120, "恢复作品").unwrap();
    source
        .layout_add_frame(&created.asset_id, created.revision, binding, "恢复作品")
        .unwrap();
    let bundle = dir.join("exports/bundle");
    fs::create_dir_all(bundle.parent().unwrap()).unwrap();
    source
        .bundle_publish(&bundle, true, &BTreeMap::new())
        .unwrap();
    source.close_archive().unwrap();
    drop(source);

    // 目标库：已有照片与作品应保持原状。
    let target_root = dir.join("target-data");
    let workspace = target_root.join("workspace");
    let target = EditorService::new();
    target.boot_and_attach(&target_root).unwrap();
    let keep = dir.join("keep.png");
    fs::write(&keep, png(24, 16, [10, 20, 30])).unwrap();
    target.open(&keep).unwrap();
    target
        .set_param("exposure.ev", ParamValue::F32(0.2))
        .unwrap();
    target.commit().unwrap();
    flush_saved(&target);
    target.layout_create_blank(80, 60, "保留作品").unwrap();
    Prepared {
        dir,
        bundle,
        target,
        workspace,
        source_sha_placeholder,
        lut_sha,
    }
}

fn req(candidate_id: &str, selected: &[&str]) -> SelectivePlanReq {
    SelectivePlanReq {
        candidate_id: Some(candidate_id.to_string()),
        selected_item_ids: selected.iter().map(|id| (*id).to_string()).collect(),
        reconnects: Vec::<SelectiveReconnect>::new(),
        skipped_item_ids: Vec::new(),
        renames: Vec::new(),
    }
}

#[test]
fn confirm_publishes_resources_writes_transaction_receipt_and_is_idempotent() {
    let fx = prepare("commit");
    let candidate_id = fx
        .target
        .selective_restore_open(&fx.bundle, "bundle")
        .unwrap()
        .candidate_id;
    let page = fx
        .target
        .selective_restore_catalog(Some(&candidate_id), "", 0, 50)
        .unwrap();
    let photo_item = page
        .items
        .iter()
        .find(|item| item.item_kind == "photo")
        .unwrap()
        .item_id
        .clone();
    let layout_item = page
        .items
        .iter()
        .find(|item| item.item_kind == "layout")
        .unwrap()
        .item_id
        .clone();
    let plan = fx
        .target
        .selective_restore_plan(&req(&candidate_id, &[&photo_item, &layout_item]))
        .unwrap();
    assert_eq!(plan.verification.blocked_item_ids.len(), 0);
    assert_ne!(plan.plan_id, "");
    assert_ne!(plan.plan_digest, "");
    let lut_resource = plan
        .resources
        .iter()
        .find(|resource| resource.kind == DependencyKind::Lut)
        .unwrap();
    assert_eq!(lut_resource.action, PlanAction::AddNew);
    assert_eq!(lut_resource.target_name.as_deref(), Some("恢复LUT"));

    let before_edit = count(&fx.workspace, "SELECT COUNT(*) FROM photo_edit");
    let before_layout = count(&fx.workspace, "SELECT COUNT(*) FROM layout_asset");
    let before_source = count(&fx.workspace, "SELECT COUNT(*) FROM photo_source");

    let result = fx
        .target
        .selective_restore_confirm(&SelectiveConfirmReq {
            plan_id: plan.plan_id.clone(),
        })
        .unwrap();
    assert_eq!(result.candidate_id, candidate_id);
    assert_eq!(result.items.len(), 2);
    let photo_result = result
        .items
        .iter()
        .find(|item| item.item_kind == "photo")
        .unwrap();
    assert_eq!(photo_result.status, "added");
    assert!(photo_result.target_variant_id.is_some());
    assert_eq!(photo_result.target_revision, Some(1));
    let layout_result = result
        .items
        .iter()
        .find(|item| item.item_kind == "layout")
        .unwrap();
    assert_eq!(layout_result.status, "added");
    assert_eq!(layout_result.target_revision, Some(1));

    // 新方案/新作品/新来源落库；旧照片、旧作品保留原状；LUT 受管文件与索引在目标库。
    assert_eq!(
        count(&fx.workspace, "SELECT COUNT(*) FROM photo_edit"),
        before_edit + 1
    );
    assert_eq!(
        count(&fx.workspace, "SELECT COUNT(*) FROM layout_asset"),
        before_layout + 1
    );
    assert_eq!(
        count(&fx.workspace, "SELECT COUNT(*) FROM photo_source"),
        before_source + 1
    );
    let conn = Connection::open(workspace_db(&fx.workspace)).unwrap();
    let lut_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM local_lut WHERE content_sha256 = ?1 COLLATE NOCASE",
            params![fx.lut_sha],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(lut_count, 1);
    let (location, name, interp): (String, String, String) = conn
        .query_row(
            "SELECT location, name, interpretation FROM local_lut WHERE content_sha256 = ?1 COLLATE NOCASE",
            params![fx.lut_sha],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(name, "恢复LUT");
    assert_eq!(interp, LOCAL_LUT_INTERPRETATION);
    assert!(fx.workspace.join(&location).is_file());
    // 原照片指针与保留作品不变。
    let keep_rows: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM photo_edit WHERE variant_name = '默认方案'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(keep_rows >= 1);
    let kept_layout: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM layout_asset WHERE display_name = '保留作品'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept_layout, 1);
    // 回执与共享确认文档已写入。
    let receipt: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM selective_restore_receipt WHERE op_id = ?1 AND status = 'committed'",
            params![result.op_id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(receipt, 1);
    let confirmed: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM layout_confirmed_document WHERE variant_id = ?1",
            params![photo_result.target_variant_id.as_deref().unwrap()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(confirmed, 1);
    drop(conn);

    // 恢复的排版作品可打开，画框已重绑到实际目标修订；照片方案可读。
    let opened_layout = fx.target.layout_open(&layout_result.target_id).unwrap();
    let frame = opened_layout
        .document
        .root
        .children
        .iter()
        .find(|node| node.kind.is_frame())
        .unwrap();
    let lumicraft_core::LayoutNodeKind::Frame {
        binding: Some(binding),
        ..
    } = &frame.kind
    else {
        panic!("画框应带绑定");
    };
    assert_eq!(
        binding.variant_id,
        photo_result.target_variant_id.clone().unwrap()
    );
    assert_eq!(binding.revision, 1);
    assert_ne!(binding.imaging_deps, "");
    let variant_count: i64 = {
        let conn = Connection::open(workspace_db(&fx.workspace)).unwrap();
        conn.query_row(
            "SELECT COUNT(*) FROM photo_edit WHERE variant_id = ?1",
            params![binding.variant_id],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(variant_count, 1);

    // 重复确认同一计划：只返回原操作回执，不重复建立对象或文件。
    let again = fx
        .target
        .selective_restore_confirm(&SelectiveConfirmReq {
            plan_id: plan.plan_id.clone(),
        })
        .unwrap();
    assert_eq!(again, result);
    assert_eq!(
        count(&fx.workspace, "SELECT COUNT(*) FROM photo_edit"),
        before_edit + 1
    );
    assert_eq!(
        count(&fx.workspace, "SELECT COUNT(*) FROM layout_asset"),
        before_layout + 1
    );
    assert_eq!(
        count(
            &fx.workspace,
            "SELECT COUNT(*) FROM selective_restore_receipt"
        ),
        1
    );

    // 重开后的结果查询与按目标 ID 打开：照片方案返回确切绑定，排版作品可查询实际修订。
    let results = fx.target.selective_restore_results().unwrap();
    assert!(results.iter().any(|entry| entry.op_id == result.op_id));
    let layout_open = fx
        .target
        .selective_restore_open_result(&SelectiveOpenResultReq {
            target_kind: "layout".to_string(),
            target_id: layout_result.target_id.clone(),
            target_variant_id: None,
            target_revision: Some(1),
            abandon_unsaved: false,
        })
        .unwrap();
    assert!(layout_open.opened);
    assert_eq!(layout_open.revision, Some(1));
    let photo_open = fx
        .target
        .selective_restore_open_result(&SelectiveOpenResultReq {
            target_kind: "photo".to_string(),
            target_id: photo_result.target_variant_id.clone().unwrap(),
            target_variant_id: photo_result.target_variant_id.clone(),
            target_revision: Some(1),
            abandon_unsaved: false,
        })
        .unwrap();
    assert!(photo_open.opened);
    assert!(photo_open.source_path.is_some());
    assert_eq!(
        photo_open.source_sha256.as_deref(),
        Some(fx.source_sha_placeholder.as_str())
    );
    // 旧代/不存在对象给出稳定错误。
    let missing = fx
        .target
        .selective_restore_open_result(&SelectiveOpenResultReq {
            target_kind: "layout".to_string(),
            target_id: "la-missing".to_string(),
            target_variant_id: None,
            target_revision: None,
            abandon_unsaved: false,
        })
        .unwrap_err();
    assert_eq!(
        missing.stable_code(),
        "service.fault.selective.result_missing"
    );

    // 未保存编辑保护：有未落定保存时拒绝切换，放行保存后可继续。
    let gate = fx.target.save_gate();
    gate.hold_next(1);
    fx.target.open(&fx.dir.join("keep.png")).unwrap();
    fx.target
        .set_param("exposure.ev", ParamValue::F32(0.3))
        .unwrap();
    fx.target.commit().unwrap();
    assert!(gate.wait_paused(Duration::from_secs(5)));
    let blocked = fx
        .target
        .selective_restore_open_result(&SelectiveOpenResultReq {
            target_kind: "layout".to_string(),
            target_id: layout_result.target_id.clone(),
            target_variant_id: None,
            target_revision: Some(1),
            abandon_unsaved: false,
        })
        .unwrap_err();
    assert_eq!(
        blocked.stable_code(),
        "service.stale.selective.unsaved_edits"
    );
    gate.release(1);
    let saved = fx.target.flush_saves(Duration::from_secs(10));
    assert!(matches!(saved, SaveState::Saved { .. }));
    let reopened = fx
        .target
        .selective_restore_open_result(&SelectiveOpenResultReq {
            target_kind: "layout".to_string(),
            target_id: layout_result.target_id.clone(),
            target_variant_id: None,
            target_revision: Some(1),
            abandon_unsaved: false,
        })
        .unwrap();
    assert!(reopened.opened);

    // 恢复后新建完整包：档库含新结构（含实例与回执表），仍可被整库预检回读。
    let after_bundle = fx.dir.join("exports/after-selective");
    fs::create_dir_all(after_bundle.parent().unwrap()).unwrap();
    fx.target
        .bundle_publish(&after_bundle, false, &BTreeMap::new())
        .unwrap();
    let readback = fx.target.bundle_precheck(&after_bundle).unwrap();
    assert_eq!(
        readback.db_version,
        u32::try_from(lumicraft_service::archive::ARCHIVE_USER_VERSION).unwrap()
    );

    // 计划后目标库出现会改变冲突结果的新作品：旧计划失效并要求重看。
    let stale_plan = fx
        .target
        .selective_restore_plan(&req(&candidate_id, &[&photo_item, &layout_item]))
        .unwrap();
    fx.target.layout_create_blank(60, 40, "恢复作品 2").unwrap();
    let err = fx
        .target
        .selective_restore_confirm(&SelectiveConfirmReq {
            plan_id: stale_plan.plan_id.clone(),
        })
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.selective.plan_stale");

    fx.target.selective_restore_close(Some(&candidate_id));
    fx.target.close_archive().unwrap();
    let _ = fs::remove_dir_all(&fx.dir);
}

#[test]
fn publish_environment_rejects_space_unwritable_offline_and_unsupported_and_occupied_target() {
    use lumicraft_service::backup::selective::{PublishEnvironment, publish_file_no_overwrite};
    let dir = workdir("publish");
    let source = dir.join("source.bin");
    fs::write(&source, b"payload-bytes").unwrap();
    let sha = lumicraft_service::backup::selective::file_sha256(&source).unwrap();

    let base = PublishEnvironment {
        available_bytes: Some(1024),
        writable: true,
        supports_no_overwrite: true,
        online: true,
    };
    assert!(base.check(1024).is_ok());
    assert_eq!(
        base.check(2048).unwrap_err(),
        "selective.space_insufficient"
    );
    let read_only = PublishEnvironment {
        writable: false,
        ..base
    };
    assert_eq!(
        read_only.check(1).unwrap_err(),
        "selective.target_not_writable"
    );
    let offline = PublishEnvironment {
        online: false,
        ..base
    };
    assert_eq!(offline.check(1).unwrap_err(), "selective.volume_offline");
    let unsupported = PublishEnvironment {
        supports_no_overwrite: false,
        ..base
    };
    assert_eq!(
        unsupported.check(1).unwrap_err(),
        "selective.volume_unsupported"
    );

    let target = dir.join("out/file.bin");
    assert!(publish_file_no_overwrite(&source, &target, &sha).unwrap());
    // 同字节复用而非重复发布。
    assert!(!publish_file_no_overwrite(&source, &target, &sha).unwrap());
    // 目标被不同内容占用：拒绝覆盖，原内容保留。
    fs::write(&target, b"different-bytes").unwrap();
    assert_eq!(
        publish_file_no_overwrite(&source, &target, &sha).unwrap_err(),
        "selective.target_occupied"
    );
    assert_eq!(fs::read(&target).unwrap(), b"different-bytes");
    // 源内容变化：摘要不符拒绝发布，不留下目标文件。
    let other_target = dir.join("out/other.bin");
    let wrong_sha = "0".repeat(64);
    assert_eq!(
        publish_file_no_overwrite(&source, &other_target, &wrong_sha).unwrap_err(),
        "selective.payload_changed"
    );
    assert!(!other_target.exists());
    let _ = fs::remove_dir_all(&dir);
}
