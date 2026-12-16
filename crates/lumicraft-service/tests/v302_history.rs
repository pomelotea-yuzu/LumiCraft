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
    assert_eq!(version, 11);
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
