//! C26 · 旧档识别、备份验证与版本步进。
//! 只负责建表与迁移；方案、修订和 token 的条件写仍由 variants 的事务所有者完成。
use super::{
    ARCHIVE_USER_VERSION, ArchiveError, Connection, DEFAULT_VARIANT_NAME, LUT_SCHEMA_SQL,
    MAKEUP_SCHEMA_SQL, OptionalExtension, PERSON_SCHEMA_SQL, PRESET_MIGRATION_FROM,
    PRESET_SCHEMA_SQL, Path, PathBuf, SKIN_SCHEMA_SQL, SystemTime, UNIX_EPOCH, WARP_SCHEMA_SQL,
    new_id, params,
};
use crate::archive::selective_store::SELECTIVE_RESTORE_SCHEMA_SQL;
use crate::archive::{
    AUTO_SCHEMA_SQL, BATCH_OPS_SCHEMA_SQL, CURATION_SCHEMA_SQL, DEPTH_SCHEMA_SQL,
    GENERATIVE_SCHEMA_SQL, HISTORY_SCHEMA_SQL, LAYOUT_SCHEMA_SQL, PAIRING_SCHEMA_SQL,
    PROJECT_SCHEMA_SQL, QUEUE_MIGRATION_SCHEMA_SQL, RANGE_SCHEMA_SQL, RESOURCE_META_SCHEMA_SQL,
    STYLE_META_SCHEMA_SQL,
};
use lumicraft_core::DOCUMENT_SCHEMA_VERSION;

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
    if version != 0 && !(1..=ARCHIVE_USER_VERSION).contains(&version) {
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
    conn.execute_batch(AUTO_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_auto_mask"))?;
    conn.execute_batch(DEPTH_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_depth_object"))?;
    conn.execute_batch(PROJECT_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_project"))?;
    conn.execute_batch(HISTORY_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_history"))?;
    conn.execute_batch(PAIRING_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_pairing"))?;
    conn.execute_batch(CURATION_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_curation"))?;
    conn.execute_batch(STYLE_META_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_style_meta"))?;
    conn.execute_batch(RESOURCE_META_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_resource_meta"))?;
    conn.execute_batch(BATCH_OPS_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_batch_ops"))?;
    conn.execute_batch(RANGE_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_range_object"))?;
    conn.execute_batch(LAYOUT_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_layout"))?;
    conn.execute_batch(GENERATIVE_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_generative"))?;
    conn.execute_batch(QUEUE_MIGRATION_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_queue_migration"))?;
    conn.execute_batch(SELECTIVE_RESTORE_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("create_selective_store"))?;
    crate::archive::selective_store::ensure_instance(conn)?;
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
    if version < 10 {
        migrate_v10(conn, data_dir, version)?;
    }
    if version < 12 {
        migrate_v11(conn, data_dir, version)?;
    }
    if version < 12 {
        migrate_v12(conn, data_dir, version)?;
    }
    if version < 13 {
        migrate_v12_to_v13(conn, data_dir, version)?;
    }
    if version < 15 {
        migrate_v14_to_v15(conn, data_dir, version)?;
    }
    if version < 16 {
        migrate_v15_to_v16(conn, data_dir, version)?;
    }
    if version < 17 {
        migrate_v16_to_v17(conn, data_dir, version)?;
    }
    if version < 18 {
        migrate_v17_to_v18(conn, data_dir, version)?;
    }
    // V3-09：升级路径幂等补齐风格目录元数据表，使迁移候选通过备份结构校验。
    conn.execute_batch(STYLE_META_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("migrate_style_meta"))?;
    // V4-21：升级路径幂等补齐资源隐藏状态与具名水印表。
    conn.execute_batch(RESOURCE_META_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("migrate_resource_meta"))?;
    // V3-10：升级路径幂等补齐同步撤销与导出队列表。
    conn.execute_batch(BATCH_OPS_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("migrate_batch_ops"))?;
    // V3-11：升级路径幂等补齐固定范围对象表。
    conn.execute_batch(RANGE_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("migrate_range_object"))?;
    // V3-23：升级路径幂等补齐排版作品／模板／历史表。
    conn.execute_batch(LAYOUT_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("migrate_layout"))?;
    Ok(())
}

/// v12 → v13：加普通文件标记／撤回与命名组图表，幂等不改写任何既有对象。
/// 原库本身是 v12 时持锁先做一致备份并读回校验；更早库已由前序链备份。
fn migrate_v12_to_v13(
    conn: &mut Connection,
    data_dir: &Path,
    version: i32,
) -> Result<(), ArchiveError> {
    if version >= 12 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("curation_migrate_begin"))?;
    tx.execute_batch(CURATION_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("curation_migrate_schema"))?;
    tx.pragma_update(None, "user_version", 13)
        .map_err(|_| ArchiveError::Init("curation_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("curation_migrate_commit"))
}

/// v16 → v17：V4-09 给 `photo_set` 加预览模式（旧组缺省既有分页）、给
/// `photo_set_member` 加可缺省的预览取景中心（旧成员为居中）。原库本身是 v16 时先做
/// 一致备份并读回校验；更早库已由前序链备份。
fn migrate_v16_to_v17(
    conn: &mut Connection,
    data_dir: &Path,
    version: i32,
) -> Result<(), ArchiveError> {
    if version >= 16 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("photo_set_preview_begin"))?;
    // 从更早版本沿迁移链上来时，v13 建表已使用当前结构，列可能已经存在；逐列核对后再补齐。
    let has_column = |table: &str, column: &str| -> Result<bool, ArchiveError> {
        let mut statement = tx
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|_| ArchiveError::Init("photo_set_preview_probe"))?;
        let rows = statement
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|_| ArchiveError::Init("photo_set_preview_probe"))?;
        for name in rows {
            if name.map_err(|_| ArchiveError::Init("photo_set_preview_probe"))? == column {
                return Ok(true);
            }
        }
        Ok(false)
    };
    if !has_column("photo_set", "preview_mode")? {
        tx.execute(
            "ALTER TABLE photo_set ADD COLUMN preview_mode TEXT NOT NULL DEFAULT 'pages'",
            [],
        )
        .map_err(|_| ArchiveError::Init("photo_set_preview_schema"))?;
    }
    if !has_column("photo_set_member", "preview_cx")? {
        tx.execute(
            "ALTER TABLE photo_set_member ADD COLUMN preview_cx REAL",
            [],
        )
        .map_err(|_| ArchiveError::Init("photo_set_preview_schema"))?;
    }
    if !has_column("photo_set_member", "preview_cy")? {
        tx.execute(
            "ALTER TABLE photo_set_member ADD COLUMN preview_cy REAL",
            [],
        )
        .map_err(|_| ArchiveError::Init("photo_set_preview_schema"))?;
    }
    tx.pragma_update(None, "user_version", 17)
        .map_err(|_| ArchiveError::Init("photo_set_preview_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("photo_set_preview_commit"))
}

/// v17 → v18：加档库实例代号与选择性恢复回执表，幂等不改写任何既有对象。
/// 原库本身是 v17 时先做一致备份并读回校验；更早库已由前序链备份。
fn migrate_v17_to_v18(
    conn: &mut Connection,
    data_dir: &Path,
    version: i32,
) -> Result<(), ArchiveError> {
    if version >= 17 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("selective_store_begin"))?;
    tx.execute_batch(SELECTIVE_RESTORE_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("selective_store_schema"))?;
    let exists: i64 = tx
        .query_row("SELECT COUNT(*) FROM archive_instance", [], |row| {
            row.get(0)
        })
        .map_err(|_| ArchiveError::Init("selective_store_instance_probe"))?;
    if exists == 0 {
        tx.execute(
            "INSERT INTO archive_instance (id, generation, created_at) VALUES (1, ?1, ?2)",
            params![
                super::new_id("lib-"),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map_or(0, |duration| {
                        i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
                    })
            ],
        )
        .map_err(|_| ArchiveError::Init("selective_store_instance_insert"))?;
    }
    tx.pragma_update(None, "user_version", 18)
        .map_err(|_| ArchiveError::Init("selective_store_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("selective_store_commit"))
}

/// v15 → v16：加恢复身份与队列迁移状态／授权表，幂等不改写任何既有对象。
/// 原库本身是 v15 时先取一致备份并读回校验；更早库已由前序链备份。
fn migrate_v15_to_v16(
    conn: &mut Connection,
    data_dir: &Path,
    version: i32,
) -> Result<(), ArchiveError> {
    if version >= 15 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("queue_migration_begin"))?;
    tx.execute_batch(QUEUE_MIGRATION_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("queue_migration_schema"))?;
    tx.pragma_update(None, "user_version", 16)
        .map_err(|_| ArchiveError::Init("queue_migration_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("queue_migration_commit"))
}

/// v13／v14 → v15：补齐排版表与生成式配置／不可变像素对象表，写终版号。
/// 原库本身是 v12 及以上时先取得一致备份并读回校验；更早库已由前序链备份。
fn migrate_v14_to_v15(
    conn: &mut Connection,
    data_dir: &Path,
    version: i32,
) -> Result<(), ArchiveError> {
    if version >= 12 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("generative_migrate_begin"))?;
    tx.execute_batch(LAYOUT_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("generative_migrate_layout"))?;
    tx.execute_batch(GENERATIVE_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("generative_migrate_schema"))?;
    tx.pragma_update(None, "user_version", 15)
        .map_err(|_| ArchiveError::Init("generative_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("generative_migrate_commit"))
}

/// v8／v9 → v10：主体／天空表、深度表与项目表／索引**在同一事务**补齐后写终版号。
///
/// C27 D1：不单独提交 v9——从实际 v8 直升时若项目 DDL 后失败，重开仍见起始版与原库。
/// 更早的旧库已由前序链备份，这里不再备份；原库本身是 v8／v9 时持锁先做一致备份并读回校验。
fn migrate_v10(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    if version >= 8 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("project_migrate_begin"))?;
    tx.execute_batch(AUTO_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("project_migrate_auto"))?;
    tx.execute_batch(DEPTH_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("project_migrate_depth"))?;
    tx.execute_batch(PROJECT_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("project_migrate_schema"))?;
    tx.pragma_update(None, "user_version", 10)
        .map_err(|_| ArchiveError::Init("project_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("project_migrate_commit"))
}

/// v10 → v11：建历史三表，并为每个已有方案以当前文档建立**唯一起始步骤**，
/// 撤销／重做栈留空，保留原修订、身份、指针与时间。旧步骤不伪造、不重解释像素。
/// 原库本身是 v10 时持锁先做一致备份并读回校验；更早库已由前序链备份。
fn migrate_v11(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    if version >= 10 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("history_migrate_begin"))?;
    tx.execute_batch(HISTORY_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("history_migrate_schema"))?;
    // 每个 photo_edit 行的当前文档即起始步骤 s0；只建实际存在的方案。
    let rows: Vec<(i64, String, i64, i64, String, String)> = tx
        .prepare(
            "SELECT photo_id, variant_id, revision,
                    document_schema, image_versions, document
               FROM photo_edit ORDER BY photo_id",
        )
        .and_then(|mut statement| {
            statement
                .query_map([], |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                        row.get(5)?,
                    ))
                })
                .map(|rows| rows.filter_map(Result::ok).collect())
        })
        .map_err(|_| ArchiveError::Init("history_migrate_rows"))?;
    for (photo_id, variant_id, revision, schema, versions, document) in rows {
        // 只迁移能被当前解释的文档；不认识的版本保留原行，不伪造历史。
        let parsed: serde_json::Value = match serde_json::from_str(&document) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let declared = parsed
            .get("schema")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        if u64::from(DOCUMENT_SCHEMA_VERSION) != declared {
            continue;
        }
        let content_key = parsed
            .get("contentKey")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let now = super::now_seconds();
        tx.execute(
            "INSERT OR IGNORE INTO edit_step (
                 step_id, variant_id, ordinal, revision, document_schema,
                 image_versions, document, content_key, created_at
             ) VALUES ('s0', ?1, 0, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                variant_id,
                revision,
                schema,
                versions,
                document,
                content_key,
                now,
            ],
        )
        .map_err(|_| ArchiveError::Init("history_migrate_step"))?;
        let token: String = tx
            .query_row(
                "SELECT revision_token FROM photo_edit WHERE photo_id = ?1",
                params![photo_id],
                |row| row.get(0),
            )
            .unwrap_or_default();
        tx.execute(
            "INSERT OR IGNORE INTO history_position (
                 variant_id, current_step_id, undo_stack, redo_stack,
                 next_step, revision, revision_token, updated_at
             ) VALUES (?1, 's0', '[]', '[]', 0, ?2, ?3, ?4)",
            params![variant_id, revision, token, now],
        )
        .map_err(|_| ArchiveError::Init("history_migrate_position"))?;
    }
    tx.pragma_update(None, "user_version", 11)
        .map_err(|_| ArchiveError::Init("history_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("history_migrate_commit"))
}

/// v11 → v12：加配对关系／共享标记／解除记录表，幂等不改写任何既有对象。
/// 原库本身是 v11 时持锁先做一致备份并读回校验；更早库已由前序链备份。
fn migrate_v12(conn: &mut Connection, data_dir: &Path, version: i32) -> Result<(), ArchiveError> {
    if version >= 11 {
        let backup = consistent_backup(conn, data_dir, version)?;
        verify_backup(&backup, version)?;
    }
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| ArchiveError::Init("pairing_migrate_begin"))?;
    tx.execute_batch(PAIRING_SCHEMA_SQL)
        .map_err(|_| ArchiveError::Init("pairing_migrate_schema"))?;
    tx.pragma_update(None, "user_version", 12)
        .map_err(|_| ArchiveError::Init("pairing_migrate_version"))?;
    tx.commit()
        .map_err(|_| ArchiveError::Init("pairing_migrate_commit"))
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
    tx.pragma_update(None, "user_version", 8)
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
    tx.pragma_update(None, "user_version", 7)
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
    tx.pragma_update(None, "user_version", 6)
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
    tx.pragma_update(None, "user_version", 5)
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
