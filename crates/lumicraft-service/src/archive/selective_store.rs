//! V4-22 · 选择性恢复的档库实例代号与结果回执（档库 v18）。
//!
//! 目标库归属由 `archive_instance.generation` 与数据库文件身份共同核对；整库替换或
//! 回退后在维护边界更新代号。回执按操作 ID 唯一，随档库事务整体写入。

use rusqlite::{Connection, OptionalExtension as _};

use super::{ArchiveError, new_id};

/// v18 新增的实例代号与选择性恢复回执表。
pub(crate) const SELECTIVE_RESTORE_SCHEMA_SQL: &str = "\
CREATE TABLE IF NOT EXISTS archive_instance (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    generation TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS selective_restore_receipt (
    op_id TEXT PRIMARY KEY,
    candidate_id TEXT NOT NULL,
    target_generation TEXT NOT NULL,
    plan_digest TEXT NOT NULL,
    status TEXT NOT NULL,
    result_json TEXT NOT NULL,
    created_at INTEGER NOT NULL
);";

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

/// 幂等建表并保证实例代号存在。
pub(crate) fn ensure_schema(conn: &Connection) -> Result<(), ArchiveError> {
    conn.execute_batch(SELECTIVE_RESTORE_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("ensure_selective_store"))?;
    ensure_instance(conn)
}

/// 保证库内存在唯一实例代号；已有则不动。
pub(crate) fn ensure_instance(conn: &Connection) -> Result<(), ArchiveError> {
    let exists: i64 = conn
        .query_row("SELECT COUNT(*) FROM archive_instance", [], |row| {
            row.get(0)
        })
        .map_err(|_| ArchiveError::Init("instance_probe"))?;
    if exists == 0 {
        conn.execute(
            "INSERT INTO archive_instance (id, generation, created_at) VALUES (1, ?1, ?2)",
            rusqlite::params![new_id("lib-"), now_seconds()],
        )
        .map_err(|_| ArchiveError::Init("instance_insert"))?;
    }
    Ok(())
}

/// 读取当前目标库实例代号。
pub(crate) fn library_generation(conn: &Connection) -> Result<String, ArchiveError> {
    conn.query_row(
        "SELECT generation FROM archive_instance WHERE id = 1",
        [],
        |row| row.get(0),
    )
    .optional()
    .map_err(|_| ArchiveError::Write("instance_read"))?
    .ok_or(ArchiveError::Unavailable("instance_missing"))
}

/// 维护边界换代：整库替换或回退后更新实例代号；旧回执只作为历史保留。
#[allow(dead_code, reason = "维护边界换代由后续恢复流程调用")]
pub(crate) fn rotate_instance(conn: &Connection) -> Result<String, ArchiveError> {
    let generation = new_id("lib-");
    conn.execute(
        "INSERT INTO archive_instance (id, generation, created_at) VALUES (1, ?1, ?2)
         ON CONFLICT(id) DO UPDATE SET generation = excluded.generation, created_at = excluded.created_at",
        rusqlite::params![generation, now_seconds()],
    )
    .map_err(|_| ArchiveError::Write("instance_rotate"))?;
    Ok(generation)
}
