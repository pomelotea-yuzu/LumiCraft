//! FIX10 · 任务 17：发布成功、日志待核对、终态持久化失败与迁移授权后的结算可见且不重复写入。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::assert_is_empty,
    reason = "端到端结算与迁移核对场景按顺序展开断言"
)]

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lumicraft_io::publish_journal::{DigestKind, PublishIntent};
use lumicraft_service::archive::QueueItemState;
use lumicraft_service::batch_export::{BatchStart, ExportScope};
use lumicraft_service::{EditorService, ParamValue, SaveState};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::Fix10Root;

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(bytes);
    let mut out = String::new();
    for byte in hash.finalize() {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn flush(service: &EditorService) {
    let state = service.flush_saves(Duration::from_secs(15));
    assert!(
        matches!(state, SaveState::Saved { .. }),
        "保存未落定: {state:?}"
    );
}

fn edit_queue_payload(db: &Path, queue_id: &str, edit: impl FnOnce(&mut serde_json::Value)) {
    let conn = rusqlite::Connection::open(db).unwrap();
    let payload: String = conn
        .query_row(
            "SELECT payload FROM export_queue WHERE batch_id = ?1",
            [queue_id],
            |row| row.get(0),
        )
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    edit(&mut value);
    conn.execute(
        "UPDATE export_queue SET payload = ?1 WHERE batch_id = ?2",
        rusqlite::params![value.to_string(), queue_id],
    )
    .unwrap();
}

fn queue_row<'a>(value: &'a mut serde_json::Value, file_name: &str) -> &'a mut serde_json::Value {
    value["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|item| item["fileName"] == file_name)
        .unwrap()
}

/// 写入一份已成片的目标文件并登记一条已发布尝试（真实发布日志格式）。
fn write_published_attempt(workspace: &Path, key: &str, target: &Path, bytes: &[u8]) {
    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(target, bytes).unwrap();
    let journal = lumicraft_io::PublishJournal::new(workspace);
    let intent = PublishIntent {
        key: key.to_string(),
        target: target.to_path_buf(),
        staging_name: format!(".lumicraft-{key}.stage"),
        digest_hex: sha256_hex(bytes),
        bytes: bytes.len() as u64,
        digest_kind: DigestKind::Full,
    };
    journal.begin(&intent).unwrap();
    journal
        .settle(key, &lumicraft_io::PublishSettlement::Published)
        .unwrap();
}

/// 普通队列：成片已发布但终态未写回，重开先显示待补回执；继续只补记不重写原文件。
#[test]
fn terminal_write_failure_after_publish_reconciles_without_rewrite() {
    let root = Fix10Root::new("settle-terminal");
    let service = root.service();
    let a = root.write_png("a.png", 3, 24, 16);
    let b = root.write_png("b.png", 5, 24, 16);
    root.open_group(&service, &[a, b]);
    let out = root.out().to_path_buf();
    let BatchStart::Accepted(batch) = service
        .export_begin(&fix10::batch_request(&service, &out, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let queues = service.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    let qid = queues[0].batch_id.clone();
    service.close_archive().unwrap();
    drop(service);

    // 模拟 a 行已发布且发布日志落盘，但队列终态未写回（行仍待续且带尝试键）。
    let key = "pub-aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let published_bytes = b"already-published-a".to_vec();
    let target_a = out.join("a.png");
    write_published_attempt(&root.workspace(), key, &target_a, &published_bytes);
    let db = root.workspace().join("lumicraft.edits.sqlite3");
    edit_queue_payload(&db, &qid, |value| {
        let row = queue_row(value, "a.png");
        row["state"] = serde_json::json!("pending");
        row["journalKey"] = serde_json::json!(key);
        row["destination"] = serde_json::json!(target_a.to_string_lossy());
    });
    let inode_before = std::fs::metadata(&target_a).unwrap().ino();

    // 重开：任务视图先按发布日志投影成待补回执，不显示为可再次派工。
    let reopened = root.service();
    let view = reopened.export_task_view(None, Some(&qid));
    let row_a = view
        .rows
        .iter()
        .find(|row| row.file_name.as_deref() == Some("a.png"))
        .unwrap();
    assert_eq!(row_a.status, "receiptPending", "{row_a:?}");
    assert_eq!(
        row_a.reason.as_deref(),
        Some("queue.publish_receipt_pending")
    );
    assert!(row_a.resumable, "可继续补记发布回执");
    assert!(row_a.location_confirmed);
    assert!(
        row_a
            .published_path
            .as_deref()
            .is_some_and(|path| path.ends_with("a.png"))
    );
    let row_b = view
        .rows
        .iter()
        .find(|row| row.file_name.as_deref() == Some("b.png"))
        .unwrap();
    assert_eq!(row_b.status, "notRun");

    // 继续：a 行只补记回执、已有成片原文件不重写；b 行照常派工出片。
    let continued = reopened.export_continue(&qid).unwrap();
    let done = reopened.export_drive(continued).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "{done:?}"
    );
    assert_eq!(
        std::fs::read(&target_a).unwrap(),
        published_bytes,
        "已发布原文件不得改写"
    );
    assert_eq!(
        std::fs::metadata(&target_a).unwrap().ino(),
        inode_before,
        "已发布原文件不得重复写入"
    );
    assert!(out.join("b.png").is_file(), "其余可派工行照常出片");
    assert!(reopened.export_unfinished().unwrap().is_empty());
    reopened.close_archive().unwrap();
}

/// 普通队列：带尝试键但结算记录缺失，无法证明是否已发布时保持待核对、不派工。
#[test]
fn missing_ledger_keeps_row_needs_check_without_dispatch() {
    let root = Fix10Root::new("settle-missing-ledger");
    let service = root.service();
    let a = root.write_png("a.png", 7, 24, 16);
    root.open_group(&service, std::slice::from_ref(&a));
    let out = root.out().to_path_buf();
    let BatchStart::Accepted(batch) = service
        .export_begin(&fix10::batch_request(&service, &out, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let qid = service.export_unfinished().unwrap()[0].batch_id.clone();
    service.close_archive().unwrap();
    drop(service);

    let key = "pub-bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let db = root.workspace().join("lumicraft.edits.sqlite3");
    edit_queue_payload(&db, &qid, |value| {
        let row = queue_row(value, "a.png");
        row["state"] = serde_json::json!("pending");
        row["journalKey"] = serde_json::json!(key);
        row["destination"] = serde_json::json!(out.join("a.png").to_string_lossy());
    });

    let reopened = root.service();
    let view = reopened.export_task_view(None, Some(&qid));
    let row = &view.rows[0];
    assert_eq!(row.status, "receiptPending", "{row:?}");
    assert_eq!(row.reason.as_deref(), Some("queue.publish_needs_check"));
    assert!(!row.resumable, "证据不足不得再次派工");
    let error = reopened.export_continue(&qid).unwrap_err();
    assert_eq!(error.stable_code(), "service.fault.queue.frozen_none");
    assert!(!out.join("a.png").exists(), "待核对行不得重新写出文件");
    let queues = reopened.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert_eq!(queues[0].items[0].state, QueueItemState::NeedsReconcile);
    assert_eq!(
        queues[0].items[0].reason.as_deref(),
        Some("queue.publish_needs_check")
    );
    reopened.close_archive().unwrap();
}

/// 恢复出待迁移照片队列并确认新目标，停住未执行后关闭服务，返回可离线布置现场的数据。
fn restored_migration_queue(tag: &str) -> (Fix10Root, PathBuf, PathBuf, String, PathBuf, String) {
    let root = Fix10Root::new(tag);
    let service = root.service();
    let photo = root.write_png("photo.png", 9, 24, 16);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ParamValue::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    flush(&service);
    let out_a = root.root().join("out-a");
    std::fs::create_dir_all(&out_a).unwrap();
    let BatchStart::Accepted(batch) = service
        .export_begin(&fix10::batch_request(&service, &out_a, ExportScope::All))
        .unwrap()
    else {
        panic!("批量导出槽不应忙");
    };
    service.export_stop(batch.id);
    let _ = service.export_drive(batch.id).unwrap();
    let queue_id = service.export_unfinished().unwrap()[0].batch_id.clone();
    let bundle_dir = root.root().join("backup.bundle");
    service
        .bundle_publish(&bundle_dir, true, &BTreeMap::new())
        .unwrap();
    service.close_archive().unwrap();
    drop(service);

    // 恢复到新数据根，旧原片目录与备份包离线。
    let data_b = root.root().join("data-b");
    let ws_b = data_b.join("workspace");
    std::fs::create_dir_all(&ws_b).unwrap();
    let restore = EditorService::new();
    restore.set_data_root(data_b.clone());
    let summary = restore.bundle_precheck(&bundle_dir).unwrap();
    std::fs::rename(root.photos(), root.root().join("photos-offline")).unwrap();
    std::fs::remove_dir_all(&bundle_dir).unwrap();
    let restored_dir = root.root().join("restored-originals");
    restore
        .bundle_confirm_at(
            &summary.ticket,
            &summary.snapshot_digest,
            Some(&restored_dir),
        )
        .unwrap();
    drop(restore);

    let reopened = EditorService::new();
    reopened.set_data_root(data_b.clone());
    reopened.attach_archive(&ws_b).unwrap();
    let target_dir = root.root().join("migrated-out");
    std::fs::create_dir_all(&target_dir).unwrap();
    let confirmed = reopened
        .bundle_migration_confirm("photo", &queue_id, &target_dir)
        .unwrap();
    assert!(confirmed.failed.is_empty(), "{:?}", confirmed.failed);
    let continued: u64 = confirmed
        .continued_batch
        .expect("确认目标应派工原票")
        .parse()
        .unwrap();
    let _ = reopened.export_stop(continued);
    let _ = reopened.export_drive(continued).unwrap();
    reopened.close_archive().unwrap();
    drop(reopened);
    let target_dir = std::fs::canonicalize(&target_dir).unwrap();
    let db_path = ws_b.join("lumicraft.edits.sqlite3");
    let conn = rusqlite::Connection::open(&db_path).unwrap();
    let payload: String = conn
        .query_row(
            "SELECT payload FROM export_queue WHERE batch_id = ?1",
            [&queue_id],
            |row| row.get(0),
        )
        .unwrap();
    let value: serde_json::Value = serde_json::from_str(&payload).unwrap();
    let file_name = value["items"][0]["fileName"].as_str().unwrap().to_string();
    (root, data_b, ws_b, queue_id, target_dir, file_name)
}

/// 授权迁移后新目标已发布但终态写失败：再次重启后只补记回执，不重复写入原文件。
#[test]
fn authorized_migration_reconciles_published_new_target_after_restart() {
    let (root, data_b, ws_b, queue_id, target_dir, file_name) =
        restored_migration_queue("settle-migrated");
    let target = target_dir.join(&file_name);
    let key = "pub-cccccccccccccccccccccccccccccccc";
    let published_bytes = b"migrated-published-bytes".to_vec();
    write_published_attempt(&ws_b, key, &target, &published_bytes);
    let db = ws_b.join("lumicraft.edits.sqlite3");
    edit_queue_payload(&db, &queue_id, |value| {
        let row = queue_row(value, &file_name);
        row["state"] = serde_json::json!("pending");
        row["journalKey"] = serde_json::json!(key);
        row["destination"] = serde_json::json!(target.to_string_lossy());
    });
    let inode_before = std::fs::metadata(&target).unwrap().ino();

    let reopened = EditorService::new();
    reopened.set_data_root(data_b.clone());
    reopened.attach_archive(&ws_b).unwrap();
    let view = reopened.export_task_view(None, Some(&queue_id));
    assert_eq!(view.rows[0].status, "receiptPending", "{:?}", view.rows[0]);
    assert_eq!(
        view.rows[0].reason.as_deref(),
        Some("queue.publish_receipt_pending")
    );

    let continued = reopened.export_continue(&queue_id).unwrap();
    let done = reopened.export_drive(continued).unwrap();
    assert!(
        done.items.iter().all(|item| matches!(
            item.state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        )),
        "{done:?}"
    );
    assert_eq!(
        std::fs::read(&target).unwrap(),
        published_bytes,
        "新目标已发布成片不得改写"
    );
    assert_eq!(
        std::fs::metadata(&target).unwrap().ino(),
        inode_before,
        "已发布原文件不得重复写入"
    );
    let names: Vec<String> = std::fs::read_dir(&target_dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(names, vec![file_name.clone()], "不得生成重复成片");
    assert!(reopened.export_unfinished().unwrap().is_empty());
    reopened.close_archive().unwrap();
    std::fs::remove_dir_all(root.root()).ok();
    let _ = data_b;
}

/// 授权迁移目标目录被替换：停住待核对且不向新目录写入。
#[test]
fn authorized_migration_target_change_stays_needs_reconcile() {
    let (root, data_b, ws_b, queue_id, target_dir, _file_name) =
        restored_migration_queue("settle-migrated-target");
    std::fs::rename(&target_dir, root.root().join("migrated-out-old")).unwrap();
    std::fs::create_dir_all(&target_dir).unwrap();

    let reopened = EditorService::new();
    reopened.set_data_root(data_b.clone());
    reopened.attach_archive(&ws_b).unwrap();
    let error = reopened.export_continue(&queue_id).unwrap_err();
    assert_eq!(error.stable_code(), "service.fault.queue.frozen_none");
    let queues = reopened.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1);
    assert_eq!(queues[0].items[0].state, QueueItemState::NeedsReconcile);
    assert_eq!(
        queues[0].items[0].reason.as_deref(),
        Some("migration.target_changed")
    );
    assert!(
        std::fs::read_dir(&target_dir).unwrap().next().is_none(),
        "目标已变化时不得写入新目录"
    );
    let view = reopened.export_task_view(None, Some(&queue_id));
    assert_eq!(view.rows[0].status, "receiptPending");
    assert_eq!(
        view.rows[0].reason.as_deref(),
        Some("migration.target_changed")
    );
    assert!(!view.rows[0].resumable);
    // 再次继续同样停住，不派工、不写文件。
    assert!(reopened.export_continue(&queue_id).is_err());
    assert!(std::fs::read_dir(&target_dir).unwrap().next().is_none());
    reopened.close_archive().unwrap();
    std::fs::remove_dir_all(root.root()).ok();
    let _ = data_b;
}

/// 授权迁移后证据缺失或新目标同名冲突：停住待核对，不覆盖既有文件。
#[test]
fn authorized_migration_missing_ledger_and_existing_target_stay_blocked() {
    // 证据缺失：行带尝试键但查不到发布日志。
    let (root, data_b, ws_b, queue_id, target_dir, file_name) =
        restored_migration_queue("settle-migrated-ledger");
    let key = "pub-dddddddddddddddddddddddddddddddd";
    let db = ws_b.join("lumicraft.edits.sqlite3");
    edit_queue_payload(&db, &queue_id, |value| {
        let row = queue_row(value, &file_name);
        row["state"] = serde_json::json!("pending");
        row["journalKey"] = serde_json::json!(key);
    });
    let reopened = EditorService::new();
    reopened.set_data_root(data_b.clone());
    reopened.attach_archive(&ws_b).unwrap();
    assert!(reopened.export_continue(&queue_id).is_err());
    let queues = reopened.export_unfinished().unwrap();
    assert_eq!(queues[0].items[0].state, QueueItemState::NeedsReconcile);
    assert_eq!(
        queues[0].items[0].reason.as_deref(),
        Some("queue.publish_needs_check")
    );
    assert!(std::fs::read_dir(&target_dir).unwrap().next().is_none());
    reopened.close_archive().unwrap();
    std::fs::remove_dir_all(root.root()).ok();
    drop(data_b);

    // 同名冲突：确认后新目标出现文件（无发布证据）：不覆盖、不派工。
    let (root, data_b, ws_b, queue_id, target_dir, file_name) =
        restored_migration_queue("settle-migrated-conflict");
    let sentinel = target_dir.join(&file_name);
    std::fs::write(&sentinel, b"existing-user-file").unwrap();
    let reopened = EditorService::new();
    reopened.set_data_root(data_b.clone());
    reopened.attach_archive(&ws_b).unwrap();
    assert!(reopened.export_continue(&queue_id).is_err());
    let queues = reopened.export_unfinished().unwrap();
    assert_eq!(queues[0].items[0].state, QueueItemState::NeedsReconcile);
    assert_eq!(
        queues[0].items[0].reason.as_deref(),
        Some("migration.target_exists")
    );
    assert_eq!(
        std::fs::read(&sentinel).unwrap(),
        b"existing-user-file",
        "已存在同名文件不得被覆盖"
    );
    reopened.close_archive().unwrap();
    std::fs::remove_dir_all(root.root()).ok();
    let _ = data_b;
}
