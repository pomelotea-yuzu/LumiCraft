//! C17 · 有版本的确认美妆覆盖对象（档库 v8）。
//!
//! 一套对象持唇色与腮红两套规范软覆盖、硬排除与期望引用；缺部位用 NULL，
//! 不伪造整脸覆盖。对象本体与方案引用在同一条件事务落定，读取时限量核对。

use std::sync::Arc;

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AnalysisError, AnalysisRequestKey, CoverageMap, ImageVersions,
    MAKEUP_COVERAGE_RESULT_TYPE, MAKEUP_MASK_SCHEMA_VERSION, MakeupBinding, MakeupMask,
    MakeupMaskRef,
};
use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, EditDocument, SourceBinding, VariantSave};
use crate::archive::variants::save_exact_variant_in;
use crate::budget::BudgetLease;

/// 只加表；已有照片、方案、人物、皮肤与形变对象都不迁写。
pub(crate) const MAKEUP_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS makeup_mask (
         object_id TEXT PRIMARY KEY,
         schema INTEGER NOT NULL,
         source_hex TEXT NOT NULL,
         develop_key TEXT NOT NULL,
         source_w INTEGER NOT NULL,
         source_h INTEGER NOT NULL,
         rect TEXT NOT NULL,
         width INTEGER NOT NULL,
         height INTEGER NOT NULL,
         lip_content_id TEXT,
         blush_content_id TEXT,
         mapping_version INTEGER NOT NULL,
         result_version INTEGER NOT NULL,
         provider_version TEXT NOT NULL,
         os_version TEXT NOT NULL,
         person_object_id TEXT NOT NULL,
         person_content_id TEXT NOT NULL,
         person_range_id TEXT NOT NULL,
         interpretation INTEGER NOT NULL,
         lip_samples BLOB,
         blush_samples BLOB,
         lip_exclusion BLOB,
         blush_exclusion BLOB,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS makeup_mask_source
         ON makeup_mask (source_hex, develop_key);";

const MAX_MASK_SAMPLES: usize = 2 * 1024 * 1024;

type PartSamples = (Arc<[f32]>, Arc<[u8]>);

#[derive(Debug, Clone, PartialEq)]
pub struct StoredMakeupMask {
    pub reference: MakeupMaskRef,
    pub lip: Option<PartSamples>,
    pub blush: Option<PartSamples>,
}

impl StoredMakeupMask {
    #[must_use]
    pub fn new(
        reference: MakeupMaskRef,
        lip: Option<(&CoverageMap, &[u8])>,
        blush: Option<(&CoverageMap, &[u8])>,
    ) -> Self {
        let convert = |value: Option<(&CoverageMap, &[u8])>| {
            value.map(|(map, exclusion)| (Arc::from(map.samples()), Arc::from(exclusion)))
        };
        Self {
            reference,
            lip: convert(lip),
            blush: convert(blush),
        }
    }

    /// 限量解码并重新封装成可消费对象；内容与请求键必须自洽。
    ///
    /// # Errors
    /// 版本、样本长度、摘要、几何或输入绑定不合法。
    pub fn binding(&self, expected: &AnalysisRequestKey) -> Result<MakeupMask, AnalysisError> {
        let request = AnalysisRequestKey {
            source_hex: self.reference.source_hex.clone(),
            develop_key: self.reference.develop_key.clone(),
            source_size: self.reference.source_size,
            result_type: MAKEUP_COVERAGE_RESULT_TYPE.to_string(),
            provider_version: self.reference.provider_version.clone(),
            spec_version: ANALYSIS_SPEC_VERSION,
        };
        if &request != expected {
            return Err(AnalysisError::KeyMismatch);
        }
        let coverage =
            |samples: Option<&Arc<[f32]>>| -> Result<Option<CoverageMap>, AnalysisError> {
                samples
                    .map(|samples| {
                        CoverageMap::new(
                            request.clone(),
                            self.reference.width,
                            self.reference.height,
                            self.reference.rect,
                            Arc::clone(samples),
                        )
                    })
                    .transpose()
            };
        MakeupMask::new(
            self.reference.clone(),
            [
                coverage(self.lip.as_ref().map(|part| &part.0))?,
                coverage(self.blush.as_ref().map(|part| &part.0))?,
            ],
            [
                self.lip
                    .as_ref()
                    .map_or_else(Vec::new, |part| part.1.to_vec()),
                self.blush
                    .as_ref()
                    .map_or_else(Vec::new, |part| part.1.to_vec()),
            ],
        )
    }
}

fn decode_f32(
    blob: Option<Vec<u8>>,
    tag: &'static str,
) -> Result<Option<Arc<[f32]>>, ArchiveError> {
    let Some(blob) = blob else { return Ok(None) };
    if !blob.len().is_multiple_of(4) || blob.len() / 4 > MAX_MASK_SAMPLES {
        return Err(ArchiveError::Write(tag));
    }
    let (words, _) = blob.as_chunks::<4>();
    Ok(Some(
        words
            .iter()
            .map(|chunk| f32::from_le_bytes(*chunk))
            .collect::<Vec<_>>()
            .into(),
    ))
}

fn encode_f32(samples: Option<&Arc<[f32]>>) -> Option<Vec<u8>> {
    samples.map(|samples| {
        let mut bytes = Vec::with_capacity(samples.len() * 4);
        for value in samples.iter() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    })
}

impl Archive {
    pub(crate) fn insert_makeup_mask_in(
        tx: &rusqlite::Transaction<'_>,
        mask: &StoredMakeupMask,
    ) -> Result<(), ArchiveError> {
        let rect = serde_json::to_string(&mask.reference.rect)
            .map_err(|_| ArchiveError::Write("makeup_mask_rect"))?;
        tx.execute(
            "INSERT INTO makeup_mask (
                 object_id, schema, source_hex, develop_key, source_w, source_h, rect,
                 width, height, lip_content_id, blush_content_id, mapping_version,
                 result_version, provider_version, os_version, person_object_id,
                 person_content_id, person_range_id, interpretation, lip_samples,
                 blush_samples, lip_exclusion, blush_exclusion, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                       ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)",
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
                mask.reference.lip_content_id,
                mask.reference.blush_content_id,
                mask.reference.mapping_version,
                mask.reference.result_version,
                mask.reference.provider_version,
                mask.reference.os_version,
                mask.reference.person_object_id,
                mask.reference.person_content_id,
                mask.reference.person_range_id,
                mask.reference.interpretation,
                encode_f32(mask.lip.as_ref().map(|part| &part.0)),
                encode_f32(mask.blush.as_ref().map(|part| &part.0)),
                mask.lip.as_ref().map(|part| part.1.as_ref()),
                mask.blush.as_ref().map(|part| part.1.as_ref()),
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("makeup_mask_insert"))?;
        Ok(())
    }

    fn load_makeup_mask(&self, object_id: &str) -> Result<Option<StoredMakeupMask>, ArchiveError> {
        if object_id.is_empty() {
            return Ok(None);
        }
        let guard = self.connection()?;
        let row = guard
            .query_row(
                "SELECT schema, source_hex, develop_key, source_w, source_h, rect,
                        width, height, lip_content_id, blush_content_id, mapping_version,
                        result_version, provider_version, os_version, person_object_id,
                        person_content_id, person_range_id, interpretation, lip_samples,
                        blush_samples, lip_exclusion, blush_exclusion
                 FROM makeup_mask WHERE object_id = ?1",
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
                        row.get::<_, Option<String>>(8)?,
                        row.get::<_, Option<String>>(9)?,
                        row.get::<_, u32>(10)?,
                        row.get::<_, u32>(11)?,
                        row.get::<_, String>(12)?,
                        row.get::<_, String>(13)?,
                        row.get::<_, String>(14)?,
                        row.get::<_, String>(15)?,
                        row.get::<_, String>(16)?,
                        row.get::<_, u32>(17)?,
                        row.get::<_, Option<Vec<u8>>>(18)?,
                        row.get::<_, Option<Vec<u8>>>(19)?,
                        row.get::<_, Option<Vec<u8>>>(20)?,
                        row.get::<_, Option<Vec<u8>>>(21)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("makeup_mask_load"))?;
        let Some(row) = row else { return Ok(None) };
        if row.0 != MAKEUP_MASK_SCHEMA_VERSION
            || row.10 != lumicraft_core::MAKEUP_MAPPING_VERSION
            || row.11 != lumicraft_core::MAKEUP_RESULT_VERSION
        {
            return Err(ArchiveError::Write("makeup_mask_version"));
        }
        let count = usize::try_from(row.6)
            .ok()
            .and_then(|w| usize::try_from(row.7).ok().and_then(|h| w.checked_mul(h)))
            .ok_or(ArchiveError::Write("makeup_mask_length"))?;
        let lip_samples = decode_f32(row.18, "makeup_lip_samples")?;
        let blush_samples = decode_f32(row.19, "makeup_blush_samples")?;
        if lip_samples.is_none() && blush_samples.is_none() {
            return Err(ArchiveError::Write("makeup_mask_empty"));
        }
        let part =
            |samples: Option<Arc<[f32]>>, exclusion: Option<Vec<u8>>| match (samples, exclusion) {
                (Some(samples), Some(exclusion))
                    if samples.len() == count && exclusion.len() == count =>
                {
                    Some((samples, Arc::from(exclusion)))
                }
                _ => None,
            };
        let lip = part(lip_samples, row.20);
        let blush = part(blush_samples, row.21);
        if lip.is_none() && blush.is_none() {
            return Err(ArchiveError::Write("makeup_mask_length"));
        }
        Ok(Some(StoredMakeupMask {
            reference: MakeupMaskRef {
                object_id: object_id.to_string(),
                schema: row.0,
                source_hex: row.1,
                develop_key: row.2,
                source_size: (row.3, row.4),
                rect: row.5,
                width: row.6,
                height: row.7,
                lip_content_id: row.8.unwrap_or_default(),
                blush_content_id: row.9.unwrap_or_default(),
                mapping_version: row.10,
                result_version: row.11,
                provider_version: row.12,
                os_version: row.13,
                person_object_id: row.14,
                person_content_id: row.15,
                person_range_id: row.16,
                interpretation: row.17,
            },
            lip,
            blush,
        }))
    }

    /// 按方案引用解析确认美妆对象；拆成公开窄入口供服务按确切方案调用。
    ///
    /// # Errors
    /// 对象缺失、损坏、版本或输入绑定不符。
    pub fn resolve_makeup_binding(
        &self,
        object_id: &str,
        expected: &AnalysisRequestKey,
    ) -> Result<(MakeupMask, StoredMakeupMask), ArchiveError> {
        let stored = self
            .load_makeup_mask(object_id)?
            .ok_or(ArchiveError::Write("makeup_mask_missing"))?;
        let binding = stored
            .binding(expected)
            .map_err(|_| ArchiveError::Write("makeup_mask_mismatch"))?;
        Ok((binding, stored))
    }

    /// 确认对象与确切方案在同一条件事务落定，成功后才发布修订。
    ///
    /// # Errors
    /// 档库封存、版本不配对、条件写失败或对象已存在。
    #[allow(clippy::too_many_arguments, reason = "条件事务需要完整方案身份与对象")]
    pub fn save_makeup_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        mask: &StoredMakeupMask,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("makeup_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("makeup_begin"))?;
        let result = (|| {
            Self::insert_makeup_mask_in(&tx, mask)?;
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

    #[allow(clippy::unused_self, reason = "与其他附件租约辅助保持同一调用形态")]
    pub(crate) fn makeup_binding_lease(
        &self,
        stored: &StoredMakeupMask,
        budget: &crate::budget::ResourceBudget,
    ) -> Result<BudgetLease, crate::error::ServiceError> {
        let bytes = [&stored.lip, &stored.blush]
            .into_iter()
            .flatten()
            .try_fold(0_u64, |sum, part| {
                u64::try_from(part.0.len())
                    .ok()
                    .and_then(|n| n.checked_mul(std::mem::size_of::<f32>() as u64))
                    .and_then(|n| n.checked_add(part.1.len() as u64))
                    .and_then(|n| sum.checked_add(n))
            })
            .ok_or(crate::error::ServiceError::Budget("makeup_mask_overflow"))?;
        budget.try_acquire(crate::budget::BudgetKind::External, bytes)
    }
}

/// 供服务复用的已核对美妆附件，随预览／出票持有租约。
#[derive(Debug, Clone)]
pub struct MakeupAttachment {
    pub(crate) binding: MakeupBinding,
    #[allow(dead_code)]
    pub(crate) lease: Arc<BudgetLease>,
}

impl PartialEq for MakeupAttachment {
    fn eq(&self, other: &Self) -> bool {
        self.binding == other.binding
    }
}
