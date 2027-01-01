//! V4-22/任务 10–11 · 中断裁决与归属不明的保留/条件恢复。

#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_service::EditorService;
use lumicraft_service::backup::selective::{IntentFile, PublishIntent, file_sha256};
use rusqlite::Connection;

static SEQ: AtomicU64 = AtomicU64::new(0);

struct Env {
    dir: PathBuf,
    service: EditorService,
    workspace: PathBuf,
    db: PathBuf,
    generation: String,
}

fn env(tag: &str) -> Env {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v422-recovery-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    let data_root = dir.join("data");
    let workspace = data_root.join("workspace");
    let service = EditorService::new();
    service.boot_and_attach(&data_root).unwrap();
    let db = workspace.join("lumicraft.edits.sqlite3");
    let generation: String = Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT generation FROM archive_instance WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    Env {
        dir,
        service,
        workspace,
        db,
        generation,
    }
}

fn intent(
    env: &Env,
    op_id: &str,
    role: &str,
    file_path: &Path,
    status: &str,
    published: bool,
) -> PublishIntent {
    let sha = file_sha256(file_path).unwrap_or_else(|| "a".repeat(64));
    let intent = PublishIntent {
        op_id: op_id.to_string(),
        candidate_id: "sel-cand".to_string(),
        target_generation: env.generation.clone(),
        target_db_path: env.db.to_string_lossy().to_string(),
        plan_digest: "d".repeat(64),
        status: status.to_string(),
        created_at: 1,
        files: vec![IntentFile {
            role: role.to_string(),
            identity: sha.clone(),
            final_path: file_path.to_string_lossy().to_string(),
            expected_sha256: sha,
            published,
            reused: false,
        }],
    };
    intent.save(&env.workspace).unwrap();
    intent
}

#[test]
fn interrupted_intents_are_classified_by_evidence_and_retry_keeps_files() {
    let env = env("interrupt");
    // 1) 计划阶段中断：目标无文件 → 待重试，不冒充完成。
    let missing_file = env.dir.join("outputs/missing.png");
    let planned = intent(&env, "selop-a", "original", &missing_file, "planned", false);
    let entries = env.service.selective_restore_recovery().unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.op_id == planned.op_id)
        .unwrap();
    assert_eq!(entry.status, "retry_pending");
    assert_eq!(entry.reason, "files_missing");
    assert_eq!(entry.files_missing, 1);
    assert!(entry.result.is_none());

    // 2) 文件已发布但未记账（意图只走完暂存）：文件保留并报待核对，
    //    除非能证明发布由本操作完成（已记录 published）。
    let published_file = env.dir.join("outputs/published.png");
    fs::create_dir_all(published_file.parent().unwrap()).unwrap();
    fs::write(&published_file, b"published-bytes").unwrap();
    let unrecorded = intent(
        &env,
        "selop-b",
        "original",
        &published_file,
        "planned",
        false,
    );
    let entries = env.service.selective_restore_recovery().unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.op_id == unrecorded.op_id)
        .unwrap();
    assert_eq!(entry.status, "needs_review");
    assert_eq!(entry.reason, "unrecorded_same_bytes_file");
    assert!(published_file.exists(), "外部同名同字节文件须保留");
    let reviewed = env
        .service
        .selective_restore_recovery_resolve(&unrecorded.op_id)
        .unwrap();
    assert_eq!(reviewed.status, "needs_review");
    assert!(published_file.exists());

    // 3) 已记录发布的文件 + 无回执：待重试；重试只补所缺且复用已发布文件。
    let recorded_file = env.dir.join("outputs/recorded.png");
    fs::create_dir_all(recorded_file.parent().unwrap()).unwrap();
    fs::write(&recorded_file, b"recorded-bytes").unwrap();
    let recorded = intent(
        &env,
        "selop-c",
        "original",
        &recorded_file,
        "files_published",
        true,
    );
    let entries = env.service.selective_restore_recovery().unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.op_id == recorded.op_id)
        .unwrap();
    assert_eq!(entry.status, "retry_pending");
    assert_eq!(entry.reason, "receipt_missing");
    assert_eq!(entry.files_present, 1);

    // 4) 文件未改动且无引用：条件恢复只清理本次文件；普通档库操作继续可用。
    let cleanup_file = env.dir.join("outputs/cleanup.png");
    fs::create_dir_all(cleanup_file.parent().unwrap()).unwrap();
    fs::write(&cleanup_file, b"cleanup-bytes").unwrap();
    let cleanup = intent(
        &env,
        "selop-d",
        "original",
        &cleanup_file,
        "files_published",
        true,
    );
    let resolved = env
        .service
        .selective_restore_recovery_resolve(&cleanup.op_id)
        .unwrap();
    assert_eq!(resolved.status, "cleaned");
    assert!(!cleanup_file.exists());
    assert!(
        env.service
            .layout_list(lumicraft_service::LayoutAssetKind::Work)
            .is_ok()
    );

    env.service.close_archive().unwrap();
    let _ = fs::remove_dir_all(&env.dir);
}

#[test]
fn ownership_uncertainty_preserves_records_and_files_and_boot_reconcile_sees_it() {
    let env = env("ownership");
    let file = env.dir.join("outputs/external.png");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"external-bytes").unwrap();
    // 同路径换库 / 旧快照回退：目标代号不符。
    let mut foreign = intent(
        &env,
        "selop-old",
        "original",
        &file,
        "files_published",
        true,
    );
    foreign.target_generation = "lib-old-generation".to_string();
    foreign.save(&env.workspace).unwrap();
    // 目标路径不符（外部卷/换位置）：归属无法证明。
    let mut other_path = intent(
        &env,
        "selop-other",
        "original",
        &file,
        "files_published",
        true,
    );
    other_path.target_db_path = env
        .dir
        .join("other-data/workspace/lumicraft.edits.sqlite3")
        .to_string_lossy()
        .to_string();
    other_path.save(&env.workspace).unwrap();
    // 同字节文件被外部进程占用且内容已变：保留并待核对。
    let changed_file = env.dir.join("outputs/changed.png");
    fs::create_dir_all(changed_file.parent().unwrap()).unwrap();
    fs::write(&changed_file, b"changed-content").unwrap();
    let mut changed = intent(
        &env,
        "selop-changed",
        "original",
        &changed_file,
        "files_published",
        true,
    );
    changed.files[0].expected_sha256 = "b".repeat(64);
    changed.save(&env.workspace).unwrap();

    let entries = env.service.selective_restore_recovery().unwrap();
    let old = entries
        .iter()
        .find(|entry| entry.op_id == "selop-old")
        .unwrap();
    assert_eq!(old.status, "needs_review");
    assert_eq!(old.reason, "ownership_uncertain");
    let other = entries
        .iter()
        .find(|entry| entry.op_id == "selop-other")
        .unwrap();
    assert_eq!(other.status, "needs_review");
    assert_eq!(other.reason, "ownership_uncertain");
    let conflict = entries
        .iter()
        .find(|entry| entry.op_id == "selop-changed")
        .unwrap();
    assert_eq!(conflict.status, "needs_review");
    assert_eq!(conflict.reason, "file_content_conflict");

    // 条件恢复不清理归属不明或内容变化的文件与记录。
    for op_id in ["selop-old", "selop-other", "selop-changed"] {
        let resolved = env
            .service
            .selective_restore_recovery_resolve(op_id)
            .unwrap();
        assert_eq!(resolved.status, "needs_review");
    }
    assert!(file.exists());
    assert_eq!(fs::read(&changed_file).unwrap(), b"changed-content");
    assert_eq!(
        PublishIntent::list_pending(&env.workspace)
            .iter()
            .filter(|intent| intent.op_id.starts_with("selop-"))
            .count(),
        3
    );

    // 重开：启动清理先核对选择性恢复归属，保留待核对记录与外部文件。
    env.service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.boot_and_attach(&env.dir.join("data")).unwrap();
    assert!(file.exists());
    let entries = reopened.selective_restore_recovery().unwrap();
    assert!(
        entries
            .iter()
            .any(|entry| entry.op_id == "selop-old" && entry.status == "needs_review")
    );
    reopened.close_archive().unwrap();
    let _ = fs::remove_dir_all(&env.dir);
}

#[test]
fn committed_receipt_wins_over_lost_reply_and_referenced_files_are_preserved() {
    let env = env("receipt");
    let file = env.dir.join("outputs/owned.png");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, b"owned-bytes").unwrap();
    let owned = intent(&env, "selop-r", "original", &file, "files_published", true);
    // 模拟档库事务已提交但回复丢失：写入回执后重开核对直接定位原结果。
    let result = lumicraft_service::backup::selective::SelectiveRestoreResult {
        op_id: owned.op_id.clone(),
        candidate_id: "sel-cand".to_string(),
        target_generation: env.generation.clone(),
        plan_digest: "d".repeat(64),
        created_at: 1,
        items: Vec::new(),
    };
    let json = serde_json::to_string(&result).unwrap();
    let conn = Connection::open(&env.db).unwrap();
    conn.execute(
        "INSERT INTO selective_restore_receipt
           (op_id, candidate_id, target_generation, plan_digest, status, result_json, created_at)
         VALUES (?1, ?2, ?3, ?4, 'committed', ?5, 1)",
        rusqlite::params![
            result.op_id,
            result.candidate_id,
            result.target_generation,
            result.plan_digest,
            json
        ],
    )
    .unwrap();
    drop(conn);

    let entries = env.service.selective_restore_recovery().unwrap();
    let entry = entries
        .iter()
        .find(|entry| entry.op_id == "selop-r")
        .unwrap();
    assert_eq!(entry.status, "committed");
    assert_eq!(entry.reason, "receipt_present");
    assert_eq!(entry.result, Some(result));
    // 回执优先：条件恢复不会删除已提交操作的文件。
    let resolved = env
        .service
        .selective_restore_recovery_resolve("selop-r")
        .unwrap();
    assert_eq!(resolved.status, "committed");
    assert!(file.exists());

    // 已登记引用的文件即使未写回执也不清理。
    let referenced = env.dir.join("objects/referenced.bin");
    fs::create_dir_all(referenced.parent().unwrap()).unwrap();
    fs::write(&referenced, b"ref-bytes").unwrap();
    {
        let conn = Connection::open(&env.db).unwrap();
        conn.execute(
            "INSERT INTO photo_source (source_path, source_sha256, current_variant_id) VALUES (?1, ?2, '')",
            rusqlite::params![
                std::os::unix::ffi::OsStrExt::as_bytes(referenced.as_os_str()),
                "c".repeat(64)
            ],
        )
        .unwrap();
    }
    intent(
        &env,
        "selop-ref",
        "original",
        &referenced,
        "files_published",
        true,
    );
    let resolved = env
        .service
        .selective_restore_recovery_resolve("selop-ref")
        .unwrap();
    assert_eq!(resolved.status, "needs_review");
    assert_eq!(resolved.reason, "file_preserved");
    assert!(referenced.exists());

    env.service.close_archive().unwrap();
    let _ = fs::remove_dir_all(&env.dir);
}
