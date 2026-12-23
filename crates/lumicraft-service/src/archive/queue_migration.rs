//! V4-02 · 队列迁移状态、源发布证据、逐行确认与新目标授权的持久化（档库 v16）。
//!
//! 恢复身份、迁移批次与逐行状态保存在档库独立表中，与两类队列记录按（队列类型、批次、
//! 稳定行 ID）关联；授权字段（目标、目录身份、计划摘要与逐行确认）只能由迁移服务通过
//! 本模块写入，普通队列载荷保存入口不触碰这些表。
//!
//! 升级自 V3-27 的已恢复库时，在开放派工前核对 `.v327-queue-migration.json` 与两类队列
//! 记录：可对应的未完成行要求重新确认，已完成事实保留；旁文件损坏或无法对应且影响不明时
//! 暂停两类持久队列续跑并保留重试入口。导入结果先落库，再停用旧旁文件，中断后可重试。

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::{Archive, ArchiveError};

/// V3-27 迁移旁文件（位于档库所在工作区）。
pub(crate) const V327_SIDECAR_FILE: &str = ".v327-queue-migration.json";

/// v16 新增的迁移状态／授权表。fresh 库与升级库共用同一份常量。
pub(crate) const QUEUE_MIGRATION_SCHEMA_SQL: &str = "\
CREATE TABLE IF NOT EXISTS restore_identity (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    op_id TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS queue_migration_batch (
    queue_kind TEXT NOT NULL,
    batch_id TEXT NOT NULL,
    restore_op_id TEXT NOT NULL DEFAULT '',
    paused INTEGER NOT NULL DEFAULT 1,
    old_target TEXT NOT NULL DEFAULT '',
    target_dir TEXT,
    state TEXT NOT NULL DEFAULT 'paused',
    plan_digest TEXT,
    dir_identity TEXT,
    confirmed_at INTEGER,
    generation INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (queue_kind, batch_id)
);
CREATE TABLE IF NOT EXISTS queue_migration_row (
    queue_kind TEXT NOT NULL,
    batch_id TEXT NOT NULL,
    row_id TEXT NOT NULL,
    ordinal INTEGER NOT NULL,
    class TEXT NOT NULL,
    reason TEXT NOT NULL,
    new_attempt INTEGER NOT NULL DEFAULT 0,
    attempt_id TEXT NOT NULL DEFAULT '',
    old_target TEXT NOT NULL DEFAULT '',
    old_destination TEXT,
    file_name TEXT NOT NULL DEFAULT '',
    sha256 TEXT,
    old_attempt_key TEXT,
    source_hint TEXT,
    planned_file_name TEXT,
    planned_target TEXT,
    confirmed INTEGER NOT NULL DEFAULT 0,
    generation INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (queue_kind, batch_id, row_id)
);
CREATE TABLE IF NOT EXISTS queue_migration_import (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    state TEXT NOT NULL DEFAULT 'imported',
    pause_all INTEGER NOT NULL DEFAULT 0,
    imported_at INTEGER NOT NULL
);";

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// 持久化的迁移行（新尝试与授权计划同表保存）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMigrationRow {
    pub row_id: String,
    pub ordinal: u32,
    pub class: String,
    pub reason: String,
    pub new_attempt: bool,
    pub attempt_id: String,
    pub old_target: String,
    pub old_destination: Option<String>,
    pub file_name: String,
    pub sha256: Option<String>,
    pub old_attempt_key: Option<String>,
    /// 缺失依赖时的已知来源提示（仅展示/重连用）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_hint: Option<String>,
    pub planned_file_name: Option<String>,
    pub planned_target: Option<String>,
    pub confirmed: bool,
    pub generation: u64,
}

/// 持久化的迁移批次（含暂停与目标授权）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredMigrationBatch {
    pub queue_kind: String,
    pub batch_id: String,
    pub restore_op_id: String,
    pub paused: bool,
    pub old_target: String,
    pub target_dir: Option<String>,
    /// paused / confirmed / terminal。
    pub state: String,
    pub plan_digest: Option<String>,
    pub dir_identity: Option<String>,
    pub confirmed_at: Option<i64>,
    pub generation: u64,
    pub rows: Vec<StoredMigrationRow>,
}

/// 档库中的迁移状态快照（含恢复身份与旁文件导入结果）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StoredMigrationState {
    pub restore_op_id: Option<String>,
    pub batches: Vec<StoredMigrationBatch>,
    pub import_state: Option<String>,
    pub import_pause_all: bool,
}

impl StoredMigrationState {
    #[must_use]
    pub fn batch(&self, queue_kind: &str, batch_id: &str) -> Option<&StoredMigrationBatch> {
        self.batches
            .iter()
            .find(|batch| batch.queue_kind == queue_kind && batch.batch_id == batch_id)
    }

    /// 没有任何恢复身份、批次与导入记录（普通本机库）。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.restore_op_id.is_none()
            && self.batches.is_empty()
            && self.import_state.is_none()
            && !self.import_pause_all
    }
}

fn insert_batch(conn: &Connection, batch: &StoredMigrationBatch) -> Result<(), ArchiveError> {
    conn.execute(
        "DELETE FROM queue_migration_batch WHERE queue_kind = ?1 AND batch_id = ?2",
        params![batch.queue_kind, batch.batch_id],
    )
    .map_err(|_| ArchiveError::Write("migration_batch_delete"))?;
    conn.execute(
        "DELETE FROM queue_migration_row WHERE queue_kind = ?1 AND batch_id = ?2",
        params![batch.queue_kind, batch.batch_id],
    )
    .map_err(|_| ArchiveError::Write("migration_rows_delete"))?;
    conn.execute(
        "INSERT INTO queue_migration_batch (
             queue_kind, batch_id, restore_op_id, paused, old_target, target_dir, state,
             plan_digest, dir_identity, confirmed_at, generation
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            batch.queue_kind,
            batch.batch_id,
            batch.restore_op_id,
            i64::from(batch.paused),
            batch.old_target,
            batch.target_dir,
            batch.state,
            batch.plan_digest,
            batch.dir_identity,
            batch.confirmed_at,
            i64::try_from(batch.generation).unwrap_or(i64::MAX),
        ],
    )
    .map_err(|_| ArchiveError::Write("migration_batch_insert"))?;
    for row in &batch.rows {
        conn.execute(
            "INSERT INTO queue_migration_row (
                 queue_kind, batch_id, row_id, ordinal, class, reason, new_attempt,
                 attempt_id, old_target, old_destination, file_name, sha256,
                 old_attempt_key, source_hint, planned_file_name, planned_target, confirmed, generation
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)",
            params![
                batch.queue_kind,
                batch.batch_id,
                row.row_id,
                i64::from(row.ordinal),
                row.class,
                row.reason,
                i64::from(row.new_attempt),
                row.attempt_id,
                row.old_target,
                row.old_destination,
                row.file_name,
                row.sha256,
                row.old_attempt_key,
                row.source_hint,
                row.planned_file_name,
                row.planned_target,
                i64::from(row.confirmed),
                i64::try_from(row.generation).unwrap_or(i64::MAX),
            ],
        )
        .map_err(|_| ArchiveError::Write("migration_row_insert"))?;
    }
    Ok(())
}

/// 写入一次完整恢复的迁移身份与暂停批次：先清掉来源快照自带的旧迁移记录、授权与导入标记，
/// 再在同一事务写入本次恢复身份（即使无待续队列也记录）与逐批分类结果。
///
/// # Errors
///
/// 写入失败或事务提交失败。
pub fn replace_restore_state(
    conn: &Connection,
    op_id: &str,
    batches: &[StoredMigrationBatch],
) -> Result<(), ArchiveError> {
    let tx = conn
        .unchecked_transaction()
        .map_err(|_| ArchiveError::Write("migration_replace_begin"))?;
    for sql in [
        "DELETE FROM queue_migration_row",
        "DELETE FROM queue_migration_batch",
        "DELETE FROM queue_migration_import",
        "DELETE FROM restore_identity",
    ] {
        tx.execute(sql, [])
            .map_err(|_| ArchiveError::Write("migration_replace_clear"))?;
    }
    tx.execute(
        "INSERT INTO restore_identity (id, op_id, created_at) VALUES (1, ?1, ?2)",
        params![op_id, now_seconds()],
    )
    .map_err(|_| ArchiveError::Write("migration_identity_insert"))?;
    for batch in batches {
        insert_batch(&tx, batch)?;
    }
    tx.commit()
        .map_err(|_| ArchiveError::Write("migration_replace_commit"))
}

/// 读取迁移状态；没有记录时返回默认空快照（调用方用 `is_empty` 区分普通库）。
///
/// # Errors
///
/// SQL 执行失败。
#[allow(
    clippy::type_complexity,
    clippy::too_many_lines,
    reason = "逐列读出持久化的迁移批次与行"
)]
pub fn read_state(conn: &Connection) -> Result<StoredMigrationState, ArchiveError> {
    let restore_op_id: Option<String> = conn
        .query_row(
            "SELECT op_id FROM restore_identity WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("migration_identity_read"))?;
    let import: Option<(String, i64)> = conn
        .query_row(
            "SELECT state, pause_all FROM queue_migration_import WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("migration_import_read"))?;
    let batch_rows: Vec<(
        String,
        String,
        String,
        i64,
        String,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
        i64,
    )> = conn
        .prepare(
            "SELECT queue_kind, batch_id, restore_op_id, paused, old_target, target_dir, state,
                    plan_digest, dir_identity, confirmed_at, generation
               FROM queue_migration_batch ORDER BY queue_kind, rowid",
        )
        .map_err(|_| ArchiveError::Write("migration_batch_many"))?
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
                row.get(5)?,
                row.get(6)?,
                row.get(7)?,
                row.get(8)?,
                row.get(9)?,
                row.get(10)?,
            ))
        })
        .map_err(|_| ArchiveError::Write("migration_batch_query"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ArchiveError::Write("migration_batch_rows"))?;
    let mut batches = Vec::with_capacity(batch_rows.len());
    for (
        queue_kind,
        batch_id,
        restore_op_id,
        paused,
        old_target,
        target_dir,
        state,
        plan_digest,
        dir_identity,
        confirmed_at,
        generation,
    ) in batch_rows
    {
        let rows: Vec<StoredMigrationRow> = conn
            .prepare(
                "SELECT row_id, ordinal, class, reason, new_attempt, attempt_id, old_target,
                        old_destination, file_name, sha256, old_attempt_key, source_hint,
                        planned_file_name, planned_target, confirmed, generation
                   FROM queue_migration_row
                  WHERE queue_kind = ?1 AND batch_id = ?2
                  ORDER BY ordinal, row_id",
            )
            .map_err(|_| ArchiveError::Write("migration_row_many"))?
            .query_map(params![queue_kind, batch_id], |row| {
                Ok(StoredMigrationRow {
                    row_id: row.get(0)?,
                    ordinal: u32::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    class: row.get(2)?,
                    reason: row.get(3)?,
                    new_attempt: row.get::<_, i64>(4)? != 0,
                    attempt_id: row.get(5)?,
                    old_target: row.get(6)?,
                    old_destination: row.get(7)?,
                    file_name: row.get(8)?,
                    sha256: row.get(9)?,
                    old_attempt_key: row.get(10)?,
                    source_hint: row.get(11)?,
                    planned_file_name: row.get(12)?,
                    planned_target: row.get(13)?,
                    confirmed: row.get::<_, i64>(14)? != 0,
                    generation: u64::try_from(row.get::<_, i64>(15)?).unwrap_or(0),
                })
            })
            .map_err(|_| ArchiveError::Write("migration_row_query"))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("migration_row_rows"))?;
        batches.push(StoredMigrationBatch {
            queue_kind,
            batch_id,
            restore_op_id,
            paused: paused != 0,
            old_target,
            target_dir,
            state,
            plan_digest,
            dir_identity,
            confirmed_at,
            generation: u64::try_from(generation).unwrap_or(0),
            rows,
        });
    }
    Ok(StoredMigrationState {
        restore_op_id,
        batches,
        import_state: import.as_ref().map(|(state, _)| state.clone()),
        import_pause_all: import.is_some_and(|(_, pause)| pause != 0),
    })
}

/// 只读读取档库文件中的迁移状态（服务尚未接库或展示时用）；旧版本无迁移表返回 `None`。
///
/// # Errors
///
/// 档库不可读或查询失败。
pub fn read_state_file(db_path: &Path) -> Result<Option<StoredMigrationState>, ArchiveError> {
    if !db_path.exists() {
        return Ok(None);
    }
    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| ArchiveError::Unavailable("migration_open"))?;
    let has_table: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'queue_migration_batch')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| ArchiveError::Write("migration_probe"))?;
    if !has_table {
        return Ok(None);
    }
    let state = read_state(&conn)?;
    Ok((!state.is_empty()).then_some(state))
}

impl Archive {
    /// 当前档库的迁移状态（含恢复身份与旁文件导入结果）。
    ///
    /// # Errors
    ///
    /// SQL 执行失败。
    pub fn migration_state(&self) -> Result<StoredMigrationState, ArchiveError> {
        let conn = self.connection()?;
        read_state(&conn)
    }

    /// 读取指定迁移批次；不存在返回 `None`。
    ///
    /// # Errors
    ///
    /// SQL 执行失败。
    pub fn migration_batch(
        &self,
        queue_kind: &str,
        batch_id: &str,
    ) -> Result<Option<StoredMigrationBatch>, ArchiveError> {
        Ok(self.migration_state()?.batch(queue_kind, batch_id).cloned())
    }

    /// 写入／更新一个迁移批次（含逐行状态与授权字段）；仅供迁移服务调用。
    ///
    /// # Errors
    ///
    /// SQL 或事务失败。
    pub fn put_migration_batch(&self, batch: &StoredMigrationBatch) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("migration_put_begin"))?;
        insert_batch(&tx, batch)?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("migration_put_commit"))
    }

    /// 迁移授权与排版票变更在同一 SQLite 事务落盘。
    ///
    /// # Errors
    ///
    /// SQL 或事务失败。
    pub fn update_migration_batch_with_ticket(
        &self,
        batch: &StoredMigrationBatch,
        ticket: &crate::layout_ticket::LayoutTicket,
        ticket_state: &str,
    ) -> Result<(), ArchiveError> {
        let payload = serde_json::to_string(ticket)
            .map_err(|_| ArchiveError::Write("migration_ticket_encode"))?;
        let now = super::now_seconds();
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("migration_ticket_begin"))?;
        insert_batch(&tx, batch)?;
        tx.execute(
            "INSERT INTO layout_ticket (batch_id, payload, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(batch_id) DO UPDATE SET
                 payload = excluded.payload, state = excluded.state, updated_at = excluded.updated_at",
            params![ticket.batch_id, payload, ticket_state, now],
        )
        .map_err(|_| ArchiveError::Write("migration_ticket_put"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("migration_ticket_commit"))?;
        Ok(())
    }

    /// 迁移授权与照片导出队列变更在同一 SQLite 事务落盘。
    ///
    /// # Errors
    ///
    /// SQL 或事务失败。
    pub(crate) fn update_migration_batch_with_queue(
        &self,
        batch: &StoredMigrationBatch,
        record: &crate::archive::ExportQueueRecord,
        queue_state: super::QueueState,
    ) -> Result<(), ArchiveError> {
        let payload = serde_json::to_string(record)
            .map_err(|_| ArchiveError::Write("migration_queue_encode"))?;
        let now = super::now_seconds();
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("migration_queue_begin"))?;
        insert_batch(&tx, batch)?;
        tx.execute(
            "INSERT INTO export_queue (batch_id, payload, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(batch_id) DO UPDATE SET
                 payload = excluded.payload, state = excluded.state, updated_at = excluded.updated_at",
            params![record.batch_id, payload, queue_state.as_str(), now],
        )
        .map_err(|_| ArchiveError::Write("migration_queue_put"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("migration_queue_commit"))?;
        Ok(())
    }

    /// V4-02：按迁移代次保存排版票。已有迁移批次时必须已确认、代次一致且由迁移流程调用；
    /// 普通整票写入与晚到的核对结果都会被拒绝，不能覆盖后续确认。
    ///
    /// # Errors
    ///
    /// 迁移批次暂停、代次变化、缺失授权或 SQL 失败。
    pub fn put_layout_ticket_generation(
        &self,
        ticket: &crate::layout_ticket::LayoutTicket,
        ticket_state: &str,
        expected_generation: Option<u64>,
    ) -> Result<(), ArchiveError> {
        let payload = serde_json::to_string(ticket)
            .map_err(|_| ArchiveError::Write("layout_ticket_encode"))?;
        let now = super::now_seconds();
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("layout_ticket_begin"))?;
        let migrated: Option<(i64, String, i64)> = tx
            .query_row(
                "SELECT paused, state, generation FROM queue_migration_batch
                  WHERE queue_kind = 'layout' AND batch_id = ?1",
                params![ticket.batch_id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("layout_ticket_migration_probe"))?;
        match (migrated, expected_generation) {
            (Some((paused, state, generation)), Some(expected)) => {
                if paused != 0 || state != "confirmed" {
                    return Err(ArchiveError::Write("layout_ticket.migrated_paused"));
                }
                if u64::try_from(generation).unwrap_or(0) != expected {
                    return Err(ArchiveError::Write("layout_ticket.migration_stale"));
                }
            }
            (Some(_), None) => {
                return Err(ArchiveError::Write("layout_ticket.migrated"));
            }
            (None, Some(_)) => {
                return Err(ArchiveError::Write("layout_ticket.migration_missing"));
            }
            (None, None) => {}
        }
        tx.execute(
            "INSERT INTO layout_ticket (batch_id, payload, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(batch_id) DO UPDATE SET
                 payload = excluded.payload, state = excluded.state, updated_at = excluded.updated_at",
            params![ticket.batch_id, payload, ticket_state, now],
        )
        .map_err(|_| ArchiveError::Write("layout_ticket_put"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("layout_ticket_commit"))?;
        Ok(())
    }

    /// 重试 V3-27 迁移旁文件导入：清除旧的导入结果后重新核对旁文件与两类队列记录。
    /// 旁文件仍损坏或无法对应时继续保持暂停并记录原因。
    ///
    /// # Errors
    ///
    /// SQL 或导入事务失败。
    pub fn retry_sidecar_import(&self) -> Result<(), ArchiveError> {
        let workspace = self
            .db_path
            .parent()
            .ok_or(ArchiveError::Unavailable("workspace_dir"))?;
        let conn = self.connection()?;
        conn.execute("DELETE FROM queue_migration_import WHERE id = 1", [])
            .map_err(|_| ArchiveError::Write("migration_import_retry"))?;
        settle_sidecar_import(&conn, workspace)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacySidecar {
    schema: u32,
    op_id: String,
    batches: Vec<LegacyBatch>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyBatch {
    queue_kind: String,
    batch_id: String,
    old_target: String,
    paused: bool,
    target_dir: Option<String>,
    rows: Vec<LegacyRow>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyRow {
    row_id: String,
    ordinal: u32,
    class: String,
    new_attempt: bool,
    attempt_id: String,
    reason: String,
    file_name: String,
    sha256: Option<String>,
    old_attempt_key: Option<String>,
}

struct QueueSummary {
    ids: BTreeSet<String>,
    unsettled: bool,
}

fn known_class(text: &str) -> bool {
    matches!(
        text,
        "sourceCompleted"
            | "verifiedPublished"
            | "needsReconcile"
            | "resumable"
            | "missingDependency"
    )
}

fn completed_class(text: &str) -> bool {
    matches!(text, "sourceCompleted" | "verifiedPublished")
}

fn queue_summaries(
    conn: &Connection,
) -> Result<BTreeMap<(String, String), QueueSummary>, ArchiveError> {
    let mut out = BTreeMap::new();
    // 排版票：行为 published/cancelled/notRun 视为已结算。
    let layout_rows: Vec<(String, String, String)> = conn
        .prepare("SELECT batch_id, state, payload FROM layout_ticket")
        .map_err(|_| ArchiveError::Write("import_layout_many"))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .map_err(|_| ArchiveError::Write("import_layout_query"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ArchiveError::Write("import_layout_rows"))?;
    for (batch_id, state, payload) in layout_rows {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) else {
            return Err(ArchiveError::Write("import_layout_decode"));
        };
        let mut ids = BTreeSet::new();
        let mut unsettled = state != "finished";
        if let Some(rows) = value.get("rows").and_then(serde_json::Value::as_array) {
            for row in rows {
                if let Some(row_id) = row.get("rowId").and_then(serde_json::Value::as_str) {
                    ids.insert(row_id.to_string());
                }
                let row_state = row
                    .get("state")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if !matches!(row_state, "published" | "cancelled" | "notRun") {
                    unsettled = true;
                }
            }
        } else {
            unsettled = true;
        }
        out.insert(
            ("layout".to_string(), batch_id),
            QueueSummary { ids, unsettled },
        );
    }
    // 照片队列：行为 published/skipped 视为已结算；旧行回退 photoId。
    let queue_rows: Vec<(String, String, String)> = conn
        .prepare("SELECT batch_id, state, payload FROM export_queue")
        .map_err(|_| ArchiveError::Write("import_queue_many"))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .map_err(|_| ArchiveError::Write("import_queue_query"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| ArchiveError::Write("import_queue_rows"))?;
    for (batch_id, state, payload) in queue_rows {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(&payload) else {
            return Err(ArchiveError::Write("import_queue_decode"));
        };
        let mut ids = BTreeSet::new();
        let mut unsettled = state != "finished";
        if let Some(items) = value.get("items").and_then(serde_json::Value::as_array) {
            for item in items {
                let row_id = item
                    .get("rowId")
                    .and_then(serde_json::Value::as_str)
                    .filter(|text| !text.is_empty())
                    .or_else(|| item.get("photoId").and_then(serde_json::Value::as_str));
                if let Some(row_id) = row_id {
                    ids.insert(row_id.to_string());
                }
                let item_state = item
                    .get("state")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                if !matches!(item_state, "published" | "skipped") {
                    unsettled = true;
                }
            }
        } else {
            unsettled = true;
        }
        out.insert(
            ("photo".to_string(), batch_id),
            QueueSummary { ids, unsettled },
        );
    }
    Ok(out)
}

fn build_import_batches(
    conn: &Connection,
    sidecar: &LegacySidecar,
) -> Result<Vec<StoredMigrationBatch>, ArchiveError> {
    let summaries = queue_summaries(conn)?;
    let mut covered: BTreeSet<(String, String)> = BTreeSet::new();
    let mut batches = Vec::new();
    for legacy in &sidecar.batches {
        if !matches!(legacy.queue_kind.as_str(), "photo" | "layout") {
            return Err(ArchiveError::Write("import_kind"));
        }
        if legacy.rows.iter().any(|row| !known_class(&row.class)) {
            return Err(ArchiveError::Write("import_class"));
        }
        let key = (legacy.queue_kind.clone(), legacy.batch_id.clone());
        let any_active = legacy.rows.iter().any(|row| !completed_class(&row.class));
        let Some(summary) = summaries.get(&key) else {
            if any_active {
                // 旁文件有未完成行但本库没有对应批次：影响范围不明。
                return Err(ArchiveError::Write("import_unmatched"));
            }
            continue;
        };
        for row in &legacy.rows {
            if !summary.ids.contains(&row.row_id) {
                return Err(ArchiveError::Write("import_unmatched"));
            }
        }
        covered.insert(key);
        batches.push(StoredMigrationBatch {
            queue_kind: legacy.queue_kind.clone(),
            batch_id: legacy.batch_id.clone(),
            restore_op_id: sidecar.op_id.clone(),
            // 重新确认前保持暂停；已完成事实保留在队列记录中。
            paused: true,
            old_target: legacy.old_target.clone(),
            target_dir: None,
            state: "paused".to_string(),
            plan_digest: None,
            dir_identity: None,
            confirmed_at: None,
            generation: 0,
            rows: legacy
                .rows
                .iter()
                .map(|row| StoredMigrationRow {
                    row_id: row.row_id.clone(),
                    ordinal: row.ordinal,
                    class: row.class.clone(),
                    reason: row.reason.clone(),
                    new_attempt: row.new_attempt,
                    attempt_id: row.attempt_id.clone(),
                    old_target: legacy.old_target.clone(),
                    old_destination: None,
                    file_name: row.file_name.clone(),
                    sha256: row.sha256.clone(),
                    old_attempt_key: row.old_attempt_key.clone(),
                    source_hint: None,
                    planned_file_name: None,
                    planned_target: None,
                    confirmed: false,
                    generation: 0,
                })
                .collect(),
        });
        let _ = &legacy.paused;
        let _ = &legacy.target_dir;
    }
    for (key, summary) in &summaries {
        if summary.unsettled && !covered.contains(key) {
            // 本库有未完成队列但旁文件没有对应批次：影响不明，暂停两类续跑。
            return Err(ArchiveError::Write("import_unmatched"));
        }
    }
    Ok(batches)
}

fn mark_import(conn: &Connection, state: &str, pause_all: bool) -> Result<(), ArchiveError> {
    conn.execute(
        "INSERT INTO queue_migration_import (id, state, pause_all, imported_at)
         VALUES (1, ?1, ?2, ?3)
         ON CONFLICT(id) DO UPDATE SET
             state = excluded.state, pause_all = excluded.pause_all, imported_at = excluded.imported_at",
        params![state, i64::from(pause_all), now_seconds()],
    )
    .map_err(|_| ArchiveError::Write("import_mark"))?;
    Ok(())
}

/// 升级后核对 V3-27 迁移旁文件并落盘导入结果；成功导入后停用旧旁文件。
///
/// # Errors
///
/// SQL 或导入事务失败。
pub(crate) fn settle_sidecar_import(
    conn: &Connection,
    workspace: &Path,
) -> Result<(), ArchiveError> {
    let sidecar = workspace.join(V327_SIDECAR_FILE);
    let existing: Option<String> = conn
        .query_row(
            "SELECT state FROM queue_migration_import WHERE id = 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("import_probe"))?;
    if let Some(state) = existing {
        if state == "imported" {
            // 持久导入结果已落库：停用残留旧文件，不重复导入。
            let _ = std::fs::remove_file(&sidecar);
        }
        return Ok(());
    }
    if !sidecar.exists() {
        return Ok(());
    }
    let parsed = std::fs::read_to_string(&sidecar)
        .ok()
        .and_then(|text| serde_json::from_str::<LegacySidecar>(&text).ok())
        .filter(|sidecar| sidecar.schema == 1);
    let Some(legacy) = parsed else {
        // 旁文件损坏：暂停两类持久队列续跑，保留旁文件与重试入口。
        mark_import(conn, "corrupt", true)?;
        return Ok(());
    };
    let Ok(batches) = build_import_batches(conn, &legacy) else {
        mark_import(conn, "unmatched", true)?;
        return Ok(());
    };
    let tx = conn
        .unchecked_transaction()
        .map_err(|_| ArchiveError::Write("import_begin"))?;
    tx.execute("DELETE FROM queue_migration_row", [])
        .map_err(|_| ArchiveError::Write("import_clear_rows"))?;
    tx.execute("DELETE FROM queue_migration_batch", [])
        .map_err(|_| ArchiveError::Write("import_clear_batches"))?;
    tx.execute("DELETE FROM restore_identity", [])
        .map_err(|_| ArchiveError::Write("import_clear_identity"))?;
    tx.execute(
        "INSERT INTO restore_identity (id, op_id, created_at) VALUES (1, ?1, ?2)",
        params![legacy.op_id, now_seconds()],
    )
    .map_err(|_| ArchiveError::Write("import_identity"))?;
    for batch in &batches {
        insert_batch(&tx, batch)?;
    }
    tx.execute(
        "INSERT INTO queue_migration_import (id, state, pause_all, imported_at)
         VALUES (1, 'imported', 0, ?1)
         ON CONFLICT(id) DO UPDATE SET state = 'imported', pause_all = 0, imported_at = excluded.imported_at",
        params![now_seconds()],
    )
    .map_err(|_| ArchiveError::Write("import_mark_imported"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Write("import_commit"))?;
    // 先落库再停用旧旁文件；若在删除前中断，下次打开看到已导入会补删。
    let _ = std::fs::remove_file(&sidecar);
    if let Ok(dir) = std::fs::File::open(workspace) {
        let _ = dir.sync_all();
    }
    Ok(())
}
