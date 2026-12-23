//! V3-02/R3 · 升级前保护与副本迁移的定向验证。
//! 造一个带编辑的 v10 库，保留升级前整库包、在私有副本上迁移、校验候选，
//! 确认原库未被改写、升级前副本按原版本封装、候选摘要绑定迁移后的工作副本。

#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{EditDocument, ImageVersions};
use lumicraft_service::backup;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let d = std::env::temp_dir().join(format!(
        "lc-v302-upgrade-it-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn versions() -> ImageVersions {
    ImageVersions {
        engine: lumicraft_core::ENGINE_VERSION.into(),
        source_interpretation: "1".into(),
        raw_mapping: None,
        codec_policy: "2".into(),
    }
}

/// 造一个最小但可迁移的 v10 库：所有迁移链里被 ALTER/CREATE 的表都要在。
fn make_v10(db: &Path) {
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.execute_batch(
        "CREATE TABLE photo_source (source_id INTEGER PRIMARY KEY AUTOINCREMENT, source_path BLOB NOT NULL, source_sha256 TEXT NOT NULL COLLATE NOCASE, current_variant_id TEXT NOT NULL, UNIQUE (source_path, source_sha256));
                 CREATE TABLE photo_edit (photo_id INTEGER PRIMARY KEY AUTOINCREMENT, source_id INTEGER NOT NULL DEFAULT 0, source_path BLOB NOT NULL, source_sha256 TEXT NOT NULL COLLATE NOCASE, variant_id TEXT NOT NULL DEFAULT '', variant_name TEXT NOT NULL DEFAULT '', revision INTEGER NOT NULL CHECK (revision > 0), revision_token TEXT NOT NULL DEFAULT '', document_schema INTEGER NOT NULL, image_versions TEXT NOT NULL, document TEXT NOT NULL, updated_at INTEGER NOT NULL);
                 CREATE INDEX photo_edit_variant ON photo_edit (variant_id);
                 CREATE UNIQUE INDEX photo_edit_source_variant ON photo_edit (source_path, source_sha256, variant_name);
                 CREATE INDEX photo_edit_source ON photo_edit (source_path, source_sha256);
                 CREATE TABLE preset (preset_id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE, patch_format INTEGER NOT NULL, patch TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE TABLE local_lut (asset_id TEXT PRIMARY KEY, name TEXT NOT NULL, content_sha256 TEXT NOT NULL COLLATE NOCASE, interpretation TEXT NOT NULL, size_bytes INTEGER NOT NULL CHECK (size_bytes > 0), location TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX local_lut_name ON local_lut (name, asset_id);
                 CREATE UNIQUE INDEX local_lut_content ON local_lut (content_sha256, interpretation);
                 CREATE TABLE person_mask (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, content_id TEXT NOT NULL, mapping_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, samples BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX person_mask_source ON person_mask (source_hex, develop_key);
                 CREATE TABLE skin_mask (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, content_id TEXT NOT NULL, mapping_version INTEGER NOT NULL, result_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, person_object_id TEXT NOT NULL, person_content_id TEXT NOT NULL, samples BLOB NOT NULL, exclusion BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX skin_mask_source ON skin_mask (source_hex, develop_key);
                 CREATE TABLE warp_object (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, interpretation INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, person_object_id TEXT NOT NULL, person_content_id TEXT NOT NULL, content_id TEXT NOT NULL, object_json TEXT NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX warp_object_source ON warp_object (source_hex, develop_key);
                 CREATE TABLE makeup_mask (object_id TEXT PRIMARY KEY, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, lip_content_id TEXT, blush_content_id TEXT, mapping_version INTEGER NOT NULL, result_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, person_object_id TEXT NOT NULL, person_content_id TEXT NOT NULL, person_range_id TEXT NOT NULL, interpretation INTEGER NOT NULL, lip_samples BLOB, blush_samples BLOB, lip_exclusion BLOB, blush_exclusion BLOB, created_at INTEGER NOT NULL);
                 CREATE INDEX makeup_mask_source ON makeup_mask (source_hex, develop_key);
                 CREATE TABLE auto_mask (object_id TEXT PRIMARY KEY, kind TEXT NOT NULL, schema INTEGER NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, width INTEGER NOT NULL, height INTEGER NOT NULL, content_id TEXT NOT NULL, mapping_version INTEGER NOT NULL, result_version INTEGER NOT NULL, provider_version TEXT NOT NULL, os_version TEXT NOT NULL, samples BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX auto_mask_source ON auto_mask (source_hex, develop_key, kind);
                 CREATE TABLE depth_object (object_id TEXT PRIMARY KEY, version INTEGER NOT NULL, interpretation INTEGER NOT NULL, model_signature TEXT NOT NULL, source_hex TEXT NOT NULL, develop_key TEXT NOT NULL, source_w INTEGER NOT NULL, source_h INTEGER NOT NULL, rect TEXT NOT NULL, content_hex TEXT NOT NULL, cells INTEGER NOT NULL, raster BLOB NOT NULL, created_at INTEGER NOT NULL);
                 CREATE INDEX depth_object_source ON depth_object (source_hex, develop_key);
                 CREATE TABLE project (project_id TEXT PRIMARY KEY, display_name TEXT NOT NULL, root_path BLOB, last_member_id TEXT, binding_generation INTEGER NOT NULL DEFAULT 1, state_generation INTEGER NOT NULL DEFAULT 1, opened_at INTEGER NOT NULL);
                 CREATE TABLE project_member (project_id TEXT NOT NULL, member_id TEXT NOT NULL, ordinal INTEGER NOT NULL, path_bytes BLOB NOT NULL, expected_sha256 TEXT, display_name TEXT NOT NULL, rel_path BLOB, starred INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (project_id, member_id));
                 CREATE INDEX project_member_order ON project_member (project_id, ordinal);
                 CREATE INDEX project_member_path ON project_member (path_bytes);
         PRAGMA user_version = 10;",
    )
    .unwrap();
    let path = db
        .parent()
        .unwrap()
        .join("photo.jpg")
        .to_string_lossy()
        .as_bytes()
        .to_vec();
    let sha = "ab".repeat(32);
    conn.execute(
        "INSERT INTO photo_source (source_path, source_sha256, current_variant_id)
         VALUES (?1, ?2, 'v-old')",
        rusqlite::params![path, sha],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO photo_edit (source_id, source_path, source_sha256, variant_id,
             variant_name, revision, revision_token, document_schema, image_versions,
             document, updated_at)
         VALUES (1, ?1, ?2, 'v-old', '默认方案', 2, 'tok', 4, ?3, ?4, 0)",
        rusqlite::params![
            path,
            sha,
            serde_json::to_string(&versions()).unwrap(),
            EditDocument::baseline().to_json().unwrap(),
        ],
    )
    .unwrap();
    drop(conn);
}

#[test]
fn r3_preserve_copy_migrate_and_validate_candidate() {
    let root = temp("flow");
    let ws = root.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    let db = ws.join("lumicraft.edits.sqlite3");
    make_v10(&db);
    let original_sha = backup::file_sha256(&db).unwrap();

    // 检测：确认为可升级旧库。
    assert_eq!(backup::upgrade::needs_upgrade(&db).unwrap(), Some(10));

    // 保留升级前副本，原库不被改写。
    let pre = backup::upgrade::preserve_pre_upgrade(&db, &root, 10).unwrap();
    assert!(pre.exists());
    assert_eq!(
        backup::file_sha256(&db).unwrap(),
        original_sha,
        "升级前原库不得改写"
    );
    // 回读封装头带原库版本 10。
    let opened = backup::format::open_into_staging(&pre, &root, "verify.sqlite3").unwrap();
    assert_eq!(opened.header.db_version, 10);
    let _ = std::fs::remove_file(opened.staged_snapshot);

    // 在私有副本上迁移并校验候选。
    let work = root.join("upgrade-work");
    let cand = backup::upgrade::prepare_candidate(&pre, &work, 10).unwrap();
    assert_eq!(cand.from_version, 10);
    assert_eq!(
        cand.to_version,
        lumicraft_service::archive::ARCHIVE_USER_VERSION
    );
    assert!(
        cand.staged_snapshot.starts_with(&work),
        "候选工作副本位于私有目录"
    );
    // 候选已是 v11 且含历史表；摘要对应迁移后文件，不等于升级前副本。
    let conn = rusqlite::Connection::open(&cand.staged_snapshot).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lumicraft_service::archive::ARCHIVE_USER_VERSION);
    let steps: i64 = conn
        .query_row("SELECT COUNT(*) FROM edit_step", [], |r| r.get(0))
        .unwrap();
    assert_eq!(steps, 1, "旧方案只建一个起始步");
    drop(conn);
    assert_eq!(
        cand.final_sha,
        backup::file_sha256(&cand.staged_snapshot).unwrap()
    );
    assert_ne!(cand.final_sha, opened.digest);

    std::fs::remove_dir_all(root).unwrap();
}

/// 服务级 boot 升级：旧库经保留副本+副本迁移+切库安装后变为当前结构，
/// 升级前副本独立保留且不被自动轮换；再次 boot 不再升级。
#[test]
fn r3_upgrade_on_boot_installs_and_keeps_pre_upgrade_copy() {
    use lumicraft_service::EditorService;

    let root = temp("boot");
    let ws = root.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    let db = ws.join("lumicraft.edits.sqlite3");
    make_v10(&db);

    let service = EditorService::new();
    assert!(
        service.upgrade_on_boot(&root, &ws).unwrap(),
        "旧库应触发升级"
    );

    // 现库已是目标结构且含历史表；起始步已建、两栈为空。
    let conn = rusqlite::Connection::open(&db).unwrap();
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lumicraft_service::archive::ARCHIVE_USER_VERSION);
    let steps: i64 = conn
        .query_row("SELECT COUNT(*) FROM edit_step", [], |r| r.get(0))
        .unwrap();
    assert_eq!(steps, 1);
    let undo: String = conn
        .query_row("SELECT undo_stack FROM history_position", [], |r| r.get(0))
        .unwrap();
    assert_eq!(undo, "[]");
    drop(conn);

    // 升级前副本独立保留在 pre-upgrade/ 下。
    let pre_dir = root.join("pre-upgrade");
    let backups: Vec<_> = std::fs::read_dir(&pre_dir)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "lcbackup"))
        .collect();
    assert_eq!(backups.len(), 1, "升级前副本应独立保留一份");

    // 再次 boot 不再升级（已是目标版本）。
    assert!(!service.upgrade_on_boot(&root, &ws).unwrap());
    // 切库活动目录已归档，不挡后续操作。
    assert!(!ws.join(".c29-restore").exists());
    std::fs::remove_dir_all(root).unwrap();
}
