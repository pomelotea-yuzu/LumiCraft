//! V4-22/任务 10–11 · 选择性恢复中断裁决与归属不明的保留规则。
//!
//! 启动或重开时核对选择性恢复专用区域内的未决意图：只把能证明属于当前目标库实例且
//! 已写入回执的操作视为完成；文件已发布或已存在但缺少回执时保留并报待核对；目标库
//! 换代、路径不符或出现外部同名同字节文件时保留记录与文件，不自动清理。条件恢复后只
//! 删除能证明归属、内容未变且无档库引用的文件，普通档库操作不受影响。

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension as _, params};
use serde::Serialize;

use super::commit::SelectiveRestoreResult;
use super::publish::{PublishIntent, file_sha256};
use crate::{Archive, ServiceError};

/// 启动/重开核对后的一条恢复操作投影。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectiveRecoveryEntry {
    pub op_id: String,
    pub candidate_id: String,
    /// `committed` / `retry_pending` / `needs_review` / `cleaned`。
    pub status: String,
    pub reason: String,
    pub target_generation: String,
    pub current_generation: String,
    pub files_present: usize,
    pub files_missing: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<SelectiveRestoreResult>,
}

fn target_db_matches(workspace: &Path, intent_path: &str) -> bool {
    let current = workspace.join(crate::archive::DB_FILE_NAME);
    let Ok(current_canon) = std::fs::canonicalize(&current) else {
        return false;
    };
    let Ok(intent_canon) = std::fs::canonicalize(intent_path) else {
        return false;
    };
    current_canon == intent_canon
}

fn receipt_for(conn: &Connection, op_id: &str) -> Option<SelectiveRestoreResult> {
    let json: Option<String> = conn
        .query_row(
            "SELECT result_json FROM selective_restore_receipt WHERE op_id = ?1",
            params![op_id],
            |row| row.get(0),
        )
        .optional()
        .ok()
        .flatten();
    json.and_then(|text| serde_json::from_str(&text).ok())
}

fn is_referenced(conn: &Connection, role: &str, path: &Path) -> bool {
    match role {
        "original" => {
            use std::os::unix::ffi::OsStrExt;
            let bytes = path.as_os_str().as_bytes();
            let found: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM photo_source WHERE source_path = ?1
                     UNION SELECT 1 FROM photo_edit WHERE source_path = ?1 LIMIT 1",
                    params![bytes],
                    |row| row.get(0),
                )
                .optional()
                .ok()
                .flatten();
            found.is_some()
        }
        "lut" => {
            let text = path.to_string_lossy();
            let found: Option<i64> = conn
                .query_row(
                    "SELECT 1 FROM local_lut WHERE location <> '' AND instr(?1, location) > 0 LIMIT 1",
                    params![text],
                    |row| row.get(0),
                )
                .optional()
                .ok()
                .flatten();
            found.is_some()
        }
        // 其他受管对象默认按有引用保护，避免误删可复用素材。
        _ => true,
    }
}

/// 核对专用区域内全部未决意图；不删除或覆盖任何文件，只更新可确认完成的状态。
///
/// # Errors
///
/// 无当前档库或档库读取失败。
pub fn reconcile(
    workspace: &Path,
    archive: &Archive,
) -> Result<Vec<SelectiveRecoveryEntry>, ServiceError> {
    let current_generation = {
        let conn = archive
            .connection()
            .map_err(|_| ServiceError::Fault("selective.target_busy"))?;
        crate::archive::selective_store::library_generation(&conn)
            .map_err(|_| ServiceError::Fault("selective.target_generation"))?
    };
    let conn = archive
        .connection()
        .map_err(|_| ServiceError::Fault("selective.target_busy"))?;
    let mut entries = Vec::new();
    for mut intent in PublishIntent::list_pending(workspace) {
        if intent.status == "abandoned" {
            continue;
        }
        let owned_library = !intent.target_generation.is_empty()
            && intent.target_generation == current_generation
            && target_db_matches(workspace, &intent.target_db_path);
        if !owned_library {
            entries.push(entry_for(
                &intent,
                "needs_review",
                "ownership_uncertain",
                &current_generation,
                None,
            ));
            continue;
        }
        if let Some(result) = receipt_for(&conn, &intent.op_id) {
            if intent.status != "committed" {
                intent.status = "committed".to_string();
                let _ = intent.save(workspace);
            }
            entries.push(entry_for(
                &intent,
                "committed",
                "receipt_present",
                &current_generation,
                Some(result),
            ));
            continue;
        }
        // 无回执：核对文件是否已存在且内容一致；未记录发布却出现文件时按归属不明保留。
        let mut present = 0usize;
        let mut missing = 0usize;
        let mut conflict = false;
        let mut external_same_bytes = false;
        for file in &intent.files {
            let path = PathBuf::from(&file.final_path);
            if !path.exists() {
                missing += 1;
                continue;
            }
            match file_sha256(&path) {
                Some(sha) if sha.eq_ignore_ascii_case(&file.expected_sha256) => {
                    present += 1;
                    if !file.published && !file.reused && intent.status == "planned" {
                        external_same_bytes = true;
                    }
                }
                _ => conflict = true,
            }
        }
        let (status, reason) = if conflict {
            ("needs_review", "file_content_conflict")
        } else if external_same_bytes {
            ("needs_review", "unrecorded_same_bytes_file")
        } else if missing == 0 && present > 0 {
            ("retry_pending", "receipt_missing")
        } else if present > 0 {
            ("retry_pending", "files_partially_published")
        } else {
            ("retry_pending", "files_missing")
        };
        entries.push(entry_for(
            &intent,
            status,
            reason,
            &current_generation,
            None,
        ));
    }
    Ok(entries)
}

fn entry_for(
    intent: &PublishIntent,
    status: &str,
    reason: &str,
    current_generation: &str,
    result: Option<SelectiveRestoreResult>,
) -> SelectiveRecoveryEntry {
    let mut present = 0usize;
    let mut missing = 0usize;
    for file in &intent.files {
        if Path::new(&file.final_path).exists() {
            present += 1;
        } else {
            missing += 1;
        }
    }
    SelectiveRecoveryEntry {
        op_id: intent.op_id.clone(),
        candidate_id: intent.candidate_id.clone(),
        status: status.to_string(),
        reason: reason.to_string(),
        target_generation: intent.target_generation.clone(),
        current_generation: current_generation.to_string(),
        files_present: present,
        files_missing: missing,
        result,
    }
}

/// 条件恢复：仅当归属、目标代与文件内容可证明且未被档库引用时清理本次文件与意图；
/// 归属不明（换库、回代、路径不符、文件冲突）时保留记录与文件并回报待核对。
///
/// # Errors
///
/// 无当前档库、操作记录不存在或档库读取失败。
#[allow(clippy::too_many_lines)]
pub fn resolve_abandoned(
    workspace: &Path,
    archive: &Archive,
    op_id: &str,
) -> Result<SelectiveRecoveryEntry, ServiceError> {
    let current_generation = {
        let conn = archive
            .connection()
            .map_err(|_| ServiceError::Fault("selective.target_busy"))?;
        crate::archive::selective_store::library_generation(&conn)
            .map_err(|_| ServiceError::Fault("selective.target_generation"))?
    };
    let Some(mut intent) = PublishIntent::list_pending(workspace)
        .into_iter()
        .find(|intent| intent.op_id == op_id)
    else {
        return Err(ServiceError::Fault("selective.recovery_missing"));
    };
    let owned_library = !intent.target_generation.is_empty()
        && intent.target_generation == current_generation
        && target_db_matches(workspace, &intent.target_db_path);
    if !owned_library {
        return Ok(entry_for(
            &intent,
            "needs_review",
            "ownership_uncertain",
            &current_generation,
            None,
        ));
    }
    let conn = archive
        .connection()
        .map_err(|_| ServiceError::Fault("selective.target_busy"))?;
    if let Some(result) = receipt_for(&conn, &intent.op_id) {
        return Ok(entry_for(
            &intent,
            "committed",
            "receipt_present",
            &current_generation,
            Some(result),
        ));
    }
    let mut conflict = false;
    let mut unrecorded = false;
    for file in &intent.files {
        let path = PathBuf::from(&file.final_path);
        if !path.exists() {
            continue;
        }
        match file_sha256(&path) {
            Some(sha) if sha.eq_ignore_ascii_case(&file.expected_sha256) => {
                if !file.published && !file.reused && intent.status == "planned" {
                    unrecorded = true;
                }
            }
            _ => conflict = true,
        }
    }
    if conflict {
        return Ok(entry_for(
            &intent,
            "needs_review",
            "file_content_conflict",
            &current_generation,
            None,
        ));
    }
    if unrecorded {
        return Ok(entry_for(
            &intent,
            "needs_review",
            "unrecorded_same_bytes_file",
            &current_generation,
            None,
        ));
    }
    let mut removed = 0usize;
    let mut preserved = 0usize;
    for file in &intent.files {
        let path = PathBuf::from(&file.final_path);
        if !path.exists() {
            continue;
        }
        let matches =
            file_sha256(&path).is_some_and(|sha| sha.eq_ignore_ascii_case(&file.expected_sha256));
        if !matches || is_referenced(&conn, &file.role, &path) {
            preserved += 1;
            continue;
        }
        if std::fs::remove_file(&path).is_ok() {
            removed += 1;
        } else {
            preserved += 1;
        }
    }
    if preserved > 0 {
        return Ok(entry_for(
            &intent,
            "needs_review",
            "file_preserved",
            &current_generation,
            None,
        ));
    }
    intent.status = "abandoned".to_string();
    let _ = intent.save(workspace);
    let _ = removed;
    Ok(SelectiveRecoveryEntry {
        op_id: intent.op_id.clone(),
        candidate_id: intent.candidate_id.clone(),
        status: "cleaned".to_string(),
        reason: "abandoned_owned_files_removed".to_string(),
        target_generation: intent.target_generation.clone(),
        current_generation,
        files_present: 0,
        files_missing: 0,
        result: None,
    })
}
