//! V3-25 · 生成式处理的配置与不可变像素对象持久化。
//!
//! 配置只保存所选服务、启用开关与模型标签；凭据不落在档库，由系统钥匙串管理。
//! 生成对象按分块压缩保存，chunk 网格稀疏：覆盖为零的块不写入表。
//! 三张表随 v15 建立，幂等可重复执行；对象表的读写由生成式服务编排调用。

use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, now_seconds};

pub(crate) const GENERATIVE_SCHEMA_SQL: &str = "
CREATE TABLE IF NOT EXISTS generative_config (
    service TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL CHECK (enabled IN (0, 1)),
    model TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS generative_object (
    object_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    width INTEGER NOT NULL CHECK (width > 0),
    height INTEGER NOT NULL CHECK (height > 0),
    chunk_size INTEGER NOT NULL CHECK (chunk_size > 0),
    chunks_x INTEGER NOT NULL CHECK (chunks_x > 0),
    chunks_y INTEGER NOT NULL CHECK (chunks_y > 0),
    pixel_format TEXT NOT NULL,
    content_id TEXT NOT NULL,
    provider TEXT NOT NULL,
    model TEXT NOT NULL,
    request_id TEXT NOT NULL DEFAULT '',
    provenance TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS generative_chunk (
    object_id TEXT NOT NULL,
    chunk_x INTEGER NOT NULL,
    chunk_y INTEGER NOT NULL,
    codec TEXT NOT NULL,
    raw_len INTEGER NOT NULL CHECK (raw_len > 0),
    data BLOB NOT NULL,
    PRIMARY KEY (object_id, chunk_x, chunk_y)
);
";

/// 一个外部服务的生成式配置记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerativeConfigRecord {
    pub service: String,
    pub enabled: bool,
    pub model: String,
    pub updated_at: i64,
}

impl Archive {
    /// 读取某个服务的生成式配置；未写过返回 `None`。
    ///
    /// # Errors
    ///
    /// SQL 失败。
    pub fn generative_config(
        &self,
        service: &str,
    ) -> Result<Option<GenerativeConfigRecord>, ArchiveError> {
        let conn = self.connection()?;
        conn.query_row(
            "SELECT service, enabled, model, updated_at FROM generative_config WHERE service = ?1",
            params![service],
            |row| {
                Ok(GenerativeConfigRecord {
                    service: row.get(0)?,
                    enabled: row.get::<_, i64>(1)? != 0,
                    model: row.get(2)?,
                    updated_at: row.get(3)?,
                })
            },
        )
        .optional()
        .map_err(|_| ArchiveError::Write("generative_config_read"))
    }

    /// 写入或更新某个服务的生成式配置，返回落定后的记录。
    ///
    /// # Errors
    ///
    /// 服务或模型名称为空／过长，或 SQL 失败。
    pub fn set_generative_config(
        &self,
        service: &str,
        enabled: bool,
        model: &str,
    ) -> Result<GenerativeConfigRecord, ArchiveError> {
        if service.is_empty()
            || service.len() > 64
            || model.is_empty()
            || model.len() > 128
            || service.chars().any(char::is_control)
            || model.chars().any(char::is_control)
        {
            return Err(ArchiveError::Write("generative_config_invalid"));
        }
        let updated_at = now_seconds();
        let conn = self.connection()?;
        conn.execute(
            "INSERT INTO generative_config (service, enabled, model, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(service) DO UPDATE SET
                 enabled = excluded.enabled,
                 model = excluded.model,
                 updated_at = excluded.updated_at",
            params![service, i64::from(enabled), model, updated_at],
        )
        .map_err(|_| ArchiveError::Write("generative_config_write"))?;
        Ok(GenerativeConfigRecord {
            service: service.to_string(),
            enabled,
            model: model.to_string(),
            updated_at,
        })
    }
}
