//! C26 · 原片／方案／修订三层存档。
//!
//! `photo_edit` 继续保存**一份已确认修订**，但一条记录不再等于一张照片：每行增加
//! `source_id`、`variant_id` 与不可复用的 `revision_token`；`photo_source` 保存规范
//! 路径＋摘要与原片的当前方案指针。V1/V2 的旧行在持锁备份后一次事务内归入默认方案，
//! 不重写文档、不重解释像素。

#![allow(
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::too_many_lines
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OptionalExtension, params};

use super::makeup_mask::MAKEUP_SCHEMA_SQL;
use super::person_mask::PERSON_SCHEMA_SQL;
use super::skin_mask::SKIN_SCHEMA_SQL;
use super::warp_object::WARP_SCHEMA_SQL;
use super::{
    ARCHIVE_USER_VERSION, Archive, ArchiveError, IncompatibleReason, Lookup, PRESET_MIGRATION_FROM,
    PRESET_SCHEMA_SQL, SourceBinding, StoredRecord, interpret_record, interpret_record_variant,
    lut_index::LUT_SCHEMA_SQL, normalize_preset_name, now_seconds,
};
use lumicraft_core::{EditDocument, ImageVersions, SourceKind};

/// 默认方案名：只用于显示，不进入成像身份。
pub const DEFAULT_VARIANT_NAME: &str = "默认方案";
/// 旧库尚未物化方案时的过渡 ID；只在迁移/测试夹具的旧行里出现。
const LEGACY_VARIANT_ID: &str = "";

/// UI03 T04：同一只读快照下的方案头预查结论。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderStatus {
    /// 指针与表头一致，可作为展示候选；正文与实际兼容性仍由正式准备验证。
    Ready,
    /// 同路径两表均无记录：正常无档基线。
    NoRecord,
    /// 行读取错误／空或歧义指针／已知失配：不可用，保留原因。
    Unavailable,
}

/// UI03 T04：一原片的方案头快照；不含正文、不激活目标、不写库。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantHeaderSnapshot {
    pub status: HeaderStatus,
    pub variants: Vec<VariantEntry>,
    pub reason: Option<&'static str>,
}

/// 方案目录的一条。名称只作展示与选取，ID 才是权威身份。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantEntry {
    pub variant_id: String,
    pub name: String,
    pub revision: u64,
    /// 当前成功提交修订的不可复用标识；出票与回执都认它，不认可再次出现的修订号。
    pub revision_token: String,
    pub current: bool,
}

/// 一次成功写入的修订身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantSave {
    pub photo_id: i64,
    pub revision: u64,
    pub revision_token: String,
}

#[derive(Debug, Clone)]
struct RawVariantRow {
    photo_id: i64,
    revision: i64,
    document_schema: i64,
    image_versions: String,
    document: String,
    variant_id: String,
    variant_name: String,
    revision_token: String,
    source_id: i64,
}

static TOKEN_SEQ: AtomicU64 = AtomicU64::new(0);

fn new_id(prefix: &str) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    let seq = TOKEN_SEQ.fetch_add(1, Ordering::SeqCst);
    format!("{prefix}{nanos:016x}{seq:08x}")
}

/// 在持锁后、任何持久写入之前判断原库版本。`0` 表示全新空库。
pub(crate) fn inspect_version(db_path: &Path) -> Result<(i32, bool), ArchiveError> {
    if !db_path.exists() {
        return Ok((0, true));
    }
    let conn =
        Connection::open(db_path).map_err(|_| ArchiveError::Unavailable("inspect_database"))?;
    let version: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| ArchiveError::Init("inspect_user_version"))?;
    if version != 0
        && version != PRESET_MIGRATION_FROM
        && version != 2
        && version != 3
        && version != ARCHIVE_USER_VERSION
    {
        return Err(ArchiveError::UnknownSchemaVersion(version));
    }
    Ok((version, false))
}

/// 建立 v3 结构。全新库直接走这里；旧库必须先由 [`migrate_v3`] 取一致备份。
pub(crate) fn init_schema(conn: &Connection) -> Result<(), ArchiveError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS photo_source (
             source_id INTEGER PRIMARY KEY AUTOINCREMENT,
             source_path BLOB NOT NULL,
             source_sha256 TEXT NOT NULL COLLATE NOCASE,
             current_variant_id TEXT NOT NULL,
             UNIQUE (source_path, source_sha256)
         );
         CREATE TABLE IF NOT EXISTS photo_edit (
             photo_id INTEGER PRIMARY KEY AUTOINCREMENT,
             source_id INTEGER NOT NULL DEFAULT 0,
             source_path BLOB NOT NULL,
             source_sha256 TEXT NOT NULL COLLATE NOCASE,
             variant_id TEXT NOT NULL DEFAULT '',
             variant_name TEXT NOT NULL DEFAULT '',
             revision INTEGER NOT NULL CHECK (revision > 0),
             revision_token TEXT NOT NULL DEFAULT '',
             document_schema INTEGER NOT NULL,
             image_versions TEXT NOT NULL,
             document TEXT NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS photo_edit_variant
             ON photo_edit (variant_id);
         CREATE UNIQUE INDEX IF NOT EXISTS photo_edit_source_variant
             ON photo_edit (source_path, source_sha256, variant_name);
         CREATE INDEX IF NOT EXISTS photo_edit_source
             ON photo_edit (source_path, source_sha256);",
    )
    .map_err(|_| ArchiveError::Init("create_variant_schema"))?;
    conn.execute_batch(PRESET_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_preset_table"))?;
    conn.execute_batch(LUT_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_lut_index"))?;
    conn.execute_batch(PERSON_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_person_mask"))?;
    conn.execute_batch(SKIN_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_skin_mask"))?;
    conn.execute_batch(WARP_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_warp_object"))?;
    conn.execute_batch(MAKEUP_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_makeup_mask"))?;
    conn.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
        .map_err(|_| ArchiveError::Init("user_version"))
}

/// 旧库迁移总入口：更早的库先走已有迁移链到 v3，再用**独立事务**加 LUT 索引到 v4。
/// 从 v1／v2 上来时备份在 v3 迁移里做一次；从 v3 上来时备份一次；不迁写方案行或指针。
pub(crate) fn migrate_to_current(
    conn: &mut Connection,
    data_dir: &Path,
    version: i32,
) -> Result<(), ArchiveError> {
    if version < 3 {
        migrate_v3(conn, data_dir, version)?;
    }
    if version < 4 {
        migrate_v4(conn, data_dir, version)?;
    }
    if version < 5 {
        migrate_v5(conn, data_dir, version)?;
    }
    if version < 6 {
        migrate_v6(conn, data_dir, version)?;
    }
    if version < 7 {
        migrate_v7(conn, data_dir, version)?;
    }
    if version < 8 {
        migrate_v8(conn, data_dir, version)?;
    }
    Ok(())
}

/// v7 → v8：持锁备份后只加确认美妆覆盖表，不迁写方案行或任何既有对象。
fn migrate_v8(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    if version >= 7 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("makeup_migrate_begin"))?;
    tx.execute_batch(MAKEUP_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("makeup_migrate_schema"))?;
    tx.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
        .map_err(|_| ArchiveError::Init("makeup_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("makeup_migrate_commit"))
}

/// v6 → v7：持锁备份后只加确认形变对象表，不迁写方案行、人物／皮肤对象或指针。
fn migrate_v7(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    if version >= 6 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("warp_migrate_begin"))?;
    tx.execute_batch(WARP_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("warp_migrate_schema"))?;
    tx.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
        .map_err(|_| ArchiveError::Init("warp_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("warp_migrate_commit"))
}

/// v5 → v6：持锁备份后只加确认皮肤覆盖表，不迁写方案行、人物对象或指针。
fn migrate_v6(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    if version >= 5 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("skin_migrate_begin"))?;
    tx.execute_batch(SKIN_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("skin_migrate_schema"))?;
    tx.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
        .map_err(|_| ArchiveError::Init("skin_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("skin_migrate_commit"))
}

/// v4 → v5：持锁备份后只加确认人物覆盖表，不迁写方案行或当前方案指针。
fn migrate_v5(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    if version >= 4 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("person_migrate_begin"))?;
    tx.execute_batch(PERSON_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("person_migrate_schema"))?;
    tx.pragma_update(None, "user_version", ARCHIVE_USER_VERSION)
        .map_err(|_| ArchiveError::Init("person_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("person_migrate_commit"))
}

/// v3 → v4：持锁备份后只加 LUT 索引表，`photo_edit`／`photo_source` 一行不碰。
fn migrate_v4(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    // v1／v2 已经在 migrate_v3 里备份过同一份原库；只备份一次。
    if version >= 3 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("lut_migrate_begin"))?;
    tx.execute_batch(LUT_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("lut_migrate_schema"))?;
    tx.pragma_update(None, "user_version", 4)
        .map_err(|_| ArchiveError::Init("lut_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("lut_migrate_commit"))
}

/// 旧库 → v3：先 `VACUUM INTO` 一致性备份（包含已提交的 WAL），校验可读回后才在
/// 单一 `BEGIN IMMEDIATE` 内改结构、映射方案与推进版本。失败时原库保持旧版本。
pub(crate) fn migrate_v3(
    conn: &mut Connection,
    data_dir: &Path,
    version: i32,
) -> Result<(), ArchiveError> {
    let backup = consistent_backup(conn, data_dir, version)?;
    verify_backup(&backup, version)?;
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("variant_migrate_begin"))?;
    if version == PRESET_MIGRATION_FROM {
        tx.execute_batch(PRESET_SCHEMA_SQL)
            .map_err(|_| ArchiveError::Init("variant_migrate_preset"))?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS photo_source (
             source_id INTEGER PRIMARY KEY AUTOINCREMENT,
             source_path BLOB NOT NULL,
             source_sha256 TEXT NOT NULL COLLATE NOCASE,
             current_variant_id TEXT NOT NULL,
             UNIQUE (source_path, source_sha256)
         );
         DROP INDEX IF EXISTS photo_edit_source;",
    )
    .map_err(|_| ArchiveError::Init("variant_migrate_columns"))?;
    for (column, definition) in [
        ("source_id", "INTEGER NOT NULL DEFAULT 0"),
        ("variant_id", "TEXT NOT NULL DEFAULT ''"),
        ("variant_name", "TEXT NOT NULL DEFAULT ''"),
        ("revision_token", "TEXT NOT NULL DEFAULT ''"),
    ] {
        add_column_if_missing(&tx, column, definition)?;
    }

    let old: Vec<(i64, Vec<u8>, String, String)> = tx
        .prepare("SELECT photo_id, source_path, source_sha256, variant_id FROM photo_edit ORDER BY photo_id")
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                })
                .map(|rows| rows.filter_map(Result::ok).collect())
        })
        .map_err(|_| ArchiveError::Init("variant_migrate_rows"))?;
    for (photo_id, path, sha, stored_variant) in old {
        let variant_id = if stored_variant.is_empty() {
            format!("legacy-{photo_id}")
        } else {
            stored_variant
        };
        let source_id: i64 = tx
            .query_row(
                "SELECT source_id FROM photo_source WHERE source_path = ?1 AND source_sha256 = ?2",
                params![path, sha],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Init("variant_migrate_source_probe"))?
            .unwrap_or_else(|| {
                tx.execute(
                    "INSERT INTO photo_source (source_path, source_sha256, current_variant_id)
                     VALUES (?1, ?2, ?3)",
                    params![path, sha, variant_id],
                )
                .map(|_| ())
                .ok();
                tx.last_insert_rowid()
            });
        tx.execute(
            "UPDATE photo_edit
                SET source_id = ?2,
                    variant_id = CASE WHEN variant_id = '' THEN ?3 ELSE variant_id END,
                    variant_name = CASE WHEN variant_name = '' THEN ?4 ELSE variant_name END,
                    revision_token = CASE WHEN revision_token = '' THEN ?5 ELSE revision_token END
              WHERE photo_id = ?1",
            params![
                photo_id,
                source_id,
                variant_id,
                DEFAULT_VARIANT_NAME,
                format!("legacy-{photo_id}-{version}")
            ],
        )
        .map_err(|_| ArchiveError::Init("variant_migrate_map"))?;
    }
    tx.execute_batch(
        "CREATE UNIQUE INDEX IF NOT EXISTS photo_edit_variant
             ON photo_edit (variant_id);
         CREATE UNIQUE INDEX IF NOT EXISTS photo_edit_source_variant
             ON photo_edit (source_path, source_sha256, variant_name);
         CREATE INDEX IF NOT EXISTS photo_edit_source
             ON photo_edit (source_path, source_sha256);",
    )
    .map_err(|_| ArchiveError::Init("variant_migrate_index"))?;
    tx.pragma_update(None, "user_version", 3)
        .map_err(|_| ArchiveError::Init("variant_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("variant_migrate_commit"))
}

fn consistent_backup(
    conn: &Connection,
    data_dir: &Path,
    version: i32,
) -> Result<PathBuf, ArchiveError> {
    let dir = data_dir.join("archive-backups");
    std::fs::create_dir_all(&dir).map_err(|_| ArchiveError::Unavailable("backup_dir"))?;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let path = dir.join(format!("pre-v3-{version}-{stamp}-{}.sqlite3", new_id("b")));
    let quoted = path.to_string_lossy().replace('\'', "''");
    conn.execute_batch(&format!("VACUUM INTO '{quoted}'"))
        .map_err(|_| ArchiveError::Init("migration_backup"))?;
    Ok(path)
}

fn add_column_if_missing(
    tx: &rusqlite::Transaction<'_>,
    column: &str,
    definition: &str,
) -> Result<(), ArchiveError> {
    let mut statement = tx
        .prepare("PRAGMA table_info(photo_edit)")
        .map_err(|_| ArchiveError::Init("variant_column_probe"))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|_| ArchiveError::Init("variant_column_probe_rows"))?;
    let exists = rows.filter_map(Result::ok).any(|name| name == column);
    drop(statement);
    if !exists {
        tx.execute(
            &format!("ALTER TABLE photo_edit ADD COLUMN {column} {definition}"),
            [],
        )
        .map_err(|_| ArchiveError::Init("variant_migrate_column"))?;
    }
    Ok(())
}

fn verify_backup(path: &Path, version: i32) -> Result<(), ArchiveError> {
    let conn = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| ArchiveError::Init("backup_unreadable"))?;
    let found: i32 = conn
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .map_err(|_| ArchiveError::Init("backup_version"))?;
    if found != version {
        return Err(ArchiveError::Init("backup_version_mismatch"));
    }
    let _: i64 = conn
        .query_row("SELECT COUNT(*) FROM photo_edit", [], |row| row.get(0))
        .map_err(|_| ArchiveError::Init("backup_rows"))?;
    Ok(())
}

impl Archive {
    /// 按原片当前指针查档；没有指针但存在旧行（测试夹具／迁移前快照）时回退到旧默认行。
    pub fn lookup_variant(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        kind: SourceKind,
        extent: (u32, u32),
        isolate: bool,
    ) -> Result<Lookup, ArchiveError> {
        let row = {
            let conn = self.connection()?;
            read_row(&conn, binding, variant_id)?
        };
        let Some(row) = row else {
            return self.source_changed_or_clean(binding);
        };
        let reject = |reason| {
            if isolate {
                Lookup::Incompatible(reason)
            } else {
                self.seal(reason)
            }
        };
        Ok(interpret_record_variant(
            row.photo_id,
            row.revision,
            row.document_schema,
            &row.image_versions,
            &row.document,
            &row.variant_id,
            &row.variant_name,
            &row.revision_token,
            kind,
            extent,
            &reject,
        ))
    }

    /// 按成功回执携带的行号及原片绑定核实方案，不采用当前方案指针。
    pub(crate) fn variant_id_for_saved_row(
        &self,
        binding: &SourceBinding,
        photo_id: i64,
    ) -> Result<Option<String>, ArchiveError> {
        self.connection()?
            .query_row(
                "SELECT variant_id FROM photo_edit WHERE photo_id = ?1 AND source_path = ?2 AND source_sha256 = ?3",
                params![photo_id, binding.path_bytes(), binding.sha256],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("saved_variant_lookup"))
    }

    /// 一张原片下的方案目录；无档返回空，不写库。
    pub fn list_variants(
        &self,
        binding: &SourceBinding,
    ) -> Result<Vec<VariantEntry>, ArchiveError> {
        let conn = self.connection()?;
        let current: Option<String> = conn
            .query_row(
                "SELECT current_variant_id FROM photo_source
                  WHERE source_path = ?1 AND source_sha256 = ?2",
                params![binding.path_bytes(), binding.sha256],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("variant_pointer"))?;
        let rows: Vec<(String, String, i64, String)> = conn
            .prepare(
                "SELECT variant_id, variant_name, revision, revision_token FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 ORDER BY photo_id ASC",
            )
            .and_then(|mut statement| {
                statement
                    .query_map(params![binding.path_bytes(), binding.sha256], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
                    })
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .map_err(|_| ArchiveError::Write("variant_list"))?;
        Ok(rows
            .into_iter()
            .map(
                |(variant_id, name, revision, revision_token)| VariantEntry {
                    current: current.as_deref() == Some(variant_id.as_str()),
                    variant_id,
                    name,
                    revision: u64::try_from(revision).unwrap_or(u64::MAX),
                    revision_token,
                },
            )
            .collect())
    }

    /// 从当前确认修订另存命名方案，并把当前指针一并提交。失败不留新行。
    pub fn create_variant(
        &self,
        binding: &SourceBinding,
        name: &str,
        kind: SourceKind,
        extent: (u32, u32),
    ) -> Result<VariantEntry, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        let name = normalize_preset_name(name).ok_or(ArchiveError::PresetName)?;
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("variant_create_begin"))?;
        let row = read_row_in_transaction(&tx, binding, None)?.ok_or(ArchiveError::Rejected)?;
        let duplicate: Option<i64> = tx
            .query_row(
                "SELECT photo_id FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_name = ?3",
                params![binding.path_bytes(), binding.sha256, name],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("variant_name_probe"))?;
        if duplicate.is_some() {
            drop(tx);
            return Err(ArchiveError::PresetDuplicate);
        }
        // 先按当前行原本的解释核对，坏档不借另存洗白。
        if !matches!(
            interpret_record(
                row.photo_id,
                row.revision,
                row.document_schema,
                &row.image_versions,
                &row.document,
                kind,
                extent,
                &|_| Lookup::Incompatible(IncompatibleReason::CorruptDocument),
            ),
            Lookup::Matched(_)
        ) {
            drop(tx);
            return Err(ArchiveError::Write("variant_source_incompatible"));
        }
        let variant_id = new_id("v");
        let token = new_id("r");
        tx.execute(
            "INSERT INTO photo_edit (
                 source_id, source_path, source_sha256, variant_id, variant_name,
                 revision, revision_token, document_schema, image_versions, document, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8, ?9, ?10)",
            params![
                row.source_id,
                binding.path_bytes(),
                binding.sha256,
                variant_id,
                name,
                token,
                row.document_schema,
                row.image_versions,
                row.document,
                now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("variant_insert"))?;
        tx.execute(
            "UPDATE photo_source SET current_variant_id = ?1
              WHERE source_path = ?2 AND source_sha256 = ?3",
            params![variant_id, binding.path_bytes(), binding.sha256],
        )
        .map_err(|_| ArchiveError::Write("variant_pointer_update"))?;
        if let Some(barrier) = &self.barrier {
            barrier
                .wait_inside_transaction()
                .map_err(|_| ArchiveError::Write("variant_barrier"))?;
        }
        tx.commit()
            .map_err(|_| ArchiveError::Write("variant_commit"))?;
        if let Some(barrier) = &self.barrier {
            barrier.signal_committed()?;
        }
        Ok(VariantEntry {
            variant_id,
            name: name.to_string(),
            revision: 1,
            revision_token: token,
            current: true,
        })
    }

    /// 切换当前方案：先核对目标方案可按原解释读回，再在同一事务里只改指针。
    pub fn switch_variant(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        kind: SourceKind,
        extent: (u32, u32),
    ) -> Result<StoredRecord, ArchiveError> {
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("variant_switch_begin"))?;
        let row = read_row_in_transaction(&tx, binding, Some(variant_id))?
            .ok_or(ArchiveError::Rejected)?;
        // 切换必须带回这一行的方案身份；只用无身份解释器会让会话里的
        // variant_id/revision_token 变空，UI 靠存档指针看似正确，导出却被判陈旧。
        let record = interpret_record_variant(
            row.photo_id,
            row.revision,
            row.document_schema,
            &row.image_versions,
            &row.document,
            &row.variant_id,
            &row.variant_name,
            &row.revision_token,
            kind,
            extent,
            &|_| Lookup::Incompatible(IncompatibleReason::CorruptDocument),
        );
        let Lookup::Matched(record) = record else {
            return Err(ArchiveError::Write("variant_switch_incompatible"));
        };
        tx.execute(
            "UPDATE photo_source SET current_variant_id = ?1
              WHERE source_path = ?2 AND source_sha256 = ?3",
            params![variant_id, binding.path_bytes(), binding.sha256],
        )
        .map_err(|_| ArchiveError::Write("variant_switch_pointer"))?;
        tx.commit()
            .map_err(|_| ArchiveError::Write("variant_switch_commit"))?;
        Ok(record)
    }

    /// 向指定方案写入一版确认修订：修订严格较新才更新，并在同一次提交里换新修订标识。
    pub fn save_variant(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 {
            return Err(ArchiveError::Rejected);
        }
        if !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("document_version"));
        }
        let json = document
            .to_json()
            .map_err(|_| ArchiveError::Write("encode_document"))?;
        let versions_text =
            serde_json::to_string(versions).map_err(|_| ArchiveError::Write("encode_versions"))?;
        let revision_i64 = i64::try_from(revision).map_err(|_| ArchiveError::Write("revision"))?;
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("begin"))?;
        ensure_source(&tx, binding)?;
        let existing: Option<(i64, i64, String)> = match variant_id {
            Some(id) if !id.is_empty() => tx
                .query_row(
                    "SELECT photo_id, revision, variant_id FROM photo_edit
                      WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
                    params![binding.path_bytes(), binding.sha256, id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("select_variant"))?,
            _ => tx
                .query_row(
                    "SELECT photo_id, revision, variant_id FROM photo_edit
                      WHERE source_path = ?1 AND source_sha256 = ?2
                      ORDER BY (variant_id = '') DESC, revision DESC LIMIT 1",
                    params![binding.path_bytes(), binding.sha256],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("select_default_variant"))?,
        };
        let (photo_id, resolved_id) = match existing {
            Some((photo_id, stored, id)) => {
                if stored >= revision_i64 {
                    drop(tx);
                    return Err(ArchiveError::Rejected);
                }
                (photo_id, id)
            }
            None => (
                0,
                variant_id
                    .filter(|id| !id.is_empty())
                    .unwrap_or("")
                    .to_string(),
            ),
        };
        let token = new_id("r");
        let photo_id = if photo_id == 0 {
            let id = if resolved_id.is_empty() {
                new_id("v")
            } else {
                resolved_id
            };
            tx.execute(
                "INSERT INTO photo_edit (
                     source_id, source_path, source_sha256, variant_id, variant_name,
                     revision, revision_token, document_schema, image_versions, document, updated_at
                 ) SELECT source_id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11
                     FROM photo_source
                  WHERE source_path = ?2 AND source_sha256 = ?3",
                params![
                    0_i64,
                    binding.path_bytes(),
                    binding.sha256,
                    id,
                    DEFAULT_VARIANT_NAME,
                    revision_i64,
                    token,
                    document.schema,
                    versions_text,
                    json,
                    now_seconds(),
                ],
            )
            .map_err(|_| ArchiveError::Write("insert"))?;
            tx.execute(
                "UPDATE photo_source SET current_variant_id = ?1
                  WHERE source_path = ?2 AND source_sha256 = ?3
                    AND current_variant_id = ''",
                params![id, binding.path_bytes(), binding.sha256],
            )
            .map_err(|_| ArchiveError::Write("variant_pointer_init"))?;
            tx.last_insert_rowid()
        } else {
            tx.execute(
                "UPDATE photo_edit
                    SET revision = ?2, revision_token = ?3, document = ?4,
                        document_schema = ?5, image_versions = ?6, updated_at = ?7
                  WHERE photo_id = ?1",
                params![
                    photo_id,
                    revision_i64,
                    token,
                    json,
                    document.schema,
                    versions_text,
                    now_seconds(),
                ],
            )
            .map_err(|_| ArchiveError::Write("update"))?;
            photo_id
        };
        commit_barrier(tx, self)?;
        Ok(VariantSave {
            photo_id,
            revision,
            revision_token: token,
        })
    }

    /// 按展示过的原修订条件写入指定方案；不刷新期望，不覆盖并发修订。
    pub fn save_exact_variant(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("sync_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("sync_begin"))?;
        match save_exact_variant_in(
            &tx, binding, variant_id, expected, revision, document, versions,
        ) {
            Ok(saved) => {
                commit_barrier(tx, self)?;
                Ok(saved)
            }
            Err(error) => Err(error),
        }
    }

    /// UI03 T04：同步只读预查——同一只读事务里取当前指针与该原片下全部方案表头，
    /// 不读正文、不写库。坏行、空/歧义指针、已知失配保留为不可用原因，不静默剔除。
    pub fn variant_headers_snapshot(
        &self,
        binding: &SourceBinding,
    ) -> Result<VariantHeaderSnapshot, ArchiveError> {
        let conn = self.connection()?;
        let tx = conn
            .unchecked_transaction()
            .map_err(|_| ArchiveError::Write("header_snapshot_begin"))?;
        let pointer: Option<(String, String)> = tx
            .query_row(
                "SELECT source_sha256, current_variant_id FROM photo_source
                  WHERE source_path = ?1",
                params![binding.path_bytes()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("header_snapshot_pointer"))?;
        let mut statement = tx
            .prepare(
                "SELECT variant_id, variant_name, revision, revision_token FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 ORDER BY photo_id ASC",
            )
            .map_err(|_| ArchiveError::Write("header_snapshot_prepare"))?;
        let collected = statement
            .query_map(params![binding.path_bytes(), binding.sha256], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })
            .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
            .map_err(|_| ArchiveError::Write("header_snapshot_row"))?;
        drop(statement);
        tx.commit()
            .map_err(|_| ArchiveError::Write("header_snapshot_end"))?;
        let mut variants = Vec::with_capacity(collected.len());
        let mut unavailable = None;
        for (id, name, revision, token) in collected {
            if token.is_empty() || revision < 0 {
                unavailable = Some("archive.token_missing");
                continue;
            }
            variants.push(VariantEntry {
                current: pointer
                    .as_ref()
                    .is_some_and(|(sha, current)| *sha == binding.sha256 && current == &id),
                variant_id: id,
                name,
                revision: u64::try_from(revision).unwrap_or(u64::MAX),
                revision_token: token,
            });
        }
        let status = match pointer {
            None => {
                if variants.is_empty() {
                    HeaderStatus::NoRecord
                } else {
                    unavailable = Some("archive.pointer_missing");
                    HeaderStatus::Unavailable
                }
            }
            Some((sha, _)) if sha != binding.sha256 => {
                unavailable = Some("source.changed");
                HeaderStatus::Unavailable
            }
            Some((_, current)) if current.is_empty() && !variants.is_empty() => {
                unavailable = Some("archive.variant_missing");
                HeaderStatus::Unavailable
            }
            Some(_) => {
                if unavailable.is_some() {
                    HeaderStatus::Unavailable
                } else {
                    HeaderStatus::Ready
                }
            }
        };
        Ok(VariantHeaderSnapshot {
            status,
            variants,
            reason: unavailable,
        })
    }

    /// 指定方案的当前修订标识；无档返回 `None`。
    pub fn variant_revision_token(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
    ) -> Result<Option<String>, ArchiveError> {
        let conn = self.connection()?;
        let row = read_row(&conn, binding, variant_id)?;
        Ok(row.map(|row| row.revision_token))
    }

    /// UI03 R02：按确切方案头写一行——修订数字与不可复用标识必须同时匹配，
    /// 更新后取回同一方案行，不借实时指针或别的方案补值。
    #[allow(clippy::too_many_arguments)]
    pub fn save_exact_variant_checked(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        old_revision: u64,
        old_token: &str,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0
            || old_revision == 0
            || variant_id.is_empty()
            || !versions.accepts_document_schema(document.schema)
        {
            return Err(ArchiveError::Write("sync_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("sync_begin"))?;
        match save_exact_variant_checked_in(
            &tx,
            binding,
            variant_id,
            old_revision,
            old_token,
            revision,
            document,
            versions,
        ) {
            Ok(saved) => {
                commit_barrier(tx, self)?;
                Ok(saved)
            }
            Err(error) => Err(error),
        }
    }

    /// UI03 R03：已确认无档时的原子首存——同事务排除后来建档／歧义，插入首个默认方案
    /// 并建立唯一初始指针。已有目标指针不变；恰好无变化由调用方在准备阶段短路。
    pub fn save_variant_no_record(
        &self,
        binding: &SourceBinding,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("sync_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("sync_begin"))?;
        match save_variant_no_record_in(&tx, binding, revision, document, versions) {
            Ok(saved) => {
                commit_barrier(tx, self)?;
                Ok(saved)
            }
            Err(error) => Err(error),
        }
    }
}

/// UI03 R02 的事务体：确切方案头 + 修订 + token 一起作为条件，取回同一行。
#[allow(clippy::too_many_arguments)]
pub(crate) fn save_exact_variant_checked_in(
    tx: &rusqlite::Transaction<'_>,
    binding: &SourceBinding,
    variant_id: &str,
    old_revision: u64,
    old_token: &str,
    revision: u64,
    document: &EditDocument,
    versions: &ImageVersions,
) -> Result<VariantSave, ArchiveError> {
    let json = document
        .to_json()
        .map_err(|_| ArchiveError::Write("sync_encode_document"))?;
    let versions_text =
        serde_json::to_string(versions).map_err(|_| ArchiveError::Write("sync_encode_versions"))?;
    let revision_i64 = i64::try_from(revision).map_err(|_| ArchiveError::Write("sync_revision"))?;
    let old_i64 =
        i64::try_from(old_revision).map_err(|_| ArchiveError::Write("sync_old_revision"))?;
    let token = new_id("r");
    let changed = tx
        .execute(
            "UPDATE photo_edit
                SET revision = ?2, revision_token = ?3, document = ?4,
                    document_schema = ?5, image_versions = ?6, updated_at = ?7
              WHERE source_path = ?1 AND source_sha256 = ?8
                AND variant_id = ?9 AND revision = ?10 AND revision_token = ?11",
            params![
                binding.path_bytes(),
                revision_i64,
                token,
                json,
                document.schema,
                versions_text,
                now_seconds(),
                binding.sha256,
                variant_id,
                old_i64,
                old_token,
            ],
        )
        .map_err(|_| ArchiveError::Write("sync_update_checked"))?;
    if changed != 1 {
        return Err(ArchiveError::Rejected);
    }
    let count: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM photo_edit
              WHERE source_path = ?1 AND source_sha256 = ?2
                AND variant_id = ?3 AND revision = ?4 AND revision_token = ?5",
            params![
                binding.path_bytes(),
                binding.sha256,
                variant_id,
                revision_i64,
                token,
            ],
            |row| row.get(0),
        )
        .map_err(|_| ArchiveError::Write("sync_updated_row_checked"))?;
    if count != 1 {
        return Err(ArchiveError::Rejected);
    }
    let photo_id: i64 = tx
        .query_row(
            "SELECT photo_id FROM photo_edit
              WHERE source_path = ?1 AND source_sha256 = ?2
                AND variant_id = ?3 AND revision = ?4 AND revision_token = ?5",
            params![
                binding.path_bytes(),
                binding.sha256,
                variant_id,
                revision_i64,
                token,
            ],
            |row| row.get(0),
        )
        .map_err(|_| ArchiveError::Write("sync_updated_id_checked"))?;
    Ok(VariantSave {
        photo_id,
        revision,
        revision_token: token,
    })
}

/// UI03 R03 的事务体：两表均无记录才首存默认方案并设唯一初始指针。
pub(crate) fn save_variant_no_record_in(
    tx: &rusqlite::Transaction<'_>,
    binding: &SourceBinding,
    revision: u64,
    document: &EditDocument,
    versions: &ImageVersions,
) -> Result<VariantSave, ArchiveError> {
    let others: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM (
                 SELECT 1 FROM photo_edit WHERE source_path = ?1
                 UNION SELECT 1 FROM photo_source WHERE source_path = ?1
             )",
            params![binding.path_bytes()],
            |row| row.get(0),
        )
        .map_err(|_| ArchiveError::Write("sync_norecord_probe"))?;
    if others != 0 {
        return Err(ArchiveError::Rejected);
    }
    let json = document
        .to_json()
        .map_err(|_| ArchiveError::Write("sync_encode_document"))?;
    let versions_text =
        serde_json::to_string(versions).map_err(|_| ArchiveError::Write("sync_encode_versions"))?;
    let revision_i64 = i64::try_from(revision).map_err(|_| ArchiveError::Write("sync_revision"))?;
    let token = new_id("r");
    let variant_id = new_id("v");
    ensure_source(tx, binding)?;
    tx.execute(
        "INSERT INTO photo_edit (
                 source_id, source_path, source_sha256, variant_id, variant_name,
                 revision, revision_token, document_schema, image_versions, document, updated_at
             ) SELECT source_id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11
                 FROM photo_source
              WHERE source_path = ?2 AND source_sha256 = ?3",
        params![
            0_i64,
            binding.path_bytes(),
            binding.sha256,
            variant_id,
            DEFAULT_VARIANT_NAME,
            revision_i64,
            token,
            document.schema,
            versions_text,
            json,
            now_seconds(),
        ],
    )
    .map_err(|_| ArchiveError::Write("sync_norecord_insert"))?;
    let pointer_changed = tx
        .execute(
            "UPDATE photo_source SET current_variant_id = ?1
              WHERE source_path = ?2 AND source_sha256 = ?3 AND current_variant_id = ''",
            params![variant_id, binding.path_bytes(), binding.sha256],
        )
        .map_err(|_| ArchiveError::Write("sync_norecord_pointer"))?;
    if pointer_changed != 1 {
        return Err(ArchiveError::Rejected);
    }
    Ok(VariantSave {
        photo_id: tx.last_insert_rowid(),
        revision,
        revision_token: token,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn save_exact_variant_in(
    tx: &rusqlite::Transaction<'_>,
    binding: &SourceBinding,
    variant_id: Option<&str>,
    expected: Option<u64>,
    revision: u64,
    document: &EditDocument,
    versions: &ImageVersions,
) -> Result<VariantSave, ArchiveError> {
    let json = document
        .to_json()
        .map_err(|_| ArchiveError::Write("sync_encode_document"))?;
    let versions_text =
        serde_json::to_string(versions).map_err(|_| ArchiveError::Write("sync_encode_versions"))?;
    let revision_i64 = i64::try_from(revision).map_err(|_| ArchiveError::Write("sync_revision"))?;
    ensure_source(tx, binding)?;
    let id = variant_id.unwrap_or(LEGACY_VARIANT_ID);
    let token = new_id("r");
    let photo_id = if let Some(old) = expected {
        let old_i64 = i64::try_from(old).map_err(|_| ArchiveError::Write("sync_old_revision"))?;
        let update_sql = if id.is_empty() {
            "UPDATE photo_edit
                    SET revision = ?2, revision_token = ?3, document = ?4,
                        document_schema = ?5, image_versions = ?6, updated_at = ?7
                  WHERE source_path = ?1 AND source_sha256 = ?8 AND revision = ?9"
        } else {
            "UPDATE photo_edit
                    SET revision = ?2, revision_token = ?3, document = ?4,
                        document_schema = ?5, image_versions = ?6, updated_at = ?7
                  WHERE source_path = ?1 AND source_sha256 = ?8
                    AND variant_id = ?9 AND revision = ?10"
        };
        let mut params: Vec<rusqlite::types::Value> = vec![
            rusqlite::types::Value::Blob(binding.path_bytes().to_vec()),
            revision_i64.into(),
            token.clone().into(),
            json.clone().into(),
            document.schema.into(),
            versions_text.clone().into(),
            now_seconds().into(),
            binding.sha256.clone().into(),
        ];
        // 有名方案的 WHERE 是 ?9=variant_id、?10=revision；空 id 走旧行，
        // ?9 直接是 revision。参数顺序必须与两条 SQL 分别对齐。
        if !id.is_empty() {
            params.push(rusqlite::types::Value::Text(id.to_string()));
        }
        params.push(old_i64.into());
        let changed = tx
            .execute(update_sql, rusqlite::params_from_iter(params))
            .map_err(|_| ArchiveError::Write("sync_update"))?;
        if changed != 1 {
            return Err(ArchiveError::Rejected);
        }
        tx.query_row(
            "SELECT photo_id FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND revision = ?3",
            params![binding.path_bytes(), binding.sha256, revision_i64],
            |row| row.get(0),
        )
        .map_err(|_| ArchiveError::Write("sync_updated_id"))?
    } else {
        let clean_sql = if id.is_empty() {
            "SELECT COUNT(*) FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2"
        } else {
            "SELECT COUNT(*) FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3"
        };
        let clean_params = if id.is_empty() {
            params![binding.path_bytes(), binding.sha256]
        } else {
            params![binding.path_bytes(), binding.sha256, id]
        };
        let others: i64 = tx
            .query_row(clean_sql, clean_params, |row| row.get(0))
            .map_err(|_| ArchiveError::Write("sync_clean_probe"))?;
        if others != 0 {
            return Err(ArchiveError::Rejected);
        }
        let id = if id.is_empty() {
            new_id("v")
        } else {
            id.to_string()
        };
        tx.execute(
            "INSERT INTO photo_edit (
                     source_id, source_path, source_sha256, variant_id, variant_name,
                     revision, revision_token, document_schema, image_versions, document, updated_at
                 ) SELECT source_id, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11
                     FROM photo_source
                  WHERE source_path = ?2 AND source_sha256 = ?3",
            params![
                0_i64,
                binding.path_bytes(),
                binding.sha256,
                id,
                DEFAULT_VARIANT_NAME,
                revision_i64,
                token,
                document.schema,
                versions_text,
                json,
                now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("sync_insert"))?;
        tx.last_insert_rowid()
    };
    Ok(VariantSave {
        photo_id,
        revision,
        revision_token: token,
    })
}

impl Archive {
    fn source_changed_or_clean(&self, binding: &SourceBinding) -> Result<Lookup, ArchiveError> {
        let conn = self.connection()?;
        let others: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM (
                     SELECT 1 FROM photo_edit WHERE source_path = ?1
                     UNION SELECT 1 FROM photo_source WHERE source_path = ?1
                 )",
                params![binding.path_bytes()],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("lookup_other"))?;
        Ok(if others > 0 {
            Lookup::SourceChanged {
                other_revisions: u64::try_from(others).unwrap_or(u64::MAX),
            }
        } else {
            Lookup::Clean
        })
    }
}

fn ensure_source(
    tx: &rusqlite::Transaction<'_>,
    binding: &SourceBinding,
) -> Result<(), ArchiveError> {
    let exists: Option<i64> = tx
        .query_row(
            "SELECT source_id FROM photo_source WHERE source_path = ?1 AND source_sha256 = ?2",
            params![binding.path_bytes(), binding.sha256],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("source_probe"))?;
    if exists.is_none() {
        tx.execute(
            "INSERT INTO photo_source (source_path, source_sha256, current_variant_id)
             VALUES (?1, ?2, '')",
            params![binding.path_bytes(), binding.sha256],
        )
        .map_err(|_| ArchiveError::Write("source_insert"))?;
    }
    Ok(())
}

pub(crate) fn commit_barrier(
    tx: rusqlite::Transaction<'_>,
    archive: &Archive,
) -> Result<(), ArchiveError> {
    if let Some(barrier) = &archive.barrier {
        barrier
            .wait_inside_transaction()
            .map_err(|_| ArchiveError::Write("barrier"))?;
    }
    tx.commit().map_err(|_| ArchiveError::Write("commit"))?;
    if let Some(barrier) = &archive.barrier {
        barrier.signal_committed()?;
    }
    Ok(())
}

fn read_row(
    conn: &Connection,
    binding: &SourceBinding,
    variant_id: Option<&str>,
) -> Result<Option<RawVariantRow>, ArchiveError> {
    let pointer: Option<String> = conn
        .query_row(
            "SELECT current_variant_id FROM photo_source
              WHERE source_path = ?1 AND source_sha256 = ?2",
            params![binding.path_bytes(), binding.sha256],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("pointer_probe"))?;
    let explicit_legacy = variant_id == Some("");
    let wanted = variant_id
        .map(str::to_string)
        .or(pointer)
        .filter(|id| !id.is_empty())
        .or_else(|| {
            if explicit_legacy {
                None
            } else {
                sole_variant_id(conn, binding).ok().flatten()
            }
        });
    match wanted {
        Some(id) => query_variant_row(conn, binding, Some(&id)),
        None => query_legacy_row(conn, binding),
    }
}

/// 首图/旧档可能没有 `photo_source` 指针；只有唯一方案时才可安全回退到它。
fn sole_variant_id(
    conn: &rusqlite::Connection,
    binding: &SourceBinding,
) -> Result<Option<String>, ArchiveError> {
    let ids: Vec<String> = conn
        .prepare(
            "SELECT variant_id FROM photo_edit
              WHERE source_path = ?1 AND source_sha256 = ?2",
        )
        .and_then(|mut statement| {
            statement
                .query_map(params![binding.path_bytes(), binding.sha256], |row| {
                    row.get(0)
                })
                .map(|rows| rows.filter_map(Result::ok).collect())
        })
        .map_err(|_| ArchiveError::Write("variant_sole_probe"))?;
    Ok((ids.len() == 1).then(|| ids[0].clone()))
}

fn read_row_in_transaction(
    tx: &rusqlite::Transaction<'_>,
    binding: &SourceBinding,
    variant_id: Option<&str>,
) -> Result<Option<RawVariantRow>, ArchiveError> {
    let pointer: Option<String> = tx
        .query_row(
            "SELECT current_variant_id FROM photo_source
              WHERE source_path = ?1 AND source_sha256 = ?2",
            params![binding.path_bytes(), binding.sha256],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("pointer_probe"))?;
    let explicit_legacy = variant_id == Some("");
    let wanted = variant_id
        .map(str::to_string)
        .or(pointer)
        .filter(|id| !id.is_empty())
        .or_else(|| {
            if explicit_legacy {
                None
            } else {
                sole_variant_id(tx, binding).ok().flatten()
            }
        });
    match wanted {
        Some(id) => query_variant_row_in(tx, binding, Some(&id)),
        None => query_legacy_row_in(tx, binding),
    }
}

const ROW_SQL: &str = "SELECT photo_id, revision, document_schema, image_versions, document,
                              variant_id, variant_name, revision_token, source_id
                         FROM photo_edit";

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawVariantRow> {
    Ok(RawVariantRow {
        photo_id: row.get(0)?,
        revision: row.get(1)?,
        document_schema: row.get(2)?,
        image_versions: row.get(3)?,
        document: row.get(4)?,
        variant_id: row.get(5)?,
        variant_name: row.get(6)?,
        revision_token: row.get(7)?,
        source_id: row.get(8)?,
    })
}

fn query_variant_row(
    conn: &Connection,
    binding: &SourceBinding,
    variant_id: Option<&str>,
) -> Result<Option<RawVariantRow>, ArchiveError> {
    let Some(id) = variant_id else {
        return Ok(None);
    };
    let mut statement = conn
        .prepare(
            &(ROW_SQL.to_string()
                + " WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3"),
        )
        .map_err(|_| ArchiveError::Write("variant_row_prepare"))?;
    let mut found = statement
        .query_map(params![binding.path_bytes(), binding.sha256, id], map_row)
        .map_err(|_| ArchiveError::Write("variant_row_query"))?;
    Ok(found.find_map(Result::ok))
}

fn query_variant_row_in(
    tx: &rusqlite::Transaction<'_>,
    binding: &SourceBinding,
    variant_id: Option<&str>,
) -> Result<Option<RawVariantRow>, ArchiveError> {
    let Some(id) = variant_id else {
        return Ok(None);
    };
    let mut statement = tx
        .prepare(
            &(ROW_SQL.to_string()
                + " WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3"),
        )
        .map_err(|_| ArchiveError::Write("variant_row_prepare"))?;
    let mut found = statement
        .query_map(params![binding.path_bytes(), binding.sha256, id], map_row)
        .map_err(|_| ArchiveError::Write("variant_row_query"))?;
    Ok(found.find_map(Result::ok))
}

fn query_legacy_row(
    conn: &Connection,
    binding: &SourceBinding,
) -> Result<Option<RawVariantRow>, ArchiveError> {
    let mut statement = conn
        .prepare(
            &(ROW_SQL.to_string()
                + " WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ''"),
        )
        .map_err(|_| ArchiveError::Write("legacy_row_prepare"))?;
    let mut found = statement
        .query_map(params![binding.path_bytes(), binding.sha256], map_row)
        .map_err(|_| ArchiveError::Write("legacy_row_query"))?;
    Ok(found.find_map(Result::ok))
}

fn query_legacy_row_in(
    tx: &rusqlite::Transaction<'_>,
    binding: &SourceBinding,
) -> Result<Option<RawVariantRow>, ArchiveError> {
    let mut statement = tx
        .prepare(
            &(ROW_SQL.to_string()
                + " WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ''"),
        )
        .map_err(|_| ArchiveError::Write("legacy_row_prepare"))?;
    let mut found = statement
        .query_map(params![binding.path_bytes(), binding.sha256], map_row)
        .map_err(|_| ArchiveError::Write("legacy_row_query"))?;
    Ok(found.find_map(Result::ok))
}

#[cfg(test)]
mod tests;
