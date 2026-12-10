//! C15 · 有版本的确认皮肤覆盖对象（档库 v6）。
//!
//! 与人物覆盖同构：对象本体与方案引用在同一条件事务落定；读取时限量核对
//! 软覆盖、硬排除、请求键与解释版本，不靠候选序号，也不重新推理。

use std::sync::Arc;

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AnalysisError, AnalysisRequestKey, CoverageMap, ImageVersions,
    SKIN_COVERAGE_RESULT_TYPE, SKIN_MASK_SCHEMA_VERSION, SkinBinding, SkinMask, SkinMaskRef,
};
use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, EditDocument, SourceBinding, VariantSave};
use crate::archive::variants::save_exact_variant_in;
use crate::budget::BudgetLease;

/// 只加表；已有照片行、方案指针、人物与 LUT 对象都不迁写。
pub(crate) const SKIN_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS skin_mask (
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
         result_version INTEGER NOT NULL,
         provider_version TEXT NOT NULL,
         os_version TEXT NOT NULL,
         person_object_id TEXT NOT NULL,
         person_content_id TEXT NOT NULL,
         samples BLOB NOT NULL,
         exclusion BLOB NOT NULL,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS skin_mask_source
         ON skin_mask (source_hex, develop_key);";

const MAX_MASK_SAMPLES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct StoredSkinMask {
    pub reference: SkinMaskRef,
    pub samples: Arc<[f32]>,
    pub exclusion: Arc<[u8]>,
}

impl StoredSkinMask {
    #[must_use]
    pub fn new(reference: SkinMaskRef, coverage: &CoverageMap, exclusion: &[u8]) -> Self {
        Self {
            reference,
            samples: Arc::from(coverage.samples()),
            exclusion: Arc::from(exclusion),
        }
    }

    /// 限量解码并重新封装成可消费附件；内容与请求键必须自洽。
    ///
    /// # Errors
    ///
    /// 版本、样本长度、摘要、几何或输入绑定不合法。
    pub fn binding(&self, expected: &AnalysisRequestKey) -> Result<SkinMask, AnalysisError> {
        let request = AnalysisRequestKey {
            source_hex: self.reference.source_hex.clone(),
            develop_key: self.reference.develop_key.clone(),
            source_size: self.reference.source_size,
            result_type: SKIN_COVERAGE_RESULT_TYPE.to_string(),
            provider_version: self.reference.provider_version.clone(),
            spec_version: ANALYSIS_SPEC_VERSION,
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
        SkinMask::new(
            self.reference.clone(),
            coverage,
            Arc::clone(&self.exclusion),
        )
    }
}

fn decode_f32(blob: &[u8], tag: &'static str) -> Result<Arc<[f32]>, ArchiveError> {
    if !blob.len().is_multiple_of(4) || blob.len() / 4 > MAX_MASK_SAMPLES {
        return Err(ArchiveError::Write(tag));
    }
    let (words, _) = blob.as_chunks::<4>();
    Ok(words
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect::<Vec<_>>()
        .into())
}

impl Archive {
    /// 在已有事务里插入确认对象；主键重复直接失败，不覆盖旧对象。
    ///
    /// # Errors
    ///
    /// SQL 失败、对象越界或对象已存在。
    pub(crate) fn insert_skin_mask_in(
        tx: &rusqlite::Transaction<'_>,
        mask: &StoredSkinMask,
    ) -> Result<(), ArchiveError> {
        let rect = serde_json::to_string(&mask.reference.rect)
            .map_err(|_| ArchiveError::Write("skin_mask_rect"))?;
        let mut bytes = Vec::with_capacity(mask.samples.len() * 4);
        for value in mask.samples.iter() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        tx.execute(
            "INSERT INTO skin_mask (
                 object_id, schema, source_hex, develop_key, source_w, source_h, rect,
                 width, height, content_id, mapping_version, result_version,
                 provider_version, os_version, person_object_id, person_content_id,
                 samples, exclusion, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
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
                mask.reference.result_version,
                mask.reference.provider_version,
                mask.reference.os_version,
                mask.reference.person_object_id,
                mask.reference.person_content_id,
                bytes,
                mask.exclusion.as_ref(),
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("skin_mask_insert"))?;
        Ok(())
    }

    fn load_skin_mask(&self, object_id: &str) -> Result<Option<StoredSkinMask>, ArchiveError> {
        if object_id.is_empty() {
            return Ok(None);
        }
        let guard = self.connection()?;
        let row = guard
            .query_row(
                "SELECT schema, source_hex, develop_key, source_w, source_h, rect,
                        width, height, content_id, mapping_version, result_version,
                        provider_version, os_version, person_object_id, person_content_id,
                        samples, exclusion
                 FROM skin_mask WHERE object_id = ?1",
                params![object_id],
                |row| {
                    let rect: String = row.get(5)?;
                    Ok((
                        row.get::<_, u32>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, u32>(3)?,
                        row.get::<_, u32>(4)?,
                        serde_json::from_str::<lumicraft_core::CoverageRect>(&rect)
                            .map_err(|_| rusqlite::Error::InvalidQuery)?,
                        row.get::<_, u32>(6)?,
                        row.get::<_, u32>(7)?,
                        row.get::<_, String>(8)?,
                        row.get::<_, u32>(9)?,
                        row.get::<_, u32>(10)?,
                        row.get::<_, String>(11)?,
                        row.get::<_, String>(12)?,
                        row.get::<_, String>(13)?,
                        row.get::<_, String>(14)?,
                        row.get::<_, Vec<u8>>(15)?,
                        row.get::<_, Vec<u8>>(16)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("skin_mask_load"))?;
        let Some(row) = row else { return Ok(None) };
        if row.0 != SKIN_MASK_SCHEMA_VERSION
            || row.9 != lumicraft_core::SKIN_MAPPING_VERSION
            || row.10 != lumicraft_core::SKIN_RESULT_VERSION
        {
            return Err(ArchiveError::Write("skin_mask_version"));
        }
        if row.6 == 0 || row.7 == 0 || row.16.len() != row.15.len() / 4 {
            return Err(ArchiveError::Write("skin_mask_length"));
        }
        let samples = decode_f32(&row.15, "skin_mask_samples")?;
        let exclusion: Arc<[u8]> = row.16.into();
        Ok(Some(StoredSkinMask {
            reference: SkinMaskRef {
                object_id: object_id.to_string(),
                schema: row.0,
                source_hex: row.1,
                develop_key: row.2,
                source_size: (row.3, row.4),
                rect: row.5,
                width: row.6,
                height: row.7,
                content_id: row.8,
                mapping_version: row.9,
                result_version: row.10,
                provider_version: row.11,
                os_version: row.12,
                person_object_id: row.13,
                person_content_id: row.14,
            },
            samples,
            exclusion,
        }))
    }

    /// 按方案引用解析确认皮肤对象；拆成公开窄入口供服务按确切方案调用。
    ///
    /// # Errors
    ///
    /// 对象缺失、损坏、版本或输入绑定不符。
    pub fn resolve_skin_binding(
        &self,
        object_id: &str,
        expected: &AnalysisRequestKey,
    ) -> Result<(SkinMask, StoredSkinMask), ArchiveError> {
        let stored = self
            .load_skin_mask(object_id)?
            .ok_or(ArchiveError::Write("skin_mask_missing"))?;
        let binding = stored
            .binding(expected)
            .map_err(|_| ArchiveError::Write("skin_mask_mismatch"))?;
        Ok((binding, stored))
    }

    /// 确认对象与确切方案在同一条件事务落定，成功后才发布修订。
    ///
    /// # Errors
    ///
    /// 档库封存、版本不配对、条件写失败或对象已存在。
    #[allow(
        clippy::too_many_arguments,
        reason = "条件事务需要完整的方案身份与对象"
    )]
    pub fn save_skin_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        mask: &StoredSkinMask,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("skin_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("skin_begin"))?;
        let result = (|| {
            Self::insert_skin_mask_in(&tx, mask)?;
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

    /// 由调用方为解析出的样点登记驻留租约。
    #[allow(clippy::unused_self, reason = "与其他附件租约辅助保持同一调用形态")]
    pub(crate) fn skin_binding_lease(
        &self,
        stored: &StoredSkinMask,
        budget: &crate::budget::ResourceBudget,
    ) -> Result<BudgetLease, crate::error::ServiceError> {
        let bytes = u64::try_from(stored.samples.len())
            .unwrap_or(u64::MAX)
            .checked_mul(std::mem::size_of::<f32>() as u64)
            .and_then(|n| n.checked_add(stored.exclusion.len() as u64))
            .ok_or(crate::error::ServiceError::Budget("skin_mask_overflow"))?;
        budget.try_acquire(crate::budget::BudgetKind::External, bytes)
    }
}

/// 供服务复用的已核对皮肤附件，随预览／出票持有租约。
#[derive(Debug, Clone)]
pub struct SkinAttachment {
    pub(crate) binding: SkinBinding,
    #[allow(dead_code)]
    pub(crate) lease: Arc<BudgetLease>,
}

impl PartialEq for SkinAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
    }
}
