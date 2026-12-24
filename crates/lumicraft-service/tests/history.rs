//! V3-02 定向：版本内历史持久化。用合成小图走正式服务入口，覆盖
//! 「连续两步一次落盘、重开后能逐步撤销、撤销后重做分叉、保存点长期保留」。
//!
//! 不碰真实样片、不依赖外部资源；存档层与会话层的往返由本文件独立钉住。

#![allow(
    clippy::unwrap_used,
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    reason = "合成小图的坐标乘算结果已落在 u8 范围内"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{EditDocument, ParamValue};
use lumicraft_service::{ArchiveNote, EditorService, ParamKey, SaveState};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v302-{tag}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &Path) {
    let raw = RgbaImage::from_fn(48, 32, |x, y| {
        image::Rgba([(x * 5) as u8, (y * 8) as u8, 120, 255])
    });
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(raw)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    std::fs::write(path, out.into_inner()).unwrap();
}

fn apply(service: &EditorService, key: &str, value: f32) {
    service.set_param(key, ParamValue::F32(value)).unwrap();
    service.commit().unwrap();
}

fn ev(service: &EditorService) -> f32 {
    let doc = service.document().unwrap();
    doc.global
        .f32(&ParamKey::new(lumicraft_core::Domain::Exposure, "ev"))
}

/// 两步合并进一次落盘；重开后撤销一次退回色温前，再撤销退回曝光前。
#[test]
fn two_steps_coalesced_then_reopen_undo_twice() {
    let dir = temp_dir("undo");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        apply(&service, "exposure.ev", 0.4);
        apply(&service, "color.temperature", 0.25);
        // 两步一起落盘（合并为最后一次）。
        let saved = service.flush_saves(Duration::from_secs(30));
        assert!(
            matches!(saved, SaveState::Saved { .. }),
            "两步必须落盘: {saved:?}"
        );
        assert_eq!(ev(&service), 0.4);
        service.close_archive().unwrap();
    }

    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    assert!(
        matches!(service.archive_note(), Some(ArchiveNote::Restored { .. })),
        "应按存档恢复: {:?}",
        service.archive_note()
    );
    assert_eq!(service.undo_depth(), 2, "重开后保留两步撤销");
    assert_eq!(service.redo_depth(), 0);
    assert_eq!(ev(&service), 0.4);

    // 撤销一次：退掉色温，曝光仍在。
    service.undo().unwrap();
    assert_eq!(ev(&service), 0.4, "退色温后曝光不变");
    assert_eq!(
        service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
        0.0,
        "色温被撤销"
    );
    service.undo().unwrap();
    assert_eq!(ev(&service), 0.0, "再撤销退曝光");
    assert_eq!(service.undo_depth(), 0);
    assert_eq!(service.redo_depth(), 2);

    // 撤销后重做，结果与撤销前一致。
    service.redo().unwrap();
    assert_eq!(ev(&service), 0.4);
    service.redo().unwrap();
    assert_eq!(
        service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
        0.25
    );
}

/// 撤销后落盘再重开：能重做；在撤销后另做新调整会清掉重做分支。
#[test]
fn undo_survives_reopen_and_branch_clears_redo() {
    let dir = temp_dir("branch");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        apply(&service, "exposure.ev", 0.6);
        apply(&service, "color.temperature", 0.3);
        let _ = service.flush_saves(Duration::from_secs(30));
        service.undo().unwrap(); // 退到曝光后
        let _ = service.flush_saves(Duration::from_secs(30));
        service.close_archive().unwrap();
    }

    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    assert_eq!(service.redo_depth(), 1, "重开后可重做色温");
    assert_eq!(ev(&service), 0.6);
    service.redo().unwrap();
    assert_eq!(
        service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
        0.3
    );
}

/// 迁移：v10 旧库升级到 v11 只为现有方案建起始步，不伪造撤销历史。
#[test]
fn v10_upgrade_seeds_only_initial_step() {
    use rusqlite::params;
    let dir = temp_dir("migrate");
    let ws = dir.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    let db = ws.join("lumicraft.edits.sqlite3");
    {
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE photo_source (
                 source_id INTEGER PRIMARY KEY AUTOINCREMENT,
                 source_path BLOB NOT NULL, source_sha256 TEXT NOT NULL COLLATE NOCASE,
                 current_variant_id TEXT NOT NULL);
             CREATE TABLE photo_edit (
                 photo_id INTEGER PRIMARY KEY AUTOINCREMENT, source_id INTEGER NOT NULL DEFAULT 0,
                 source_path BLOB NOT NULL, source_sha256 TEXT NOT NULL COLLATE NOCASE,
                 variant_id TEXT NOT NULL DEFAULT '', variant_name TEXT NOT NULL DEFAULT '',
                 revision INTEGER NOT NULL CHECK (revision > 0),
                 revision_token TEXT NOT NULL DEFAULT '', document_schema INTEGER NOT NULL,
                 image_versions TEXT NOT NULL, document TEXT NOT NULL, updated_at INTEGER NOT NULL);
             CREATE TABLE preset (id TEXT PRIMARY KEY, name TEXT NOT NULL, patch TEXT NOT NULL);
             CREATE TABLE lut_index (id TEXT PRIMARY KEY);
             CREATE TABLE person_mask (id TEXT PRIMARY KEY);
             CREATE TABLE skin_mask (id TEXT PRIMARY KEY);
             CREATE TABLE warp_object (id TEXT PRIMARY KEY);
             CREATE TABLE makeup_mask (id TEXT PRIMARY KEY);
             CREATE TABLE auto_mask (id TEXT PRIMARY KEY);
             CREATE TABLE depth_object (id TEXT PRIMARY KEY);
             CREATE TABLE project (project_id TEXT PRIMARY KEY, display_name TEXT NOT NULL,
                 root_path BLOB, last_member_id TEXT, binding_generation INTEGER NOT NULL DEFAULT 1,
                 state_generation INTEGER NOT NULL DEFAULT 1, opened_at INTEGER NOT NULL);
             CREATE TABLE project_member (project_id TEXT NOT NULL, member_id TEXT NOT NULL,
                 display_name TEXT NOT NULL, source_path BLOB, source_sha256 TEXT, starred INTEGER NOT NULL DEFAULT 0,
                 ordinal INTEGER NOT NULL, PRIMARY KEY (project_id, member_id));
             PRAGMA user_version = 10;",
        )
        .unwrap();
        let path = dir.join("old.png");
        let src = path.to_string_lossy().as_bytes().to_vec();
        conn.execute(
            "INSERT INTO photo_source (source_path, source_sha256, current_variant_id)
             VALUES (?1, ?2, 'v-old')",
            params![src, "ab".repeat(32)],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO photo_edit (source_id, source_path, source_sha256, variant_id,
                 variant_name, revision, revision_token, document_schema, image_versions,
                 document, updated_at)
             VALUES (1, ?1, ?2, 'v-old', '默认方案', 2, 'tok', 4, ?3, ?4, 0)",
            params![
                src,
                "ab".repeat(32),
                serde_json::to_string(&lumicraft_core::ImageVersions {
                    engine: lumicraft_core::ENGINE_VERSION.into(),
                    source_interpretation: "1".into(),
                    raw_mapping: None,
                    codec_policy: "2".into(),
                })
                .unwrap(),
                EditDocument::baseline().to_json().unwrap(),
            ],
        )
        .unwrap();
    }
    let archive = lumicraft_service::archive::Archive::open(&ws).unwrap();
    assert!(archive.db_path().exists());
    let check = rusqlite::Connection::open(archive.db_path()).unwrap();
    let version: i32 = check
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lumicraft_service::archive::ARCHIVE_USER_VERSION);
    let steps: i64 = check
        .query_row("SELECT COUNT(*) FROM edit_step", [], |r| r.get(0))
        .unwrap();
    assert_eq!(steps, 1, "旧方案只建一个起始步");
    let undo: String = check
        .query_row(
            "SELECT undo_stack FROM history_position WHERE variant_id = 'v-old'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(undo, "[]", "旧库不伪造撤销历史");
}

/// 命名保存点建立、列出、并在重开后仍可定位；回到该步作为可撤销的新调整。
#[test]
fn save_point_survives_reopen_and_goto_is_undoable() {
    let dir = temp_dir("savepoint");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    let step_id = {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        apply(&service, "exposure.ev", 0.4);
        let _ = service.flush_saves(Duration::from_secs(30));
        // 当前步之后调色温，把「肤色完成」保存点标在曝光那一步。
        let view = service.history_view().unwrap();
        let step_id = view.current.unwrap().step_id;
        let point = service.save_point_create("肤色完成").unwrap();
        assert_eq!(point.step_id, step_id);
        apply(&service, "color.temperature", 0.3);
        let _ = service.flush_saves(Duration::from_secs(30));
        service.close_archive().unwrap();
        step_id
    };

    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    let view = service.history_view().unwrap();
    assert_eq!(view.save_points.len(), 1, "重开后保存点仍在");
    assert_eq!(view.save_points[0].name, "肤色完成");
    // 回到曝光那步：色温被清掉，且可作为一次撤销。
    service.history_goto_step(&step_id).unwrap();
    assert_eq!(ev(&service), 0.4);
    assert_eq!(
        service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
        0.0
    );
    assert!(service.undo_depth() >= 1, "回到保存点入撤销栈");
    let _ = service.flush_saves(Duration::from_secs(30));
    service.close_archive().unwrap();
}

/// 历史清理：孤立的重做分支被回收；命名保存点的目标即使在两栈外也保留，且仍可回到。
#[test]
fn gc_removes_orphans_but_keeps_save_point_target() {
    let dir = temp_dir("gc");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    // A(曝光) → B(色温) → C(对比度)，在 B 上建保存点，然后撤销到 A 再做新调整 D。
    // 此时 B、C 从两栈移出，但 B 被保存点引用，必须保留；C 变孤立应被回收。
    let (b_step, c_step) = {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        apply(&service, "exposure.ev", 0.4);
        apply(&service, "color.temperature", 0.25);
        let _ = service.flush_saves(Duration::from_secs(30));
        let b_step = service.history_view().unwrap().current.unwrap().step_id;
        let point = service.save_point_create("B点").unwrap();
        assert_eq!(point.step_id, b_step);
        apply(&service, "tone.contrast", 0.3);
        let _ = service.flush_saves(Duration::from_secs(30));
        let c_step = service.history_view().unwrap().current.unwrap().step_id;

        // 撤销两次回到曝光后，再做新调整 → redo 栈被清空，B、C 离开两栈。
        service.undo().unwrap();
        service.undo().unwrap();
        apply(&service, "tone.highlights", -0.2);
        let _ = service.flush_saves(Duration::from_secs(30));
        service.close_archive().unwrap();
        (b_step, c_step)
    };

    // 直接数清理前的行数（此刻 B、C 的行仍在库里，只是不再被引用）。
    let db = crate_db(&ws);
    let before: i64 = db
        .query_row("SELECT COUNT(*) FROM edit_step", [], |r| r.get(0))
        .unwrap();

    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    let removed = service.history_gc().unwrap();
    assert!(removed >= 1, "至少回收一个孤立步骤，实际 {removed}");

    let db = crate_db(&ws);
    let after: i64 = db
        .query_row("SELECT COUNT(*) FROM edit_step", [], |r| r.get(0))
        .unwrap();
    assert_eq!(after, before - i64::try_from(removed).unwrap());
    // C 是孤立步骤，必须不在；B 是保存点目标，必须仍在。
    let has_c: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM edit_step WHERE step_id = ?1",
            [&c_step],
            |r| r.get(0),
        )
        .unwrap();
    let has_b: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM edit_step WHERE step_id = ?1",
            [&b_step],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(has_c, 0, "孤立步骤 C 应被回收");
    assert_eq!(has_b, 1, "保存点目标 B 必须保留");
    drop(db);

    // 清理后仍能回到保存点 B（色温 0.25）。
    service.history_goto_step(&b_step).unwrap();
    assert_eq!(
        service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
        0.25
    );
    service.close_archive().unwrap();
}

fn crate_db(ws: &std::path::Path) -> rusqlite::Connection {
    use lumicraft_service::archive::DB_FILE_NAME;
    rusqlite::Connection::open(ws.join(DB_FILE_NAME)).unwrap()
}

/// 只读预览某步不改变历史位置与当前文档；从历史步骤另建版本以后，原版仍可回到最新编辑。
#[test]
fn preview_step_is_readonly_and_variant_from_step_is_independent() {
    use lumicraft_service::VariantRequest;

    fn variant_req(service: &EditorService, name: &str) -> VariantRequest {
        let group = service.workspace_snapshot().unwrap();
        VariantRequest {
            workspace_id: group.id,
            photo_id: group.current.unwrap(),
            activation_id: service.activation_id(),
            variant_id: None,
            name: Some(name.to_string()),
            abandon: false,
            target_variant_id: None,
        }
    }

    let dir = temp_dir("fromstep");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");
    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        apply(&service, "exposure.ev", 0.4); // 步骤 1：曝光
        let _ = service.flush_saves(Duration::from_secs(30));
        let first_step = service.history_view().unwrap().current.unwrap().step_id;
        apply(&service, "color.temperature", 0.3); // 步骤 2：色温
        let _ = service.flush_saves(Duration::from_secs(30));

        // 只读预览第一步：文档变为曝光后，但撤销栈深度与当前 revision 不变。
        let depth = service.undo_depth();
        let revision = service.revision();
        let preview = service.history_preview_step(&first_step).unwrap();
        assert!(
            preview.get("global").is_some(),
            "预览应返回完整文档: {preview}"
        );
        assert_eq!(service.undo_depth(), depth, "预览不改撤销栈");
        assert_eq!(service.revision(), revision, "预览不改修订");
        assert_eq!(ev(&service), 0.4, "预览不改当前画面");

        // 从第一步另建「暖色起点」：新版本以曝光为起点，无色温。
        let created = service
            .variant_from_step(variant_req(&service, "暖色起点"), &first_step)
            .unwrap();
        assert_eq!(created.variant.name, "暖色起点");
        assert_eq!(ev(&service), 0.4);
        assert_eq!(
            service
                .document()
                .unwrap()
                .global
                .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
            0.0,
            "新版本只带另建那一步的画面"
        );
        service.close_archive().unwrap();
    }

    // 重开：当前是「暖色起点」，原版本仍在且保留色温那步。
    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    assert_eq!(service.variant_info().unwrap().name, "暖色起点");
    // V3-04/2.6（R2）：另建时内存是 A（曝光、无色温），立即重开必须仍是 A，
    // 不能因为存档行复制了 B（含色温）而跳回 B。
    assert_eq!(ev(&service), 0.4, "重开后新版本仍是另建起点的曝光");
    assert_eq!(
        service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
        0.0,
        "重开后新版本不得带上另建之后留在 B 的色温"
    );
    let variants = service.variant_list().unwrap();
    assert_eq!(variants.len(), 2, "两版并存");
    // 切回原版（第一个非当前版本）。
    let original = variants.iter().find(|v| v.name != "暖色起点").unwrap();
    let mut switch_req = variant_req(&service, "");
    switch_req.target_variant_id = Some(original.variant_id.clone());
    service.variant_switch(switch_req).unwrap();
    assert_eq!(
        service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Color, "temperature")),
        0.3,
        "原版仍保留另建之后的最新编辑"
    );
    service.close_archive().unwrap();
}

/// 自动轮换：服务从一致快照生成当天副本并列出，重复调用同一天不重复生成。
#[test]
fn auto_backup_creates_and_lists_and_dedupes_per_day() {
    let dir = temp_dir("autobak");
    let src = dir.join("photo.png");
    png(&src);
    let data_root = dir.join("appdata");
    let ws = data_root.join("workspace");

    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    apply(&service, "exposure.ev", 0.5);
    let _ = service.flush_saves(Duration::from_secs(30));

    let first = service.auto_backup_maybe().unwrap();
    assert!(first.is_some(), "当天首次应生成自动副本");
    let list = service.auto_backup_list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(
        list[0].db_version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION as u32
    );
    // 同日再次调用不再生成。
    assert!(service.auto_backup_maybe().unwrap().is_none());
    assert_eq!(service.auto_backup_list().unwrap().len(), 1);
    service.close_archive().unwrap();
}

/// 最近完整保存列表：只列已写入的修订，按更新时间从新到旧。
#[test]
fn recent_saved_reports_committed_revisions_only() {
    let dir = temp_dir("recent");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");

    // 未建档之前列表为空。
    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        assert_eq!(service.recent_saved().unwrap().len(), 0);
        service.close_archive().unwrap();
    }
    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        apply(&service, "exposure.ev", 0.3);
        let _ = service.flush_saves(Duration::from_secs(30));
        let list = service.recent_saved().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].revision, 1);
        assert_eq!(list[0].file_name, "photo.png");
        service.close_archive().unwrap();
    }
}

/// 另存编辑副本：写到独立路径、不覆盖、作为新版本导入，原版本不受影响。
#[test]
fn edit_copy_saves_and_imports_as_new_variant() {
    use lumicraft_service::VariantRequest;

    let dir = temp_dir("editcopy");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");
    let copy_path = dir.join("carry.lcedit");

    {
        let service = EditorService::new();
        service.attach_archive(&ws).unwrap();
        service.open(&src).unwrap();
        apply(&service, "exposure.ev", 0.6);
        let _ = service.flush_saves(Duration::from_secs(30));
        let summary = service.edit_copy_save(&copy_path).unwrap();
        assert_eq!(summary.source_file_name, "photo.png");
        // 不能覆盖已存在的副本。
        assert!(service.edit_copy_save(&copy_path).is_err());
        // 预读摘要成功。
        let _ = service.edit_copy_inspect(&copy_path).unwrap();
        service.close_archive().unwrap();
    }

    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    let group = service.workspace_snapshot().unwrap();
    let req = VariantRequest {
        workspace_id: group.id,
        photo_id: group.current.unwrap(),
        activation_id: service.activation_id(),
        variant_id: None,
        name: Some("副本导入".into()),
        abandon: false,
        target_variant_id: None,
    };
    // 直接走变体导入（内部冻结副本文档）。
    let (_copy, document) = lumicraft_service::backup::edit_copy::read_copy(&copy_path).unwrap();
    service.variant_from_document(req, document).unwrap();
    assert_eq!(service.variant_info().unwrap().name, "副本导入");
    assert_eq!(ev(&service), 0.6, "导入版本沿用副本里的修法");
    let variants = service.variant_list().unwrap();
    assert!(variants.len() >= 2, "原版本保留，导入为新增");
    service.close_archive().unwrap();
}

/// 另存为新版本后，起始历史立即可用：无需先编辑即可建保存点并列出历史步。
#[test]
fn save_point_right_after_variant_save_as() {
    use lumicraft_service::VariantRequest;

    fn req(service: &EditorService, name: &str) -> VariantRequest {
        let group = service.workspace_snapshot().unwrap();
        VariantRequest {
            workspace_id: group.id,
            photo_id: group.current.unwrap(),
            activation_id: service.activation_id(),
            variant_id: None,
            name: Some(name.to_string()),
            abandon: false,
            target_variant_id: None,
        }
    }

    let dir = temp_dir("spafter");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");
    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    apply(&service, "exposure.ev", 0.5);
    let _ = service.flush_saves(Duration::from_secs(30));

    // 另存新版本，不产生任何新编辑。
    service.variant_save_as(req(&service, "新版本")).unwrap();
    // 立即建保存点：s0 必须已在档库里。
    let point = service.save_point_create("起点").unwrap();
    assert_eq!(point.name, "起点");
    let view = service.history_view().unwrap();
    assert_eq!(view.save_points.len(), 1);
    assert!(view.current.is_some(), "新版本应有当前历史步");
    service.close_archive().unwrap();
}

/// V4-06/2.1：指定版本续接走隔离查档，核对实际修订 token；失败不封档、原会话可继续保存。
#[test]
fn recent_variant_open_checks_revision_and_keeps_session_on_failure() {
    let dir = temp_dir("recent-variant");
    let src = dir.join("photo.png");
    png(&src);
    let ws = dir.join("workspace");
    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&src).unwrap();
    apply(&service, "exposure.ev", 0.3);
    let _ = service.flush_saves(Duration::from_secs(30));
    let first = service.recent_saved().unwrap().into_iter().next().unwrap();

    // 保存头推进：同一版本产生新修订。
    apply(&service, "exposure.ev", 0.5);
    let _ = service.flush_saves(Duration::from_secs(30));
    let current = service.recent_saved().unwrap().into_iter().next().unwrap();
    assert_ne!(first.revision_token, current.revision_token);

    let err = service
        .open_recent_variant(
            &src,
            &current.variant_id,
            Some(&first.revision_token),
            Some(&first.sha256),
        )
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.external.recent.variant_updated");
    assert!(service.document().is_some(), "失败后原会话必须保留");
    apply(&service, "exposure.ev", 0.6);
    let _ = service.flush_saves(Duration::from_secs(30));

    let err = service
        .open_recent_variant(&src, "missing-variant", None, Some(&current.sha256))
        .unwrap_err();
    assert_eq!(err.stable_code(), "service.external.recent.variant_missing");

    let latest = service.recent_saved().unwrap().into_iter().next().unwrap();
    service
        .open_recent_variant(
            &src,
            &latest.variant_id,
            Some(&latest.revision_token),
            Some(&latest.sha256),
        )
        .unwrap();
    assert_eq!(
        service.variant_info().unwrap().variant_id,
        latest.variant_id
    );
    service.close_archive().unwrap();
}

/// V4-06/2.4：重连按稳定 `source_id` 与已保存版本找回新路径；同内容独立副本不得误认。
#[test]
fn recent_photo_relocation_uses_stable_source_identity() {
    let dir = temp_dir("recent-reloc");
    let old = dir.join("old.png");
    let new = dir.join("new.png");
    png(&old);
    png(&new);
    let decoy_dir = dir.join("decoy");
    std::fs::create_dir_all(&decoy_dir).unwrap();
    let decoy = decoy_dir.join("old.png");
    png(&decoy);
    let ws = dir.join("workspace");

    let service = EditorService::new();
    service.attach_archive(&ws).unwrap();
    service.open(&old).unwrap();
    apply(&service, "exposure.ev", 0.3);
    let _ = service.flush_saves(Duration::from_secs(30));
    let saved = service.recent_saved().unwrap().into_iter().next().unwrap();
    let source_id = saved.source_id;
    assert!(source_id > 0);
    let old_sha = saved.sha256.clone();

    let plan = service
        .commit_recent_photo_relocation(&old, &old_sha, source_id, Some(&saved.variant_id), &new)
        .unwrap();
    assert_eq!(plan["kind"], "relink");

    // 即使本机路径写回中断，也能凭 source_id 与版本 ID 从档库取回新绑定。
    let binding = service
        .recent_source_binding(source_id, Some(&saved.variant_id))
        .unwrap()
        .unwrap();
    assert_eq!(binding.canonical_path, new.canonicalize().unwrap());
    assert_eq!(binding.sha256, old_sha);

    // 同内容的独立副本不得被误认成同一来源。
    let err = service
        .plan_recent_photo_relocation(&old, &old_sha, source_id, Some(&saved.variant_id), &decoy)
        .unwrap_err();
    assert!(err.stable_code().contains("relocate.stale_local"));

    let plan = service
        .plan_recent_photo_relocation(&old, &old_sha, source_id, Some(&saved.variant_id), &new)
        .unwrap();
    assert_eq!(plan["kind"], "sync_only");
    service.close_archive().unwrap();
}
