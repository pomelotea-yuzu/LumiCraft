//! V3-25 · 生成式处理的配置与不可变像素对象持久化。
//!
//! 配置只保存所选服务、启用开关与模型标签；凭据不落在档库，由系统钥匙串管理。
//! 生成对象按分块压缩保存，chunk 网格稀疏：覆盖为零的块不写入表。
//! 三张表随 v15 建立，幂等可重复执行；对象表的读写由生成式服务编排调用。

#![allow(clippy::chunks_exact_to_as_chunks, reason = "按 RGBA 与块像素逐项解码")]

use std::io::{Read as _, Write as _};

use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use lumicraft_core::{MAX_GENERATIVE_OBJECT_PIXELS, patch_content_id};
use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, now_seconds};

/// 不可变生成对象固定按 256×256 像素分块；仅压缩保存非空覆盖块。
pub const GENERATIVE_CHUNK_SIZE: u32 = 256;
/// 像素解释标签：线性 sRGB 直通 RGBA f32。
pub const GENERATIVE_PIXEL_FORMAT: &str = "rgba_f32_linear_v1";
const GENERATIVE_CODEC: &str = "zlib";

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

/// 不可变生成对象（补片或将来扩展像素）的元数据。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerativeObjectMeta {
    pub object_id: String,
    pub kind: String,
    pub width: u32,
    pub height: u32,
    pub chunk_size: u32,
    pub content_id: String,
    pub provider: String,
    pub model: String,
    pub request_id: String,
    pub provenance: String,
    pub created_at: i64,
}

/// 读回的生成对象与解码后的线性 RGBA 样点。
#[derive(Debug, Clone, PartialEq)]
pub struct StoredGenerativeObject {
    pub meta: GenerativeObjectMeta,
    pub samples: Vec<f32>,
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

    /// 写入不可变生成对象：按 256×256 分块压缩保存，覆盖全零的块不落库。
    /// 对象 ID 单调生成，重复主键或参数不合法即失败，不覆盖旧对象。
    ///
    /// # Errors
    ///
    /// 存档封闭、尺寸／样点不合法、压缩或 SQL 失败。
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "对象写入一次冻结尺寸、样点与来源元数据"
    )]
    pub fn put_generative_object(
        &self,
        kind: &str,
        width: u32,
        height: u32,
        samples: &[f32],
        provider: &str,
        model: &str,
        request_id: &str,
        provenance: &str,
    ) -> Result<GenerativeObjectMeta, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if kind.is_empty()
            || kind.len() > 32
            || provider.is_empty()
            || provider.len() > 128
            || model.is_empty()
            || model.len() > 128
            || request_id.len() > 128
            || provenance.len() > 512
            || [kind, provider, model, request_id, provenance]
                .iter()
                .any(|field| field.chars().any(char::is_control))
        {
            return Err(ArchiveError::Write("generative_object_meta"));
        }
        if width == 0 || height == 0 {
            return Err(ArchiveError::Write("generative_object_size"));
        }
        let pixels = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or(ArchiveError::Write("generative_object_size"))?;
        if pixels > MAX_GENERATIVE_OBJECT_PIXELS {
            return Err(ArchiveError::Write("generative_object_size"));
        }
        let expected = usize::try_from(pixels.saturating_mul(4))
            .map_err(|_| ArchiveError::Write("generative_object_size"))?;
        if samples.len() != expected || samples.iter().any(|value| !value.is_finite()) {
            return Err(ArchiveError::Write("generative_object_samples"));
        }
        let content_id = patch_content_id(width, height, samples);
        let object_id = format!("gen-{}", super::new_id("o"));
        let chunk_size = GENERATIVE_CHUNK_SIZE;
        let chunks_x = width.div_ceil(chunk_size);
        let chunks_y = height.div_ceil(chunk_size);
        let created_at = now_seconds();

        let mut chunks: Vec<(u32, u32, u32, Vec<u8>)> = Vec::new();
        for chunk_y in 0..chunks_y {
            for chunk_x in 0..chunks_x {
                let start_x = chunk_x * chunk_size;
                let start_y = chunk_y * chunk_size;
                let chunk_w = chunk_size.min(width - start_x) as usize;
                let chunk_h = chunk_size.min(height - start_y) as usize;
                let mut raw = Vec::with_capacity(chunk_w * chunk_h * 16);
                let mut any_coverage = false;
                for y in 0..chunk_h {
                    let row_start =
                        ((start_y as usize + y) * width as usize + start_x as usize) * 4;
                    let row = &samples[row_start..row_start + chunk_w * 4];
                    if row.chunks_exact(4).any(|pixel| pixel[3] != 0.0) {
                        any_coverage = true;
                    }
                    for value in row {
                        raw.extend_from_slice(&value.to_le_bytes());
                    }
                }
                if !any_coverage {
                    continue;
                }
                let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(6));
                encoder
                    .write_all(&raw)
                    .map_err(|_| ArchiveError::Write("generative_chunk_encode"))?;
                let compressed = encoder
                    .finish()
                    .map_err(|_| ArchiveError::Write("generative_chunk_encode"))?;
                chunks.push((
                    chunk_x,
                    chunk_y,
                    u32::try_from(raw.len())
                        .map_err(|_| ArchiveError::Write("generative_chunk_size"))?,
                    compressed,
                ));
            }
        }

        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("generative_object_begin"))?;
        tx.execute(
            "INSERT INTO generative_object (
                 object_id, kind, width, height, chunk_size, chunks_x, chunks_y,
                 pixel_format, content_id, provider, model, request_id, provenance, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                object_id,
                kind,
                width,
                height,
                chunk_size,
                chunks_x,
                chunks_y,
                GENERATIVE_PIXEL_FORMAT,
                content_id,
                provider,
                model,
                request_id,
                provenance,
                created_at,
            ],
        )
        .map_err(|_| ArchiveError::Write("generative_object_insert"))?;
        for (chunk_x, chunk_y, raw_len, data) in &chunks {
            tx.execute(
                "INSERT INTO generative_chunk (object_id, chunk_x, chunk_y, codec, raw_len, data)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![object_id, chunk_x, chunk_y, GENERATIVE_CODEC, raw_len, data],
            )
            .map_err(|_| ArchiveError::Write("generative_chunk_insert"))?;
        }
        super::variants::commit_barrier(tx, self)?;
        Ok(GenerativeObjectMeta {
            object_id,
            kind: kind.to_string(),
            width,
            height,
            chunk_size,
            content_id,
            provider: provider.to_string(),
            model: model.to_string(),
            request_id: request_id.to_string(),
            provenance: provenance.to_string(),
            created_at,
        })
    }

    /// 读取并解码不可变生成对象；缺块按覆盖零恢复，内容摘要不符或载荷损坏返回错误。
    ///
    /// # Errors
    ///
    /// SQL 失败、字段／长度／校验和解码不合法。
    #[allow(
        clippy::too_many_lines,
        clippy::cast_possible_wrap,
        reason = "元数据、分块长度、解压与摘要核对按同一约束顺序展开"
    )]
    pub fn load_generative_object(
        &self,
        object_id: &str,
    ) -> Result<Option<StoredGenerativeObject>, ArchiveError> {
        let conn = self.connection()?;
        let row = conn
            .query_row(
                "SELECT kind, width, height, chunk_size, chunks_x, chunks_y, pixel_format,
                        content_id, provider, model, request_id, provenance, created_at
                   FROM generative_object WHERE object_id = ?1",
                params![object_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, i64>(3)?,
                        row.get::<_, i64>(4)?,
                        row.get::<_, i64>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, String>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, String>(10)?,
                        row.get::<_, String>(11)?,
                        row.get::<_, i64>(12)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("generative_object_read"))?;
        let Some((
            kind,
            width,
            height,
            chunk_size,
            chunks_x,
            chunks_y,
            pixel_format,
            content_id,
            provider,
            model,
            request_id,
            provenance,
            created_at,
        )) = row
        else {
            return Ok(None);
        };
        if pixel_format != GENERATIVE_PIXEL_FORMAT {
            return Err(ArchiveError::Write("generative_object_format"));
        }
        let width =
            u32::try_from(width).map_err(|_| ArchiveError::Write("generative_object_size"))?;
        let height =
            u32::try_from(height).map_err(|_| ArchiveError::Write("generative_object_size"))?;
        let chunk_size =
            u32::try_from(chunk_size).map_err(|_| ArchiveError::Write("generative_object_size"))?;
        let chunks_x =
            u32::try_from(chunks_x).map_err(|_| ArchiveError::Write("generative_object_size"))?;
        let chunks_y =
            u32::try_from(chunks_y).map_err(|_| ArchiveError::Write("generative_object_size"))?;
        if width == 0
            || height == 0
            || chunk_size == 0
            || chunk_size > 1024
            || chunks_x != width.div_ceil(chunk_size)
            || chunks_y != height.div_ceil(chunk_size)
        {
            return Err(ArchiveError::Write("generative_object_size"));
        }
        let pixels = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or(ArchiveError::Write("generative_object_size"))?;
        if pixels > MAX_GENERATIVE_OBJECT_PIXELS {
            return Err(ArchiveError::Write("generative_object_size"));
        }
        let count = usize::try_from(pixels.saturating_mul(4))
            .map_err(|_| ArchiveError::Write("generative_object_size"))?;
        let mut samples = vec![0.0_f32; count];
        let mut stmt = conn
            .prepare(
                "SELECT chunk_x, chunk_y, codec, raw_len, data FROM generative_chunk
                  WHERE object_id = ?1",
            )
            .map_err(|_| ArchiveError::Write("generative_chunk_read"))?;
        let rows = stmt
            .query_map(params![object_id], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, Vec<u8>>(4)?,
                ))
            })
            .map_err(|_| ArchiveError::Write("generative_chunk_read"))?;
        for row in rows {
            let (stored_x, stored_y, codec, raw_len, data) =
                row.map_err(|_| ArchiveError::Write("generative_chunk_read"))?;
            let cell_x = u32::try_from(stored_x)
                .map_err(|_| ArchiveError::Write("generative_chunk_read"))?;
            let cell_y = u32::try_from(stored_y)
                .map_err(|_| ArchiveError::Write("generative_chunk_read"))?;
            if codec != GENERATIVE_CODEC || cell_x >= chunks_x || cell_y >= chunks_y {
                return Err(ArchiveError::Write("generative_chunk_corrupt"));
            }
            let start_x = cell_x * chunk_size;
            let start_y = cell_y * chunk_size;
            let chunk_w = chunk_size.min(width - start_x) as usize;
            let chunk_h = chunk_size.min(height - start_y) as usize;
            let expected_raw = chunk_w
                .checked_mul(chunk_h)
                .and_then(|pixels| pixels.checked_mul(16))
                .ok_or(ArchiveError::Write("generative_chunk_corrupt"))?;
            if usize::try_from(raw_len).ok() != Some(expected_raw) {
                return Err(ArchiveError::Write("generative_chunk_corrupt"));
            }
            let mut decoder = ZlibDecoder::new(data.as_slice());
            let mut raw = Vec::with_capacity(expected_raw);
            decoder
                .by_ref()
                .take(
                    u64::try_from(expected_raw)
                        .unwrap_or(u64::MAX)
                        .saturating_add(1),
                )
                .read_to_end(&mut raw)
                .map_err(|_| ArchiveError::Write("generative_chunk_decode"))?;
            if raw.len() != expected_raw {
                return Err(ArchiveError::Write("generative_chunk_decode"));
            }
            for (pixel, bytes) in raw.chunks_exact(16).enumerate() {
                let local_y = pixel / chunk_w;
                let local_x = pixel % chunk_w;
                let target =
                    ((start_y as usize + local_y) * width as usize + start_x as usize + local_x)
                        * 4;
                for channel in 0..4 {
                    let start = channel * 4;
                    let value = f32::from_le_bytes([
                        bytes[start],
                        bytes[start + 1],
                        bytes[start + 2],
                        bytes[start + 3],
                    ]);
                    if !value.is_finite() {
                        return Err(ArchiveError::Write("generative_chunk_decode"));
                    }
                    samples[target + channel] = value;
                }
            }
        }
        if patch_content_id(width, height, &samples) != content_id {
            return Err(ArchiveError::Write("generative_object_corrupt"));
        }
        Ok(Some(StoredGenerativeObject {
            meta: GenerativeObjectMeta {
                object_id: object_id.to_string(),
                kind,
                width,
                height,
                chunk_size,
                content_id,
                provider,
                model,
                request_id,
                provenance,
                created_at,
            },
            samples,
        }))
    }
}
