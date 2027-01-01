//! V4-02/2.1 · 档库 v16 迁移状态与 V3-27 旁文件导入的定向验证。
#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_service::archive::{ARCHIVE_USER_VERSION, Archive, ArchiveError};

static SEQ: AtomicU64 = AtomicU64::new(0);

const SIDECAR: &str = ".v327-queue-migration.json";

fn temp(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v402-store-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn workspace(tag: &str) -> (PathBuf, PathBuf) {
    let root = temp(tag);
    let ws = root.join("workspace");
    std::fs::create_dir_all(&ws).unwrap();
    {
        let archive = Archive::open(&ws).unwrap();
        assert_eq!(
            archive.migration_state().unwrap().restore_op_id,
            None,
            "全新普通库不记录恢复身份"
        );
    }
    (root, ws)
}

fn db_of(ws: &Path) -> PathBuf {
    ws.join("lumicraft.edits.sqlite3")
}

fn layout_payload() -> String {
    serde_json::json!({
        "batchId": "mix-batch",
        "targetDir": "/old/layout",
        "scene": {
            "documentKey": "doc",
            "engine": "0.30.0",
            "sourceRefs": [],
            "objectRefs": [],
            "documentJson": "{}"
        },
        "rows": [
            {"rowId": "mix:r1", "index": 0, "ordinal": 1, "x": 0, "y": 0, "width": 10, "height": 10,
             "fileName": "done.png", "format": "png", "state": "published", "bytes": 10, "reason": null,
             "attempt": 1, "sha256": null},
            {"rowId": "mix:r2", "index": 1, "ordinal": 2, "x": 0, "y": 0, "width": 10, "height": 10,
             "fileName": "resume.png", "format": "png", "state": "pending", "bytes": null, "reason": null,
             "attempt": 0, "sha256": null}
        ],
        "stopped": false,
        "frozenRevision": 1
    })
    .to_string()
}

fn photo_item(
    photo_id: &str,
    row_id: Option<&str>,
    file_name: &str,
    ordinal: u32,
    state: &str,
    journal: Option<&str>,
) -> serde_json::Value {
    serde_json::json!({
        "photoId": photo_id,
        "rowId": row_id,
        "bindingSha256": "a".repeat(64),
        "variantId": null,
        "revisionToken": null,
        "fileName": file_name,
        "format": "png",
        "size": "original",
        "imagingEngine": "0.30.0",
        "dependencyDigest": "d",
        "frozenDocument": null,
        "frozenPrivacy": null,
        "output": null,
        "configuredOutput": false,
        "dimensions": null,
        "journalKey": journal,
        "destination": null,
        "sourcePath": null,
        "reason": null,
        "ordinal": ordinal,
        "state": state,
        "bytes": null
    })
}

fn photo_payload() -> String {
    serde_json::json!({
        "batchId": "photo-batch",
        "targetDir": "/old/photo",
        "format": "png",
        "size": "original",
        "items": [
            photo_item("photo-old", None, "old.png", 1, "pending", None),
            photo_item("photo-new", Some("p-new"), "new.png", 2, "needsReconcile", Some("pub-old"))
        ],
        "stopped": false
    })
    .to_string()
}

fn insert_queues_and_downgrade(ws: &Path) {
    let conn = rusqlite::Connection::open(db_of(ws)).unwrap();
    conn.execute(
        "INSERT INTO layout_ticket (batch_id, payload, state, created_at, updated_at) VALUES ('mix-batch', ?1, 'running', 0, 0)",
        [layout_payload()],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO export_queue (batch_id, payload, state, created_at, updated_at) VALUES ('photo-batch', ?1, 'stopped', 0, 0)",
        [photo_payload()],
    )
    .unwrap();
    // 降回 v15：去掉 v16 迁移表，模拟 V3-27 已恢复库。
    conn.execute_batch(
        "DROP TABLE queue_migration_row;
         DROP TABLE queue_migration_batch;
         DROP TABLE queue_migration_import;
         DROP TABLE restore_identity;
         PRAGMA user_version = 15;",
    )
    .unwrap();
}

fn sidecar_value(op_id: &str, layout_batch: &str, photo_batch: &str) -> serde_json::Value {
    serde_json::json!({
        "schema": 1,
        "opId": op_id,
        "batches": [
            {
                "queueKind": "layout",
                "batchId": layout_batch,
                "oldTarget": "/old/layout",
                "paused": true,
                "targetDir": null,
                "rows": [
                    {"rowId": "mix:r1", "ordinal": 1, "class": "sourceCompleted", "newAttempt": false,
                     "attemptId": "", "reason": "migration.source_completed", "fileName": "done.png",
                     "sha256": null, "oldAttemptKey": null},
                    {"rowId": "mix:r2", "ordinal": 2, "class": "resumable", "newAttempt": true,
                     "attemptId": "pub-mig-layout-mix-batch-1", "reason": "migration.resumable",
                     "fileName": "resume.png", "sha256": null, "oldAttemptKey": null}
                ]
            },
            {
                "queueKind": "photo",
                "batchId": photo_batch,
                "oldTarget": "/old/photo",
                "paused": true,
                "targetDir": null,
                "rows": [
                    {"rowId": "photo-old", "ordinal": 1, "class": "resumable", "newAttempt": true,
                     "attemptId": "pub-mig-photo-photo-batch-2", "reason": "migration.resumable",
                     "fileName": "old.png", "sha256": null, "oldAttemptKey": null},
                    {"rowId": "p-new", "ordinal": 2, "class": "needsReconcile", "newAttempt": false,
                     "attemptId": "", "reason": "migration.needs_reconcile", "fileName": "new.png",
                     "sha256": null, "oldAttemptKey": "pub-old"}
                ]
            }
        ]
    })
}

#[test]
fn v15_upgrade_imports_sidecar_and_keeps_completed_facts() {
    let (root, ws) = workspace("upgrade");
    insert_queues_and_downgrade(&ws);
    std::fs::write(
        ws.join(SIDECAR),
        sidecar_value("op-v327", "mix-batch", "photo-batch").to_string(),
    )
    .unwrap();

    let archive = Archive::open(&ws).unwrap();
    assert_eq!(ARCHIVE_USER_VERSION, 18);
    let state = archive.migration_state().unwrap();
    assert_eq!(state.restore_op_id.as_deref(), Some("op-v327"));
    assert_eq!(state.import_state.as_deref(), Some("imported"));
    assert!(!state.import_pause_all);
    let layout = state.batch("layout", "mix-batch").expect("排版批次导入");
    assert!(layout.paused, "未完成行要求重新确认");
    assert_eq!(layout.target_dir, None);
    assert_eq!(layout.old_target, "/old/layout");
    assert_eq!(
        layout
            .rows
            .iter()
            .find(|row| row.row_id == "mix:r1")
            .unwrap()
            .class,
        "sourceCompleted"
    );
    let resumable = layout
        .rows
        .iter()
        .find(|row| row.row_id == "mix:r2")
        .unwrap();
    assert_eq!(resumable.class, "resumable");
    assert!(resumable.new_attempt);
    assert_eq!(resumable.attempt_id, "pub-mig-layout-mix-batch-1");
    let photo = state.batch("photo", "photo-batch").expect("照片批次导入");
    assert!(photo.paused);
    assert_eq!(photo.old_target, "/old/photo");
    let old = photo
        .rows
        .iter()
        .find(|row| row.row_id == "photo-old")
        .expect("旧照片行回退到 photo_id");
    assert_eq!(old.class, "resumable");
    assert!(old.new_attempt);
    assert_eq!(
        photo
            .rows
            .iter()
            .find(|row| row.row_id == "p-new")
            .unwrap()
            .old_attempt_key
            .as_deref(),
        Some("pub-old")
    );
    // 已完成事实保留：队列记录载荷未被改写。
    {
        let conn = rusqlite::Connection::open(db_of(&ws)).unwrap();
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, ARCHIVE_USER_VERSION);
        let payload: String = conn
            .query_row(
                "SELECT payload FROM layout_ticket WHERE batch_id = 'mix-batch'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(payload.contains("\"state\":\"published\""));
        let queue_payload: String = conn
            .query_row(
                "SELECT payload FROM export_queue WHERE batch_id = 'photo-batch'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(queue_payload.contains("\"journalKey\":\"pub-old\""));
    }
    // 升级前副本独立保留，可回退到 v15。
    let backups: Vec<PathBuf> = std::fs::read_dir(ws.join("archive-backups"))
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .collect();
    assert_eq!(backups.len(), 1, "v15 升级前应有一致备份：{backups:?}");
    {
        let conn = rusqlite::Connection::open(&backups[0]).unwrap();
        let version: i32 = conn
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, 15, "升级前备份保持原版本");
    }
    // 成功导入后停用旧旁文件；即使残留，再次打开也不重复导入。
    assert!(!ws.join(SIDECAR).exists(), "旧旁文件应已停用");
    let batch_count = state.batches.len();
    drop(archive);
    std::fs::write(
        ws.join(SIDECAR),
        sidecar_value("op-other", "mix-batch", "photo-batch").to_string(),
    )
    .unwrap();
    let reopened = Archive::open(&ws).unwrap();
    assert!(!ws.join(SIDECAR).exists(), "已导入结果会停用残留旁文件");
    let after = reopened.migration_state().unwrap();
    assert_eq!(after.restore_op_id.as_deref(), Some("op-v327"));
    assert_eq!(after.batches.len(), batch_count);

    // 旧程序拒写：高于当前常量的档库被拒绝打开与升级（旧二进制对 v16 走同一检查）。
    drop(reopened);
    let newer_root = temp("newer");
    let newer_ws = newer_root.join("workspace");
    std::fs::create_dir_all(&newer_ws).unwrap();
    let newer_db = db_of(&newer_ws);
    {
        let conn = rusqlite::Connection::open(&newer_db).unwrap();
        conn.execute_batch("CREATE TABLE photo_edit (photo_id INTEGER);")
            .unwrap();
        conn.pragma_update(None, "user_version", ARCHIVE_USER_VERSION + 1)
            .unwrap();
    }
    assert_eq!(
        Archive::open(&newer_ws).unwrap_err(),
        ArchiveError::UnknownSchemaVersion(ARCHIVE_USER_VERSION + 1)
    );
    assert!(lumicraft_service::backup::upgrade::needs_upgrade(&newer_db).is_err());
    std::fs::remove_dir_all(&root).ok();
    std::fs::remove_dir_all(&newer_root).ok();
}

#[test]
fn corrupt_and_unmatched_sidecar_pause_queues_and_retry_imports() {
    // 损坏旁文件：打开成功但标记暂停，保留旁文件；修复后重试导入。
    let (root, ws) = workspace("corrupt");
    insert_queues_and_downgrade(&ws);
    std::fs::write(ws.join(SIDECAR), b"{not-json").unwrap();
    let archive = Archive::open(&ws).unwrap();
    let state = archive.migration_state().unwrap();
    assert_eq!(state.import_state.as_deref(), Some("corrupt"));
    assert!(state.import_pause_all, "旁文件损坏时暂停两类持久队列续跑");
    assert_eq!(state.batches.len(), 0);
    assert!(ws.join(SIDECAR).exists(), "损坏旁文件保留供重试或换包恢复");
    std::fs::write(
        ws.join(SIDECAR),
        sidecar_value("op-fixed", "mix-batch", "photo-batch").to_string(),
    )
    .unwrap();
    archive.retry_sidecar_import().unwrap();
    let state = archive.migration_state().unwrap();
    assert_eq!(state.import_state.as_deref(), Some("imported"));
    assert!(!state.import_pause_all);
    assert_eq!(state.restore_op_id.as_deref(), Some("op-fixed"));
    assert_eq!(state.batches.len(), 2);
    assert!(!ws.join(SIDECAR).exists());
    drop(archive);
    std::fs::remove_dir_all(&root).ok();

    // 无法对应：旁文件批次与本库队列不匹配 → 同样暂停并要求重试。
    let (root2, ws2) = workspace("unmatched");
    insert_queues_and_downgrade(&ws2);
    std::fs::write(
        ws2.join(SIDECAR),
        sidecar_value("op-x", "other-layout", "other-photo").to_string(),
    )
    .unwrap();
    let archive2 = Archive::open(&ws2).unwrap();
    let state2 = archive2.migration_state().unwrap();
    assert_eq!(state2.import_state.as_deref(), Some("unmatched"));
    assert!(state2.import_pause_all);
    assert!(ws2.join(SIDECAR).exists());
    std::fs::write(
        ws2.join(SIDECAR),
        sidecar_value("op-y", "mix-batch", "photo-batch").to_string(),
    )
    .unwrap();
    archive2.retry_sidecar_import().unwrap();
    let state2 = archive2.migration_state().unwrap();
    assert_eq!(state2.import_state.as_deref(), Some("imported"));
    assert!(!state2.import_pause_all);
    assert_eq!(state2.batches.len(), 2);
    drop(archive2);
    std::fs::remove_dir_all(&root2).ok();
}

#[test]
fn ordinary_v16_queue_without_sidecar_has_no_migration_state() {
    let (root, ws) = workspace("ordinary");
    {
        let conn = rusqlite::Connection::open(db_of(&ws)).unwrap();
        conn.execute(
            "INSERT INTO export_queue (batch_id, payload, state, created_at, updated_at) VALUES ('local-batch', ?1, 'stopped', 0, 0)",
            [photo_payload()],
        )
        .unwrap();
    }
    let archive = Archive::open(&ws).unwrap();
    let state = archive.migration_state().unwrap();
    assert!(state.is_empty(), "普通本机队列沿用原行为，不产生迁移记录");
    assert_eq!(state.import_state, None);
    assert!(!state.import_pause_all);
    // 本机队列记录保持原样可读。
    {
        let conn = rusqlite::Connection::open(db_of(&ws)).unwrap();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM export_queue WHERE batch_id = 'local-batch'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }
    drop(archive);
    std::fs::remove_dir_all(&root).ok();
}
