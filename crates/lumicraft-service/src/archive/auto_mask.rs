//! C18 · 有版本的主体／天空确认覆盖对象（档库 v9）。
//!
//! 与人物对象同构，但读取先在受约束查询里核对元数据与 BLOB 实长，
//! 预租同时存活的复制与解码短峰后才复制样点，坏 BLOB 不产生分配。

use std::sync::Arc;

use lumicraft_core::{
    AUTO_MASK_SCHEMA_VERSION, AnalysisRequestKey, AutoMaskBinding, AutoMaskRef, AutoRegionKind,
    CoverageRect,
};
use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, EditDocument, ImageVersions, SourceBinding, now_seconds};
use crate::archive::variants::save_exact_variant_in;
use crate::budget::{BudgetKind, ResourceBudget};
use crate::error::ServiceError;

/// 只加表；已有照片行、方案指针和当前方案都不迁写。
pub(crate) const AUTO_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS auto_mask (
         object_id TEXT PRIMARY KEY,
         kind TEXT NOT NULL,
         schema INTEGER NOT NULL,
         source_hex TEXT NOT NULL,
         develop_key TEXT NOT NULL,
         source_w INTEGER NOT NULL,
         source_h INTEGER NOT NULL,
         rect TEXT NOT NULL,
         width INTEGER NOT NULL,
         height INTEGER NOT NULL,
         content_id TEXT NOT NULL,
         mapping_version INTEGER NOT NULL,
         result_version INTEGER NOT NULL,
         provider_version TEXT NOT NULL,
         os_version TEXT NOT NULL,
         samples BLOB NOT NULL,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS auto_mask_source
         ON auto_mask (source_hex, develop_key, kind);";

/// 单个规范栅格长边不超过 1024；留一倍余量给未来规格，仍是硬上限。
const MAX_AUTO_MASK_SAMPLES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct StoredAutoMask {
    pub reference: AutoMaskRef,
    pub samples: Arc<[f32]>,
}

impl StoredAutoMask {
    #[must_use]
    pub fn new(reference: AutoMaskRef, coverage: &lumicraft_core::CoverageMap) -> Self {
        Self {
            reference,
            samples: Arc::from(coverage.samples()),
        }
    }

    /// 按期望请求键解码并封装附件；键、尺寸、版本或摘要不符都拒绝。
    ///
    /// # Errors
    ///
    /// 见 [`lumicraft_core::AnalysisError`]。
    pub fn binding(
        &self,
        expected: &AnalysisRequestKey,
    ) -> Result<AutoMaskBinding, lumicraft_core::AnalysisError> {
        let coverage = lumicraft_core::build_coverage(
            &self.reference,
            self.reference.width,
            self.reference.height,
            Arc::clone(&self.samples),
        )?;
        if coverage.request() != expected {
            return Err(lumicraft_core::AnalysisError::KeyMismatch);
        }
        AutoMaskBinding::new(self.reference.clone(), coverage)
    }
}

fn decode_samples(blob: &[u8]) -> Result<Arc<[f32]>, ArchiveError> {
    if !blob.len().is_multiple_of(4) || blob.len() / 4 > MAX_AUTO_MASK_SAMPLES {
        return Err(ArchiveError::Write("auto_mask_length"));
    }
    let (words, _) = blob.as_chunks::<4>();
    let samples: Vec<f32> = words
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect();
    Ok(samples.into())
}

impl Archive {
    /// 在已有事务里插入确认对象；主键重复直接失败，不覆盖旧对象。
    ///
    /// # Errors
    ///
    /// SQL 失败或对象已存在。
    pub(crate) fn insert_auto_mask_in(
        tx: &rusqlite::Transaction<'_>,
        mask: &StoredAutoMask,
    ) -> Result<(), ArchiveError> {
        let rect = serde_json::to_string(&mask.reference.rect)
            .map_err(|_| ArchiveError::Write("auto_mask_rect"))?;
        let mut bytes = Vec::with_capacity(mask.samples.len() * 4);
        for value in mask.samples.iter() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        tx.execute(
            "INSERT INTO auto_mask (
                 object_id, kind, schema, source_hex, develop_key, source_w, source_h, rect,
                 width, height, content_id, mapping_version, result_version,
                 provider_version, os_version, samples, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                mask.reference.object_id,
                mask.reference.kind.as_str(),
                mask.reference.schema,
                mask.reference.source_hex,
                mask.reference.develop_key,
                mask.reference.source_size.0,
                mask.reference.source_size.1,
                rect,
                mask.reference.width,
                mask.reference.height,
                mask.reference.content_id,
                mask.reference.mapping_version,
                mask.reference.result_version,
                mask.reference.provider_version,
                mask.reference.os_version,
                bytes,
                now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("auto_mask_insert"))?;
        Ok(())
    }

    /// 列出给定来源已确认的覆盖对象身份（只读元数据，不解码 BLOB）。
    ///
    /// 供排版「添加跨格主体」列出可用命名蒙版；只返回对象身份与种类，不含样点。
    ///
    /// # Errors
    /// SQL 准备、查询或行解码失败时返回稳定错误。
    pub fn list_auto_mask_refs(
        &self,
        source_hex: &str,
    ) -> Result<Vec<(String, String, String)>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT object_id, content_id, kind FROM auto_mask
                   WHERE source_hex = ?1 ORDER BY created_at DESC",
            )
            .map_err(|_| ArchiveError::Write("auto_mask_list_prepare"))?;
        let rows = statement
            .query_map(params![source_hex], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| ArchiveError::Write("auto_mask_list_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("auto_mask_list_row"))
    }

    /// V4-20 · 按确切来源修法（内容身份 + 显影键 + 类别）列出已确认覆盖对象身份。
    ///
    /// 与 [`Self::list_auto_mask_refs`] 分开：只命中该修订的显影前缀，不接受
    /// 同源不同修法或别的区域的覆盖对象。
    ///
    /// # Errors
    /// SQL 准备、查询或行解码失败时返回稳定错误。
    pub fn list_auto_mask_refs_exact(
        &self,
        source_hex: &str,
        develop_key: &str,
        kind: &str,
    ) -> Result<Vec<(String, String, String)>, ArchiveError> {
        let conn = self.connection()?;
        let mut statement = conn
            .prepare(
                "SELECT object_id, content_id, kind FROM auto_mask
                   WHERE source_hex = ?1 AND develop_key = ?2 AND kind = ?3
                   ORDER BY created_at DESC",
            )
            .map_err(|_| ArchiveError::Write("auto_mask_list_prepare"))?;
        let rows = statement
            .query_map(params![source_hex, develop_key, kind], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })
            .map_err(|_| ArchiveError::Write("auto_mask_list_query"))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|_| ArchiveError::Write("auto_mask_list_row"))
    }

    /// 核对覆盖对象身份是否存在且内容摘要一致（只读元数据，不解码 BLOB）。
    ///
    /// # Errors
    /// SQL 查询失败时返回稳定错误。
    pub fn verify_auto_mask_identity(
        &self,
        object_id: &str,
        content_id: &str,
    ) -> Result<bool, ArchiveError> {
        let conn = self.connection()?;
        let stored: Option<String> = conn
            .query_row(
                "SELECT content_id FROM auto_mask WHERE object_id = ?1",
                params![object_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("auto_mask_verify"))?;
        Ok(stored.is_some_and(|s| s.eq_ignore_ascii_case(content_id)))
    }

    /// 先限量核对元数据与 BLOB 实长，再预留复制＋解码短峰，最后才复制样点。
    ///
    /// 返回的租约交给附件持有，直到最后一张票退出才归还。
    ///
    /// # Errors
    ///
    /// SQL、字段、长度、预算或版本不合法。
    #[allow(
        clippy::too_many_lines,
        reason = "读取、限量、预租与解码按同一受约束顺序展开"
    )]
    pub fn load_auto_mask_metered(
        &self,
        object_id: &str,
        budget: &ResourceBudget,
    ) -> Result<Option<(StoredAutoMask, crate::budget::BudgetLease)>, ServiceError> {
        let conn = self.connection()?;
        let meta = conn
            .query_row(
                "SELECT kind, schema, source_hex, develop_key, source_w, source_h, rect,
                        width, height, content_id, mapping_version, result_version,
                        provider_version, os_version, length(samples)
                   FROM auto_mask WHERE object_id = ?1",
                params![object_id],
                |row| {
                    let kind: String = row.get(0)?;
                    let rect_text: String = row.get(6)?;
                    let rect: CoverageRect = serde_json::from_str(&rect_text)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?;
                    Ok((
                        kind,
                        (
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            rect,
                            row.get(7)?,
                            row.get(8)?,
                            row.get(9)?,
                            row.get(10)?,
                            row.get(11)?,
                            row.get(12)?,
                            row.get(13)?,
                        ),
                        row.get::<_, i64>(14)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ServiceError::Fault("auto_mask_query"))?;
        let Some((kind, fields, blob_len)) = meta else {
            return Ok(None);
        };
        if blob_len <= 0 {
            return Err(ServiceError::Fault("auto_mask.empty"));
        }
        let kind = match kind.as_str() {
            "subject" => AutoRegionKind::Subject,
            "sky" => AutoRegionKind::Sky,
            _ => return Err(ServiceError::Fault("auto_mask.kind")),
        };
        let (
            schema,
            source_hex,
            develop_key,
            sw,
            sh,
            rect,
            width,
            height,
            content_id,
            mapping_version,
            result_version,
            provider_version,
            os_version,
        ) = fields;
        if schema != AUTO_MASK_SCHEMA_VERSION
            || width == 0
            || height == 0
            || rect.x0 >= rect.x1
            || rect.y0 >= rect.y1
            || rect.x1 > sw
            || rect.y1 > sh
        {
            return Err(ServiceError::Fault("auto_mask.geometry"));
        }
        let samples = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or(ServiceError::Budget("auto_mask_overflow"))?;
        if samples > MAX_AUTO_MASK_SAMPLES as u64 {
            return Err(ServiceError::Fault("auto_mask.length"));
        }
        let expected = samples
            .checked_mul(std::mem::size_of::<f32>() as u64)
            .ok_or(ServiceError::Budget("auto_mask_overflow"))?;
        let blob_len =
            u64::try_from(blob_len).map_err(|_| ServiceError::Fault("auto_mask.length"))?;
        if expected != blob_len || !blob_len.is_multiple_of(4) {
            return Err(ServiceError::Fault("auto_mask.length"));
        }
        // 同一受约束读取里同时存在 BLOB 拷贝和解码缓冲；两者都计费。
        let lease = budget.try_acquire(
            BudgetKind::External,
            expected
                .checked_mul(2)
                .ok_or(ServiceError::Budget("auto_mask_overflow"))?,
        )?;
        let blob: Vec<u8> = conn
            .query_row(
                "SELECT samples FROM auto_mask WHERE object_id = ?1",
                params![object_id],
                |row| row.get(0),
            )
            .map_err(|_| ServiceError::Fault("auto_mask.blob"))?;
        if blob.len() as u64 != expected {
            drop(lease);
            return Err(ServiceError::Fault("auto_mask.length"));
        }
        let decoded = decode_samples(&blob).map_err(|_| ServiceError::Fault("auto_mask.decode"))?;
        let reference = AutoMaskRef {
            object_id: object_id.to_string(),
            kind,
            schema,
            source_hex,
            develop_key,
            source_size: (sw, sh),
            rect,
            width,
            height,
            content_id,
            mapping_version,
            result_version,
            provider_version,
            os_version,
        };
        Ok(Some((
            StoredAutoMask {
                reference,
                samples: decoded,
            },
            lease,
        )))
    }

    /// 一次事务同时提交确认对象与方案新修订；任一失败都不发布内存头。
    ///
    /// # Errors
    ///
    /// 方案头已被更新、对象写失败、存档封档或 SQL 错误。
    #[allow(clippy::too_many_arguments)]
    pub fn save_auto_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        mask: &StoredAutoMask,
    ) -> Result<super::VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("auto_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("auto_begin"))?;
        let result = (|| {
            Self::insert_auto_mask_in(&tx, mask)?;
            save_exact_variant_in(
                &tx, binding, variant_id, expected, revision, document, versions,
            )
        })();
        match result {
            Ok(saved) => {
                super::variants::commit_barrier(tx, self)?;
                Ok(saved)
            }
            Err(error) => Err(error),
        }
    }
}
