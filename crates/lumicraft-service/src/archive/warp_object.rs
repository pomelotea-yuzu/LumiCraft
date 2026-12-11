//! C16 · 有版本的确认形变对象（档库 v7）。
//!
//! 对象本体只存规范锚点与版本化绑定；五个控制值与手动笔迹是可编辑值，随确切方案
//! 存在文档槽里。读取时按期望引用核对源、显影与上游人物对象，不由对象自证；
//! 解析出的几何与槽编辑值在窄入口合成执行用的形变绑定，不重新推理。

use lumicraft_core::{
    ImageVersions, WARP_OPERATOR_VERSION, WarpBinding, WarpObject, WarpRef, digest,
};
use rusqlite::{OptionalExtension, params};

use super::{Archive, ArchiveError, EditDocument, SourceBinding, VariantSave};
use crate::archive::variants::save_exact_variant_in;

/// 形变对象记录的存档 schema。
pub const WARP_OBJECT_SCHEMA_VERSION: u32 = 1;

/// 只加表；已有照片行、方案指针、人物、LUT 与皮肤对象都不迁写。
pub(crate) const WARP_SCHEMA_SQL: &str = "CREATE TABLE IF NOT EXISTS warp_object (
         object_id TEXT PRIMARY KEY,
         schema INTEGER NOT NULL,
         interpretation INTEGER NOT NULL,
         source_hex TEXT NOT NULL,
         develop_key TEXT NOT NULL,
         source_w INTEGER NOT NULL,
         source_h INTEGER NOT NULL,
         person_object_id TEXT NOT NULL,
         person_content_id TEXT NOT NULL,
         content_id TEXT NOT NULL,
         object_json TEXT NOT NULL,
         created_at INTEGER NOT NULL
     );
     CREATE INDEX IF NOT EXISTS warp_object_source
         ON warp_object (source_hex, develop_key);";

/// 从确认对象派生的期望引用：对象不能自证，绑定由调用方按确切方案给出。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarpExpectedRef {
    pub object_id: String,
    pub interpretation: u32,
    pub source_hex: String,
    pub develop_key: String,
    pub person_object_id: String,
    pub person_content_id: String,
}

/// 有版本的确认形变对象（几何本体），控制值与笔迹保持中性。
#[derive(Debug, Clone, PartialEq)]
pub struct StoredWarpObject {
    pub expected: WarpExpectedRef,
    /// 已确认几何：锚点、支撑与保护形状；控制值／笔迹恒为中性。
    pub object: WarpObject,
    /// 确认时的实际源尺寸。
    pub source_size: (u32, u32),
    /// 中性几何本体的内容摘要。
    pub content_id: String,
}

impl StoredWarpObject {
    /// 从确认几何构造存档对象。传入对象的控制值／笔迹会被清成中性，
    /// 因为可编辑值随槽走，不写死在确认对象里。
    #[must_use]
    pub fn new(
        object_id: &str,
        object: &WarpObject,
        source_hex: &str,
        develop_key: &str,
        source_size: (u32, u32),
        person_object_id: &str,
        person_content_id: &str,
    ) -> Self {
        let mut canonical_object = object.clone();
        canonical_object.controls = [0.0; lumicraft_core::WARP_FEATURE_COUNT];
        canonical_object.strokes.clear();
        let content_id = content_digest(&canonical_object);
        Self {
            expected: WarpExpectedRef {
                object_id: object_id.to_string(),
                interpretation: canonical_object.interpretation,
                source_hex: source_hex.to_string(),
                develop_key: develop_key.to_string(),
                person_object_id: person_object_id.to_string(),
                person_content_id: person_content_id.to_string(),
            },
            object: canonical_object,
            source_size,
            content_id,
        }
    }
}

fn content_digest(object: &WarpObject) -> String {
    digest(&object.canonical())
}

impl Archive {
    /// 在已有事务里插入确认对象；主键重复直接失败，不覆盖旧对象。
    ///
    /// # Errors
    /// SQL 失败、对象序列化失败或对象已存在。
    pub(crate) fn insert_warp_object_in(
        tx: &rusqlite::Transaction<'_>,
        stored: &StoredWarpObject,
    ) -> Result<(), ArchiveError> {
        let json = serde_json::to_string(&stored.object)
            .map_err(|_| ArchiveError::Write("warp_object_json"))?;
        tx.execute(
            "INSERT INTO warp_object (
                 object_id, schema, interpretation, source_hex, develop_key,
                 source_w, source_h, person_object_id, person_content_id,
                 content_id, object_json, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                stored.expected.object_id,
                WARP_OBJECT_SCHEMA_VERSION,
                stored.expected.interpretation,
                stored.expected.source_hex,
                stored.expected.develop_key,
                stored.source_size.0,
                stored.source_size.1,
                stored.expected.person_object_id,
                stored.expected.person_content_id,
                stored.content_id,
                json,
                super::now_seconds(),
            ],
        )
        .map_err(|_| ArchiveError::Write("warp_object_insert"))?;
        Ok(())
    }

    fn load_warp_object(&self, object_id: &str) -> Result<Option<StoredWarpObject>, ArchiveError> {
        if object_id.is_empty() {
            return Ok(None);
        }
        let guard = self.connection()?;
        let row = guard
            .query_row(
                "SELECT schema, interpretation, source_hex, develop_key, source_w, source_h,
                        person_object_id, person_content_id, content_id, object_json
                 FROM warp_object WHERE object_id = ?1",
                params![object_id],
                |row| {
                    Ok((
                        row.get::<_, u32>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, u32>(4)?,
                        row.get::<_, u32>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, String>(7)?,
                        row.get::<_, String>(8)?,
                        row.get::<_, String>(9)?,
                    ))
                },
            )
            .optional()
            .map_err(|_| ArchiveError::Write("warp_object_load"))?;
        let Some(row) = row else { return Ok(None) };
        if row.0 != WARP_OBJECT_SCHEMA_VERSION || row.1 != WARP_OPERATOR_VERSION {
            return Err(ArchiveError::Write("warp_object_version"));
        }
        let object: WarpObject =
            serde_json::from_str(&row.9).map_err(|_| ArchiveError::Write("warp_object_decode"))?;
        // 对象必须保持中性几何本体，控制值／笔迹不得写进已确认对象。
        if object.controls.iter().any(|v| *v != 0.0) || !object.strokes.is_empty() {
            return Err(ArchiveError::Write("warp_object_noncanonical"));
        }
        if content_digest(&object) != row.8 {
            return Err(ArchiveError::Write("warp_object_content"));
        }
        Ok(Some(StoredWarpObject {
            expected: WarpExpectedRef {
                object_id: object_id.to_string(),
                interpretation: row.1,
                source_hex: row.2,
                develop_key: row.3,
                person_object_id: row.6,
                person_content_id: row.7,
            },
            object,
            source_size: (row.4, row.5),
            content_id: row.8,
        }))
    }

    /// 按期望引用解析确认形变对象；对象不可自证，字段逐一比对。
    ///
    /// # Errors
    /// 对象缺失、损坏、版本或输入绑定不符。
    pub fn resolve_warp_binding(
        &self,
        object_id: &str,
        expected: &WarpExpectedRef,
    ) -> Result<StoredWarpObject, ArchiveError> {
        let stored = self
            .load_warp_object(object_id)?
            .ok_or(ArchiveError::Write("warp_object_missing"))?;
        if &stored.expected != expected || stored.source_size == (0, 0) {
            return Err(ArchiveError::Write("warp_object_mismatch"));
        }
        Ok(stored)
    }

    /// 确认对象与确切方案在同一条件事务落定，成功后才发布修订。
    ///
    /// # Errors
    /// 档库封存、版本不配对、条件写失败或对象已存在。
    #[allow(
        clippy::too_many_arguments,
        reason = "条件事务需要完整的方案身份与对象"
    )]
    pub fn save_warp_confirmation(
        &self,
        binding: &SourceBinding,
        variant_id: Option<&str>,
        expected: Option<u64>,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        object: &StoredWarpObject,
    ) -> Result<VariantSave, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if revision == 0 || !versions.accepts_document_schema(document.schema) {
            return Err(ArchiveError::Write("warp_document_version"));
        }
        let mut guard = self.connection()?;
        let conn: &mut rusqlite::Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("warp_begin"))?;
        let result = (|| {
            Self::insert_warp_object_in(&tx, object)?;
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

/// 供服务按确切槽编辑值合成的形变绑定。
///
/// 几何来自已确认对象，控制值与笔迹来自当前方案槽；期望引用按实际源与显影派生，
/// 不能由存档对象自证。
#[must_use]
pub fn assemble_warp_binding(
    stored: &StoredWarpObject,
    slot: &lumicraft_core::WarpSlot,
    source_hex: &str,
    develop_key: &str,
) -> WarpBinding {
    let mut object = stored.object.clone();
    object.controls = slot.controls;
    object.strokes.clone_from(&slot.strokes);
    let reference = WarpRef {
        object_id: stored.expected.object_id.clone(),
        interpretation: stored.expected.interpretation,
        person_object_id: stored.expected.person_object_id.clone(),
        source_hex: source_hex.to_string(),
        develop_key: develop_key.to_string(),
    };
    WarpBinding::new(object, reference)
}
