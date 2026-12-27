//! V3-11 · 固定颜色／亮度范围的确认覆盖对象（档库）。
//!
//! 与主体／天空对象同构，但**不按 `develop_key` 校验**（审阅 R2）：已确认范围覆盖
//! 按源指纹、S 尺寸、几何解释、对象版本与内容摘要核对，改显影后重开仍沿用原范围。
//! 生成时的显影前缀只作为候选追溯，不进读取校验。覆盖栅格按源格存 BLOB，空块在
//! 生成侧跳过（整张范围图仍是稠密小栅格，有硬上限）。

use std::sync::Arc;

use lumicraft_core::{
    CoverageMap, RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectBinding, RangeObjectRef,
};
use rusqlite::{OptionalExtension, params};

use super::variants::save_exact_variant_in;
use super::{
    Archive, ArchiveError, EditDocument, HistoryPosition, HistoryStepRecord, ImageVersions,
    SourceBinding, now_seconds,
};
use crate::error::ServiceError;

/// 只加表；已有照片行、方案指针与当前方案都不迁写。
pub(crate) const RANGE_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS range_object (
         object_id TEXT PRIMARY KEY,
         kind TEXT NOT NULL,
         schema INTEGER NOT NULL,
         source_hex TEXT NOT NULL,
         source_w INTEGER NOT NULL,
         source_h INTEGER NOT NULL,
         rect TEXT NOT NULL,
         width INTEGER NOT NULL,
         height INTEGER NOT NULL,
         content_id TEXT NOT NULL,
         geometry_interpretation INTEGER NOT NULL,
         object_version INTEGER NOT NULL,
         samples BLOB NOT NULL,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS range_object_source
         ON range_object (source_hex);";

/// 范围栅格长边硬上限（源格尺寸，与自动区同量级留余量）。
#[allow(
    clippy::cast_possible_truncation,
    reason = "上限为 2M，落在 usize 可表示范围内"
)]
const MAX_RANGE_SAMPLES: usize = lumicraft_core::RANGE_MAX_SAMPLES as usize;

/// 档库中一条固定范围对象（引用 + 规范样点）。
#[derive(Debug, Clone, PartialEq)]
pub struct StoredRangeObject {
    pub reference: RangeObjectRef,
    pub samples: Arc<[f32]>,
}

impl StoredRangeObject {
    #[must_use]
    pub fn new(reference: RangeObjectRef, coverage: &CoverageMap) -> Self {
        Self {
            reference,
            samples: Arc::from(coverage.samples()),
        }
    }

    /// 按引用与样点封装已核对附件；不检查显影键（审阅 R2）。
    ///
    /// # Errors
    ///
    /// 见 [`RangeObjectRef::validate`]。
    pub fn binding(&self) -> Result<RangeObjectBinding, lumicraft_core::AnalysisError> {
        let coverage = lumicraft_core::build_range_coverage(
            &self.reference,
            self.reference.width,
            self.reference.height,
            Arc::clone(&self.samples),
        )?;
        RangeObjectBinding::new(self.reference.clone(), coverage)
    }
}

fn decode_samples(blob: &[u8]) -> Result<Arc<[f32]>, ArchiveError> {
    if !blob.len().is_multiple_of(4) || blob.len() / 4 > MAX_RANGE_SAMPLES {
        return Err(ArchiveError::Write("range_object_length"));
    }
    let (words, _) = blob.as_chunks::<4>();
    let samples: Vec<f32> = words
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect();
    Ok(samples.into())
}

impl Archive {
    /// 写入前按读回规则核对对象自洽与限量（审阅 S1）：超限时拒绝写入而不是
    /// 落一条读不回的对象。复用 `binding()` 一次覆盖引用/覆盖的几何、版本、
    /// 内容摘要与样点合法性；超大栅格先按字节长度挡在分配之前。
    fn validate_for_write(object: &StoredRangeObject) -> Result<(), ArchiveError> {
        if object.reference.object_id.is_empty() || object.samples.is_empty() {
            return Err(ArchiveError::Write("range_object_empty"));
        }
        let count = u64::from(object.reference.width)
            .checked_mul(u64::from(object.reference.height))
            .ok_or(ArchiveError::Write("range_object_overflow"))?;
        if count > MAX_RANGE_SAMPLES as u64
            || object.samples.len() != usize::try_from(count).unwrap_or(usize::MAX)
        {
            return Err(ArchiveError::Write("range_object_length"));
        }
        object
            .binding()
            .map_err(|_| ArchiveError::Write("range_object_invalid"))?;
        Ok(())
    }

    /// 在已有事务里插入确认对象；主键重复直接失败，不覆盖旧对象。
    ///
    /// # Errors
    ///
    /// SQL 失败、对象不自洽/超限或对象已存在。
    pub(crate) fn insert_range_object_in(
        tx: &rusqlite::Transaction<'_>,
        object: &StoredRangeObject,
    ) -> Result<(), ArchiveError> {
        Self::validate_for_write(object)?;
        let rect = serde_json::to_string(&object.reference.rect)
            .map_err(|_| ArchiveError::Write("range_object_rect"))?;
        let mut bytes = Vec::with_capacity(object.samples.len() * 4);
        for value in object.samples.iter() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        tx.execute(
            "INSERT INTO range_object (
                 object_id, kind, schema, source_hex, source_w, source_h, rect,
                 width, height, content_id, geometry_interpretation, object_version,
                 samples, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                object.reference.object_id,
                object.reference.kind.as_str(),
                object.reference.schema,
                object.reference.source_hex,
                object.reference.source_size.0,
                object.reference.source_size.1,
                rect,
                object.reference.width,
                object.reference.height,
                object.reference.content_id,
                object.reference.geometry_interpretation,
                object.reference.object_version,
                bytes,
                now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("range_object_insert"))?;
        Ok(())
    }

    /// 仅写不可变范围对象（候选确认后、挂载组件前）；对象按内容寻址，重复主键即失败。
    /// 若用户随后未挂组件，对象只是无人引用的不可变条目，不产生错误成像。
    ///
    /// # Errors
    /// SQL、重复主键、封档或对象不合法。
    pub fn put_range_object(&self, object: &StoredRangeObject) -> Result<(), ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if object.reference.object_id.is_empty() || object.samples.is_empty() {
            return Err(ArchiveError::Write("range_object_empty"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("range_begin"))?;
        let result = Self::insert_range_object_in(&tx, object);
        match result {
            Ok(()) => {
                super::variants::commit_barrier(tx, self)?;
                Ok(())
            }
            Err(error) => Err(error),
        }
    }

    /// 事务保存：先写不可变范围对象，再条件写确切方案修订；
    /// 任一步失败整批回滚，不留虚假的完成状态。
    ///
    /// # Errors
    ///
    /// 方案头已被更新、对象写失败、存档封档或版本不合法。
    #[allow(
        clippy::too_many_arguments,
        reason = "确认写必须一次冻结源、修订、文档、版本与对象"
    )]
    pub fn save_range_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        object: &StoredRangeObject,
    ) -> Result<super::VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("range_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("range_begin"))?;
        let result = (|| {
            Self::insert_range_object_in(&tx, object)?;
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

    /// V4-16：一次事务同时提交确认范围对象、方案新修订与历史步骤／位置；
    /// 任一步失败整批回滚，不留下半途对象或虚假的完成状态。
    ///
    /// # Errors
    ///
    /// 封档、版本不配对、对象超限或坏对象、方案头已被更新或历史写入失败。
    #[allow(
        clippy::too_many_arguments,
        reason = "确认写必须一次冻结源、修订、文档、版本、对象与历史"
    )]
    pub fn save_range_adopt_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        object: &StoredRangeObject,
        history: Option<(&[HistoryStepRecord], &HistoryPosition)>,
    ) -> Result<super::VariantSave, ArchiveError> {
        self.save_range_adopt_confirmation_many(
            binding,
            variant_id,
            expected,
            revision,
            document,
            versions,
            std::slice::from_ref(object),
            history,
        )
    }

    /// V4-17：与 [`Self::save_range_adopt_confirmation`] 同一事务口径，但可一次写入多个
    /// 新增对象（本人边界、部位、保护等）；任一对象、方案头或历史写入失败整批回滚。
    ///
    /// # Errors
    ///
    /// 封档、对象为空、版本不配对、任一对象超限或坏对象、方案头已被更新或历史写入失败。
    #[allow(
        clippy::too_many_arguments,
        reason = "确认写必须一次冻结源、修订、文档、版本、多对象与历史"
    )]
    pub fn save_range_adopt_confirmation_many(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        objects: &[StoredRangeObject],
        history: Option<(&[HistoryStepRecord], &HistoryPosition)>,
    ) -> Result<super::VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if objects.is_empty() {
            return Err(ArchiveError::Write("range_object_empty"));
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("range_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("range_begin"))?;
        let result = (|| {
            for object in objects {
                Self::insert_range_object_in(&tx, object)?;
            }
            let saved = save_exact_variant_in(
                &tx, binding, variant_id, expected, revision, document, versions,
            )?;
            if let Some((steps, position)) = history {
                // 历史必须记在实际落库的方案 ID 上（首存时这里才生成方案 ID）。
                let resolved: String = tx
                    .query_row(
                        "SELECT variant_id FROM photo_edit WHERE photo_id = ?1",
                        params![saved.photo_id],
                        |row| row.get(0),
                    )
                    .map_err(|_| ArchiveError::Write("range_history_variant"))?;
                Self::write_history_in(
                    &tx,
                    binding,
                    &resolved,
                    saved.revision,
                    &saved.revision_token,
                    steps,
                    position,
                )?;
            }
            Ok(saved)
        })();
        match result {
            Ok(saved) => {
                super::variants::commit_barrier(tx, self)?;
                Ok(saved)
            }
            Err(error) => Err(error),
        }
    }

    /// 限量核对元数据与 BLOB 实长后读取样点；坏对象不产生大分配。
    ///
    /// # Errors
    ///
    /// SQL、字段、长度或几何不合法。
    #[allow(
        clippy::too_many_lines,
        reason = "读取、限量与解码按同一受约束顺序展开"
    )]
    pub fn load_range_object(
        &self,
        object_id: &str,
    ) -> Result<Option<StoredRangeObject>, ServiceError> {
        if object_id.is_empty() {
            return Ok(None);
        }
        let conn = self.connection()?;
        let meta = conn
            .query_row(
                "SELECT kind, schema, source_hex, source_w, source_h, rect,
                        width, height, content_id, geometry_interpretation, object_version,
                        length(samples)
                   FROM range_object WHERE object_id = ?1",
                params![object_id],
                |row| {
                    let kind: String = row.get(0)?;
                    let rect_text: String = row.get(5)?;
                    let rect: lumicraft_core::CoverageRect = serde_json::from_str(&rect_text)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?;
                    Ok((
                        kind,
                        (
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
                        ),
                        row.get::<_, i64>(11)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ServiceError::Fault("range_object_query"))?;
        let Some((kind_text, fields, blob_len)) = meta else {
            return Ok(None);
        };
        if blob_len <= 0 {
            return Err(ServiceError::Fault("range_object.empty"));
        }
        let kind = match kind_text.as_str() {
            "color" => RangeKind::Color,
            "luminance" => RangeKind::Luminance,
            // V3-14：自动选区覆盖对象按种类解析；未知种类 fail closed。
            text => lumicraft_core::AutoSelectKind::from_storage_kind(text)
                .map(RangeKind::Auto)
                .ok_or(ServiceError::Fault("range_object.kind"))?,
        };
        let (
            schema,
            source_hex,
            sw,
            sh,
            rect,
            width,
            height,
            content_id,
            geometry_interpretation,
            object_version,
        ) = fields;
        if schema != RANGE_OBJECT_SCHEMA_VERSION
            || width == 0
            || height == 0
            || rect.x0 >= rect.x1
            || rect.y0 >= rect.y1
            || rect.x1 > sw
            || rect.y1 > sh
        {
            return Err(ServiceError::Fault("range_object.geometry"));
        }
        let count = u64::from(width)
            .checked_mul(u64::from(height))
            .ok_or(ServiceError::Fault("range_object.overflow"))?;
        if count > MAX_RANGE_SAMPLES as u64
            || blob_len != i64::try_from(count * 4).unwrap_or(i64::MAX)
        {
            return Err(ServiceError::Fault("range_object.length"));
        }
        let blob: Vec<u8> = conn
            .query_row(
                "SELECT samples FROM range_object WHERE object_id = ?1",
                params![object_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ServiceError::Fault("range_object.read"))?
            .ok_or(ServiceError::Fault("range_object.missing"))?;
        let samples =
            decode_samples(&blob).map_err(|_| ServiceError::Fault("range_object.decode"))?;
        let reference = RangeObjectRef {
            object_id: object_id.to_string(),
            kind,
            schema,
            source_hex,
            source_size: (sw, sh),
            rect,
            width,
            height,
            content_id,
            geometry_interpretation,
            object_version,
        };
        Ok(Some(StoredRangeObject { reference, samples }))
    }

    /// 列出指定源的范围对象 ID（最新在前）；坏记录由读取侧逐条 fail closed，不静默修复。
    ///
    /// # Errors
    ///
    /// 档库不可用或查询失败。
    pub fn list_range_object_ids(&self, source_hex: &str) -> Result<Vec<String>, ArchiveError> {
        let conn = self.connection()?;
        let mut stmt = conn
            .prepare(
                "SELECT object_id FROM range_object WHERE source_hex = ?1
                 ORDER BY created_at DESC, object_id DESC",
            )
            .map_err(|_| ArchiveError::Write("range_object.list"))?;
        let rows = stmt
            .query_map(params![source_hex], |row| row.get::<_, String>(0))
            .map_err(|_| ArchiveError::Write("range_object.list"))?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|_| ArchiveError::Write("range_object.list"))?);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_core::{RANGE_GEOMETRY_VERSION, build_range_coverage};

    fn obj() -> StoredRangeObject {
        let reference = RangeObjectRef {
            object_id: "range-t1".to_string(),
            kind: RangeKind::Color,
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "abc".to_string(),
            source_size: (2, 1),
            rect: lumicraft_core::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 2,
                y1: 1,
            },
            width: 2,
            height: 1,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: 1,
        };
        let coverage = build_range_coverage(&reference, 2, 1, vec![1.0, 0.0].into()).unwrap();
        let mut reference = reference;
        reference.content_id = coverage.content_id().to_string();
        StoredRangeObject::new(reference, &coverage)
    }

    #[test]
    fn round_trip_and_binding() {
        let dir = std::env::temp_dir().join(format!(
            "lumicraft-range-obj-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let archive = Archive::open(&dir).unwrap();
        let object = obj();
        let mut conn = archive.connection().unwrap();
        let tx = conn.transaction().unwrap();
        Archive::insert_range_object_in(&tx, &object).unwrap();
        tx.commit().unwrap();
        drop(conn);

        let loaded = archive.load_range_object("range-t1").unwrap().unwrap();
        assert_eq!(loaded.reference, object.reference);
        assert!(loaded.binding().is_ok());
        drop(archive);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
