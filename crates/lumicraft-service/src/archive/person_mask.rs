//! C14 · 有版本的确认人物覆盖对象（档库 v5）。
//!
//! 对象本体与方案引用在同一事务落定；读取时限量核对尺寸、长度、摘要与版本，
//! 不靠检测序号、不重新推理、不把历史对象的供应者版本与当前环境强求相等。

use std::sync::Arc;

use lumicraft_core::{
    AnalysisError, AnalysisRequestKey, CoverageMap, CoverageRect, ImageVersions,
    PERSON_COVERAGE_RESULT_TYPE, PERSON_MASK_SCHEMA_VERSION, PersonMaskBinding, PersonMaskRef,
};
use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, EditDocument, SourceBinding, VariantSave, now_seconds};
use crate::archive::variants::save_exact_variant_in;
use crate::budget::BudgetLease;

/// 只加表；已有照片行、方案指针和当前方案都不迁写。
pub(crate) const PERSON_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS person_mask (
         object_id TEXT PRIMARY KEY,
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
         provider_version TEXT NOT NULL,
         os_version TEXT NOT NULL,
         samples BLOB NOT NULL,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS person_mask_source
         ON person_mask (source_hex, develop_key);";

/// 单个对象的样点上限：规范代理长边不超过 1024，留一倍余量给未来规格。
const MAX_MASK_SAMPLES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct StoredPersonMask {
    pub reference: PersonMaskRef,
    pub samples: Arc<[f32]>,
}

impl StoredPersonMask {
    /// 从规范覆盖生成一条有版本对象。
    #[must_use]
    pub fn new(reference: PersonMaskRef, coverage: &CoverageMap) -> Self {
        Self {
            reference,
            samples: Arc::from(coverage.samples()),
        }
    }

    /// 限量解码并重新封装成可消费附件；内容与请求键必须自洽。
    ///
    /// # Errors
    ///
    /// 样本长度、版本、摘要、几何或输入绑定不合法。
    pub fn binding(
        &self,
        expected: &AnalysisRequestKey,
    ) -> Result<PersonMaskBinding, AnalysisError> {
        let request = AnalysisRequestKey {
            source_hex: self.reference.source_hex.clone(),
            develop_key: self.reference.develop_key.clone(),
            source_size: self.reference.source_size,
            result_type: PERSON_COVERAGE_RESULT_TYPE.to_string(),
            provider_version: self.reference.provider_version.clone(),
            spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
        };
        if &request != expected {
            return Err(AnalysisError::KeyMismatch);
        }
        let coverage = CoverageMap::new(
            request,
            self.reference.width,
            self.reference.height,
            self.reference.rect,
            Arc::clone(&self.samples),
        )?;
        PersonMaskBinding::new(self.reference.clone(), coverage)
    }
}

fn decode_samples(blob: &[u8]) -> Result<Arc<[f32]>, ArchiveError> {
    if !blob.len().is_multiple_of(4) || blob.len() / 4 > MAX_MASK_SAMPLES {
        return Err(ArchiveError::Write("person_mask_length"));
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
    pub(crate) fn insert_person_mask_in(
        tx: &rusqlite::Transaction<'_>,
        mask: &StoredPersonMask,
    ) -> Result<(), ArchiveError> {
        let rect = serde_json::to_string(&mask.reference.rect)
            .map_err(|_| ArchiveError::Write("person_mask_rect"))?;
        let mut bytes = Vec::with_capacity(mask.samples.len() * 4);
        for value in mask.samples.iter() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        tx.execute(
            "INSERT INTO person_mask (
                 object_id, schema, source_hex, develop_key, source_w, source_h, rect,
                 width, height, content_id, mapping_version, provider_version, os_version,
                 samples, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            params![
                mask.reference.object_id,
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
                mask.reference.provider_version,
                mask.reference.os_version,
                bytes,
                now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("person_mask_insert"))?;
        Ok(())
    }

    /// 读取一条确认对象；坏行只返回明确错误，不吞掉也不当成空蒙版。
    ///
    /// # Errors
    ///
    /// SQL、字段或样点长度不合法。
    pub fn load_person_mask(
        &self,
        object_id: &str,
    ) -> Result<Option<StoredPersonMask>, ArchiveError> {
        let conn = self.connection()?;
        let row = conn
            .query_row(
                "SELECT schema, source_hex, develop_key, source_w, source_h, rect,
                        width, height, content_id, mapping_version, provider_version,
                        os_version, samples
                   FROM person_mask WHERE object_id = ?1",
                params![object_id],
                |row| {
                    let rect_text: String = row.get(5)?;
                    let rect: CoverageRect = serde_json::from_str(&rect_text)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?;
                    let samples: Vec<u8> = row.get(12)?;
                    Ok((
                        (
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            rect,
                            row.get(6)?,
                            row.get(7)?,
                            row.get(8)?,
                            row.get(9)?,
                            row.get(10)?,
                            row.get(11)?,
                        ),
                        samples,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("person_mask_query"))?;
        let Some((
            (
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
                provider_version,
                os_version,
            ),
            blob,
        )) = row
        else {
            return Ok(None);
        };
        if schema != PERSON_MASK_SCHEMA_VERSION {
            return Err(ArchiveError::Write("person_mask_schema"));
        }
        let samples = decode_samples(&blob)?;
        Ok(Some(StoredPersonMask {
            reference: PersonMaskRef {
                object_id: object_id.to_string(),
                schema,
                source_hex,
                develop_key,
                source_size: (sw, sh),
                rect,
                width,
                height,
                content_id,
                mapping_version,
                provider_version,
                os_version,
            },
            samples,
        }))
    }

    /// 一次事务同时提交确认对象与方案新修订；任一失败都不发布内存头。
    ///
    /// # Errors
    ///
    /// 方案头已被更新、对象写失败、存档封档或 SQL 错误。
    #[allow(clippy::too_many_arguments)]
    pub fn save_person_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        mask: &StoredPersonMask,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("person_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("person_begin"))?;
        let result = (|| {
            Self::insert_person_mask_in(&tx, mask)?;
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

    /// 核对并取回当前方案引用对应的确认附件；保留外部租约直到调用方登记。
    ///
    /// # Errors
    ///
    /// 对象缺失、损坏或与期望前缀不一致。
    pub fn resolve_person_binding(
        &self,
        object_id: &str,
        expected: &AnalysisRequestKey,
    ) -> Result<(PersonMaskBinding, StoredPersonMask), ArchiveError> {
        let stored = self
            .load_person_mask(object_id)?
            .ok_or(ArchiveError::Write("person_mask_missing"))?;
        let binding = stored
            .binding(expected)
            .map_err(|_| ArchiveError::Write("person_mask_mismatch"))?;
        Ok((binding, stored))
    }

    /// 由调用方为解析出的样点登记驻留租约；实现只做计数核对。
    #[allow(clippy::unused_self, reason = "保持与存档其他租约辅助一致的调用形态")]
    pub(crate) fn person_binding_lease(
        &self,
        stored: &StoredPersonMask,
        budget: &crate::budget::ResourceBudget,
    ) -> Result<BudgetLease, crate::error::ServiceError> {
        let bytes = u64::try_from(stored.samples.len())
            .unwrap_or(u64::MAX)
            .checked_mul(std::mem::size_of::<f32>() as u64)
            .ok_or(crate::error::ServiceError::Budget("person_mask_overflow"))?;
        budget.try_acquire(crate::budget::BudgetKind::External, bytes)
    }
}
