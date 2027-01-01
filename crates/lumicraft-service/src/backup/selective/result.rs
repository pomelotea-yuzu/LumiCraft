//! V4-22/任务 12 · 恢复结果查询与按目标 ID 打开结果。

use std::os::unix::ffi::OsStrExt;

use rusqlite::{Connection, OptionalExtension as _};
use serde::{Deserialize, Serialize};

use super::commit::SelectiveRestoreResult;
use crate::{ServiceError, archive};

/// 按恢复结果打开目标对象的请求。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectiveOpenResultReq {
    /// `photo` 或 `layout`。
    pub target_kind: String,
    pub target_id: String,
    #[serde(default)]
    pub target_variant_id: Option<String>,
    #[serde(default)]
    pub target_revision: Option<u64>,
    #[serde(default)]
    pub abandon_unsaved: bool,
}

/// 打开结果：可核实的目标对象身份；实际工作区切换沿用桌面壳既有入口。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectiveOpenResult {
    pub target_kind: String,
    pub target_id: String,
    pub opened: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout_asset_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 列出档库内全部选择性恢复回执（按时间倒序）；旧代回执保留为历史记录。
///
/// # Errors
///
/// SQL 失败。
pub fn list_results(conn: &Connection) -> Result<Vec<SelectiveRestoreResult>, ServiceError> {
    let mut stmt = conn
        .prepare(
            "SELECT result_json FROM selective_restore_receipt
              ORDER BY created_at DESC, op_id ASC",
        )
        .map_err(|_| ServiceError::Fault("selective.results_read"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|_| ServiceError::Fault("selective.results_read"))?;
    let mut out = Vec::new();
    for row in rows {
        let text = row.map_err(|_| ServiceError::Fault("selective.results_read"))?;
        if let Ok(result) = serde_json::from_str::<SelectiveRestoreResult>(&text) {
            out.push(result);
        }
    }
    Ok(out)
}

/// 解析目标照片方案的确切绑定与修订（按目标方案 ID）。
///
/// # Errors
///
/// SQL 失败或目标方案不存在。
pub fn resolve_photo_target(
    conn: &Connection,
    variant_id: &str,
    expected_revision: Option<u64>,
) -> Result<Option<(String, String, u64)>, ServiceError> {
    let row: Option<(Vec<u8>, String, i64)> = conn
        .query_row(
            "SELECT source_path, source_sha256, revision FROM photo_edit
              WHERE variant_id = ?1 ORDER BY photo_id DESC LIMIT 1",
            rusqlite::params![variant_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| ServiceError::Fault("selective.result_read"))?;
    let Some((path, sha, revision)) = row else {
        return Ok(None);
    };
    let revision = u64::try_from(revision.max(0)).unwrap_or(0);
    if expected_revision.is_some_and(|expected| expected != revision) {
        return Ok(None);
    }
    let path = std::path::PathBuf::from(std::ffi::OsStr::from_bytes(&path))
        .to_string_lossy()
        .to_string();
    Ok(Some((path, sha, revision)))
}

/// 检查目标排版作品存在并返回其实际修订。
///
/// # Errors
///
/// 档库读取失败。
pub fn resolve_layout_target(
    archive: &archive::Archive,
    asset_id: &str,
) -> Result<Option<u64>, ServiceError> {
    let record = archive
        .load_layout_asset(asset_id)
        .map_err(|_| ServiceError::Fault("selective.result_read"))?;
    Ok(record
        .filter(|record| record.kind == archive::LayoutAssetKind::Work)
        .map(|record| record.revision))
}
