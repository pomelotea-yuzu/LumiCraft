//! C21 · 有版本的确认深度对象（档库）。
//!
//! 对象本体（u16 深度 + u8 引导亮度的规范栅格）与方案引用在同一事务落定；
//! 读取时按 `rect` 精确 BLOB 实长、checked 乘法预租、内容摘要与版本核对，
//! 不靠引用别名、不重新推理、不把坏栅格退化成平面深度。

use std::sync::Arc;

use lumicraft_core::{
    DEPTH_MAX_SIDE, DEPTH_OBJECT_VERSION, DepthObjectRef, ImageVersions, LensBlurRef,
};
use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, EditDocument, SourceBinding, VariantSave, now_seconds};
use crate::archive::variants::save_exact_variant_in;

/// 只加表；已有照片行、方案指针和当前方案都不迁写。
pub(crate) const DEPTH_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS depth_object (
         object_id TEXT PRIMARY KEY,
         version INTEGER NOT NULL,
         interpretation INTEGER NOT NULL,
         model_signature TEXT NOT NULL,
         source_hex TEXT NOT NULL,
         develop_key TEXT NOT NULL,
         source_w INTEGER NOT NULL,
         source_h INTEGER NOT NULL,
         rect TEXT NOT NULL,
         content_hex TEXT NOT NULL,
         cells INTEGER NOT NULL,
         raster BLOB NOT NULL,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS depth_object_source
         ON depth_object (source_hex, develop_key);";

/// 栅格字节上限：518×518×3，留一倍余量给未来细分格规格。
const MAX_DEPTH_BYTES: usize = 2 * (DEPTH_MAX_SIDE as usize) * (DEPTH_MAX_SIDE as usize) * 3;

/// 一条确认深度对象：元数据 + 规范栅格字节。
#[derive(Debug, Clone, PartialEq)]
pub struct StoredDepthObject {
    pub reference: DepthObjectRef,
    /// 每格 3 字节：u16 小端深度码 + u8 SDR 线性亮度引导。
    pub raster: Arc<[u8]>,
}

impl StoredDepthObject {
    /// 从元数据与栅格字节构造，按 checked 实长校验；内容摘要由调用方写入 `content_hex`。
    ///
    /// # Errors
    ///
    /// 元数据非法或栅格实长不符时返回错误。
    pub fn new(reference: DepthObjectRef, raster: Arc<[u8]>) -> Result<Self, ArchiveError> {
        reference
            .validate()
            .map_err(|_| ArchiveError::Write("depth_object_meta"))?;
        let expected = reference
            .byte_len()
            .ok_or(ArchiveError::Write("depth_object_overflow"))?;
        if expected > MAX_DEPTH_BYTES as u64 || raster.len() as u64 != expected {
            return Err(ArchiveError::Write("depth_object_length"));
        }
        if lumicraft_core::digest_bytes(&raster) != reference.content_hex {
            return Err(ArchiveError::Write("depth_object_digest"));
        }
        Ok(Self { reference, raster })
    }

    /// 核对方案期望引用：解释、源与显影键必须一致。
    ///
    /// # Errors
    ///
    /// 绑定或解释不符时返回错误。
    pub fn binding(&self, expected: &LensBlurRef) -> Result<(), ArchiveError> {
        self.reference
            .matches(expected)
            .map_err(|_| ArchiveError::Write("depth_object_binding"))
    }
}

impl Archive {
    /// 在已有事务里插入确认深度对象；主键重复直接失败，不覆盖旧对象。
    pub(crate) fn insert_depth_in(
        tx: &rusqlite::Transaction<'_>,
        object: &StoredDepthObject,
    ) -> Result<(), ArchiveError> {
        let rect = serde_json::to_string(&object.reference.rect)
            .map_err(|_| ArchiveError::Write("depth_object_rect"))?;
        let cells = object
            .reference
            .cell_count()
            .ok_or(ArchiveError::Write("depth_object_overflow"))?;
        tx.execute(
            "INSERT INTO depth_object (
                 object_id, version, interpretation, model_signature, source_hex, develop_key,
                 source_w, source_h, rect, content_hex, cells, raster, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                object.reference.object_id,
                object.reference.version,
                object.reference.interpretation,
                object.reference.model_signature,
                object.reference.source_hex,
                object.reference.develop_key,
                object.reference.source_width,
                object.reference.source_height,
                rect,
                object.reference.content_hex,
                i64::try_from(cells).map_err(|_| ArchiveError::Write("depth_object_overflow"))?,
                object.raster.as_ref(),
                now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("depth_object_insert"))?;
        Ok(())
    }

    /// 一次事务同时提交确认深度对象与方案新修订；任一失败都不发布内存头。
    ///
    /// # Errors
    ///
    /// 封档、版本不配对、坏段、对象写失败或方案头已被更新时返回错误。
    #[allow(clippy::too_many_arguments)]
    pub fn save_lens_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        object: &StoredDepthObject,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("lens_document_version"));
        }
        // 坏段先拒绝再判旁路：未知版本即使全关也不得写入伪装成空方案（D2）。
        if let Some(slot) = document.lens_blur.as_ref()
            && slot.validate().is_err()
        {
            return Err(ArchiveError::Write("lens_segment_invalid"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("lens_begin"))?;
        let result = (|| {
            Self::insert_depth_in(&tx, object)?;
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

    /// 读取一条确认深度对象；坏行只返回明确错误，不当成空或平面深度。
    ///
    /// # Errors
    ///
    /// SQL、字段、实长、摘要或版本不合法。
    pub fn load_depth_object(
        &self,
        object_id: &str,
    ) -> Result<Option<StoredDepthObject>, ArchiveError> {
        let conn = self.connection()?;
        let row = conn
            .query_row(
                "SELECT version, interpretation, model_signature, source_hex, develop_key,
                        source_w, source_h, rect, content_hex, cells, raster
                   FROM depth_object WHERE object_id = ?1",
                params![object_id],
                |row| {
                    let rect_text: String = row.get(7)?;
                    let rect: lumicraft_core::CoverageRect = serde_json::from_str(&rect_text)
                        .map_err(|_| rusqlite::Error::InvalidQuery)?;
                    let raster: Vec<u8> = row.get(10)?;
                    let cells: i64 = row.get(9)?;
                    Ok((
                        (
                            row.get(0)?,
                            row.get(1)?,
                            row.get(2)?,
                            row.get(3)?,
                            row.get(4)?,
                            row.get(5)?,
                            row.get(6)?,
                            rect,
                            row.get(8)?,
                            cells,
                        ),
                        raster,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("depth_object_query"))?;
        let Some((
            (
                version,
                interpretation,
                model_signature,
                source_hex,
                develop_key,
                sw,
                sh,
                rect,
                content_hex,
                cells,
            ),
            raster,
        )) = row
        else {
            return Ok(None);
        };
        let reference = DepthObjectRef {
            object_id: object_id.to_string(),
            version,
            interpretation,
            model_signature,
            source_hex,
            develop_key,
            source_width: sw,
            source_height: sh,
            rect,
            content_hex,
        };
        reference
            .validate()
            .map_err(|_| ArchiveError::Write("depth_object_meta"))?;
        let expected_cells = reference
            .cell_count()
            .ok_or(ArchiveError::Write("depth_object_overflow"))?;
        if u64::try_from(cells).map_err(|_| ArchiveError::Write("depth_object_cells"))?
            != expected_cells
        {
            return Err(ArchiveError::Write("depth_object_cells"));
        }
        let expected_len = reference
            .byte_len()
            .ok_or(ArchiveError::Write("depth_object_overflow"))?;
        if expected_len > MAX_DEPTH_BYTES as u64 || raster.len() as u64 != expected_len {
            return Err(ArchiveError::Write("depth_object_length"));
        }
        if lumicraft_core::digest_bytes(&raster) != reference.content_hex {
            return Err(ArchiveError::Write("depth_object_digest"));
        }
        // V4-15：v2 新解释深度对象与 v1 旧对象同表存储，按版本与解释字段区分。
        if version != DEPTH_OBJECT_VERSION && version != lumicraft_core::DEPTH_OBJECT_VERSION_V2 {
            return Err(ArchiveError::Write("depth_object_version"));
        }
        Ok(Some(StoredDepthObject {
            reference,
            raster: Arc::from(raster),
        }))
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        reason = "测试数据构造的有界字节填充"
    )]
    use super::*;
    use lumicraft_core::CoverageRect;

    fn make_object() -> StoredDepthObject {
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 8,
            y1: 6,
        };
        // 8×6×3 = 144 字节，前两字节每格深度码、第三字节引导亮度
        let raster: Vec<u8> = (0..(8usize * 6 * 3)).map(|i| (i % 251) as u8).collect();
        let content_hex = lumicraft_core::digest_bytes(&raster);
        let reference = DepthObjectRef {
            object_id: "o1".into(),
            version: DEPTH_OBJECT_VERSION,
            interpretation: 1,
            model_signature: "dadiv2s.f16.r1".into(),
            source_hex: "aa".into(),
            develop_key: "bb".into(),
            source_width: 100,
            source_height: 100,
            rect,
            content_hex,
        };
        StoredDepthObject::new(reference, Arc::from(raster)).unwrap()
    }

    #[test]
    fn object_new_checks_length_and_digest() {
        let obj = make_object();
        assert_eq!(obj.raster.len(), 8 * 6 * 3);
        let mut bad = obj.reference.clone();
        bad.content_hex = "00".into();
        let raster = Arc::from(Vec::from(obj.raster.as_ref()));
        assert!(StoredDepthObject::new(bad, raster).is_err());
    }

    #[test]
    fn object_binding_checks_interpretation_and_source() {
        let obj = make_object();
        let expected = LensBlurRef {
            object_id: "o1".into(),
            interpretation: 1,
            focus_x: 0.5,
            focus_y: 0.5,
            focus_depth: 0.5,
            enabled: true,
            strength_percent: 50,
            source_hex: "aa".into(),
            develop_key: "bb".into(),
        };
        assert!(obj.binding(&expected).is_ok());
        let mut wrong = expected.clone();
        wrong.develop_key = "cc".into();
        assert!(obj.binding(&wrong).is_err());
        let mut wrong = expected;
        wrong.interpretation = 2;
        assert!(obj.binding(&wrong).is_err());
    }
}
