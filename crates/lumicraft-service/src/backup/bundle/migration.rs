//! V3-27 · 完整备份恢复后的冻结队列迁移：持久暂停、逐行核对与目标确认。
//!
//! 恢复候选库落地后，照片与排版冻结队列先写入持久暂停记录（逐批次、逐行分类与
//! 新尝试身份）。已完成的保留且不自动调度；有旧尝试且文件与凭据吻合的行归入已完成
//! （补结算）；无法确定的行继续待核对；未开始或已证实未发布的行只有在用户确认新
//! 目标目录后才恢复派工，并沿用行身份与冻结规格。

#![allow(clippy::too_many_lines)]

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use super::BundleError;
use super::queue_migration::{FrozenRow, MigrationClass, MigrationOptions, classify};

/// 迁移暂停记录文件名（位于档库所在工作区，随库位切换保留）。
pub const MIGRATION_FILE: &str = ".v327-queue-migration.json";
/// 迁移暂停记录格式版本。
pub const MIGRATION_STATE_SCHEMA: u32 = 1;

/// 一行冻结输入的迁移决策（含重开核对与目标确认所需的冻结规格）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationRow {
    pub row_id: String,
    pub ordinal: u32,
    pub class: MigrationClass,
    pub new_attempt: bool,
    pub attempt_id: String,
    pub reason: String,
    pub file_name: String,
    /// 冻结的预期摘要（排版冻结行写盘前已记录）；用于重开核对已发布文件。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    /// 旧发布凭据键（照片队列发布账本键）；用于核对已发布未结算行。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_attempt_key: Option<String>,
}

/// 一个冻结批次（照片导出队列或排版出片票）的迁移暂停记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationBatch {
    /// "photo" 或 "layout"。
    pub queue_kind: String,
    pub batch_id: String,
    pub old_target: String,
    pub paused: bool,
    /// 用户确认后的新目标目录（未确认为 None）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_dir: Option<String>,
    pub rows: Vec<MigrationRow>,
}

/// 持久化的迁移暂停状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationState {
    pub schema: u32,
    pub op_id: String,
    pub batches: Vec<MigrationBatch>,
}

impl MigrationState {
    /// 找到指定批次的暂停记录。
    #[must_use]
    pub fn batch(&self, queue_kind: &str, batch_id: &str) -> Option<&MigrationBatch> {
        self.batches
            .iter()
            .find(|b| b.queue_kind == queue_kind && b.batch_id == batch_id)
    }

    /// 可变查找指定批次。
    pub fn batch_mut(&mut self, queue_kind: &str, batch_id: &str) -> Option<&mut MigrationBatch> {
        self.batches
            .iter_mut()
            .find(|b| b.queue_kind == queue_kind && b.batch_id == batch_id)
    }
}

fn file_sha256(path: &Path) -> Option<String> {
    crate::backup::file_sha256(path)
        .ok()
        .map(|s| s.to_ascii_lowercase())
}

fn layout_has_matching_artifact(
    ticket: &crate::layout_ticket::LayoutTicket,
    row: &crate::layout_ticket::LayoutTicketRow,
) -> bool {
    let Some(expected) = row.sha256.as_deref() else {
        return false;
    };
    let path = PathBuf::from(&ticket.target_dir).join(&row.file_name);
    file_sha256(&path).is_some_and(|actual| actual == expected.to_ascii_lowercase())
}

fn photo_has_matching_artifact(workspace: &Path, item: &crate::archive::QueueItem) -> bool {
    let Some(key) = item.journal_key.as_deref() else {
        return false;
    };
    let journal = lumicraft_io::PublishJournal::new(workspace);
    match journal.intent(key) {
        Ok(Some(intent)) => {
            !matches!(
                journal.terminal(key),
                Some(lumicraft_io::PublishSettlement::NotPublished(_))
            ) && journal.verify_target(&intent)
        }
        _ => false,
    }
}

/// 从刚恢复（或待恢复）的候选快照与工作区收集迁移暂停状态。
///
/// # Errors
/// 快照不可读、记录损坏或分类输入非法。
pub fn collect_migration_state(
    snapshot: &Path,
    workspace: &Path,
    op_id: &str,
    attempt_prefix: &str,
) -> Result<MigrationState, BundleError> {
    let conn = Connection::open_with_flags(
        snapshot,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )
    .map_err(|_| BundleError::Scan("migration_open"))?;
    let mut batches = Vec::new();
    let mut seq = 1_u64;

    // 排版出片票。
    let mut stmt = conn
        .prepare("SELECT batch_id, payload FROM layout_ticket WHERE state != 'finished'")
        .map_err(|_| BundleError::Scan("migration_layout_prepare"))?;
    let tickets: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| BundleError::Scan("migration_layout_query"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| BundleError::Scan("migration_layout_row"))?;
    drop(stmt);
    for (_batch_id, payload) in tickets {
        let ticket: crate::layout_ticket::LayoutTicket = serde_json::from_str(&payload)
            .map_err(|_| BundleError::Scan("migration_layout_json"))?;
        let mut frozen = Vec::with_capacity(ticket.rows.len());
        for row in &ticket.rows {
            use crate::layout_ticket::RowState;
            let has_completion_record = row.state == RowState::Published;
            let old_attempt = if matches!(
                row.state,
                RowState::Running | RowState::Failed | RowState::NeedsReconcile
            ) || row.attempt > 0
            {
                Some(format!(
                    "layout:{}:{}:{}",
                    ticket.batch_id,
                    row.row_id,
                    row.attempt.max(1)
                ))
            } else {
                None
            };
            let has_matching_artifact = !has_completion_record
                && old_attempt.is_some()
                && layout_has_matching_artifact(&ticket, row);
            frozen.push(FrozenRow {
                row_id: row.row_id.clone(),
                ordinal: row.ordinal,
                state: "frozen",
                old_attempt,
                has_completion_record,
                has_matching_artifact,
                inputs_available: true,
            });
        }
        let decisions = classify(
            &frozen,
            &MigrationOptions {
                attempt_prefix: format!("{attempt_prefix}-layout-{}", ticket.batch_id),
                seq_start: seq,
            },
        );
        seq += ticket.rows.len() as u64;
        let rows = decisions
            .into_iter()
            .zip(ticket.rows.iter())
            .map(|(decision, row)| MigrationRow {
                row_id: decision.row_id,
                ordinal: decision.ordinal,
                class: decision.class,
                new_attempt: decision.new_attempt,
                attempt_id: decision.attempt_id,
                reason: decision.reason.to_string(),
                file_name: row.file_name.clone(),
                sha256: row.sha256.clone(),
                old_attempt_key: if decision.class == MigrationClass::VerifiedPublished {
                    frozen
                        .iter()
                        .find(|f| f.row_id == row.row_id)
                        .and_then(|f| f.old_attempt.clone())
                } else {
                    None
                },
            })
            .collect();
        batches.push(MigrationBatch {
            queue_kind: "layout".to_string(),
            batch_id: ticket.batch_id.clone(),
            old_target: ticket.target_dir.clone(),
            paused: true,
            target_dir: None,
            rows,
        });
    }

    // 照片导出队列。
    let mut stmt = conn
        .prepare("SELECT batch_id, payload FROM export_queue WHERE state != 'finished'")
        .map_err(|_| BundleError::Scan("migration_queue_prepare"))?;
    let records: Vec<(String, String)> = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| BundleError::Scan("migration_queue_query"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| BundleError::Scan("migration_queue_row"))?;
    drop(stmt);
    for (_batch_id, payload) in records {
        let record: crate::archive::ExportQueueRecord = serde_json::from_str(&payload)
            .map_err(|_| BundleError::Scan("migration_queue_json"))?;
        let mut frozen = Vec::with_capacity(record.items.len());
        for item in &record.items {
            use crate::archive::QueueItemState;
            let has_completion_record = item.state == QueueItemState::Published;
            let old_attempt = item.journal_key.clone().or_else(|| {
                matches!(item.state, QueueItemState::NeedsReconcile)
                    .then(|| format!("photo:{}:{}", record.batch_id, item.identity()))
            });
            let has_matching_artifact = !has_completion_record
                && old_attempt.is_some()
                && photo_has_matching_artifact(workspace, item);
            frozen.push(FrozenRow {
                row_id: item.identity().to_string(),
                ordinal: item.ordinal,
                state: "frozen",
                old_attempt,
                has_completion_record,
                has_matching_artifact,
                inputs_available: true,
            });
        }
        let decisions = classify(
            &frozen,
            &MigrationOptions {
                attempt_prefix: format!("{attempt_prefix}-photo-{}", record.batch_id),
                seq_start: seq,
            },
        );
        seq += record.items.len() as u64;
        let rows = decisions
            .into_iter()
            .zip(record.items.iter())
            .map(|(decision, item)| {
                let verified_key = (decision.class == MigrationClass::VerifiedPublished)
                    .then(|| item.journal_key.clone())
                    .flatten();
                MigrationRow {
                    row_id: decision.row_id,
                    ordinal: decision.ordinal,
                    class: decision.class,
                    new_attempt: decision.new_attempt,
                    attempt_id: decision.attempt_id,
                    reason: decision.reason.to_string(),
                    file_name: item.file_name.clone(),
                    sha256: None,
                    old_attempt_key: verified_key,
                }
            })
            .collect();
        batches.push(MigrationBatch {
            queue_kind: "photo".to_string(),
            batch_id: record.batch_id.clone(),
            old_target: record.target_dir.to_string_lossy().to_string(),
            paused: true,
            target_dir: None,
            rows,
        });
    }
    Ok(MigrationState {
        schema: MIGRATION_STATE_SCHEMA,
        op_id: op_id.to_string(),
        batches,
    })
}

/// 重开核对：已核实发布的行重新核对旧成片；文件缺失或被改动时降为待核对（不自动重做）。
pub fn refresh_migration_state(state: &mut MigrationState, workspace: &Path) {
    let journal = lumicraft_io::PublishJournal::new(workspace);
    for batch in &mut state.batches {
        for row in &mut batch.rows {
            if row.class != MigrationClass::VerifiedPublished {
                continue;
            }
            let still_verified = if batch.queue_kind == "layout" {
                match row.sha256.as_deref() {
                    Some(expected) => {
                        let path = PathBuf::from(&batch.old_target).join(&row.file_name);
                        file_sha256(&path)
                            .is_some_and(|actual| actual == expected.to_ascii_lowercase())
                    }
                    None => false,
                }
            } else {
                row.old_attempt_key
                    .as_deref()
                    .is_some_and(|key| match journal.intent(key) {
                        Ok(Some(intent)) => {
                            !matches!(
                                journal.terminal(key),
                                Some(lumicraft_io::PublishSettlement::NotPublished(_))
                            ) && journal.verify_target(&intent)
                        }
                        _ => false,
                    })
            };
            if !still_verified {
                row.class = MigrationClass::NeedsReconcile;
                row.reason = "migration.needs_reconcile".to_string();
                row.new_attempt = false;
                row.attempt_id.clear();
            }
        }
    }
}

/// 读取暂停状态；不存在返回 `None`，损坏或版本不符返回错误（不可忽略）。
///
/// # Errors
/// 文件不可读、JSON 非法或版本不符。
pub fn read_state(workspace: &Path) -> Result<Option<MigrationState>, BundleError> {
    let path = workspace.join(MIGRATION_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let text = std::fs::read_to_string(&path).map_err(|_| BundleError::Scan("migration_read"))?;
    let state: MigrationState =
        serde_json::from_str(&text).map_err(|_| BundleError::Scan("migration_parse"))?;
    if state.schema != MIGRATION_STATE_SCHEMA {
        return Err(BundleError::Scan("migration_version"));
    }
    Ok(Some(state))
}

/// 持久化暂停状态（同目录临时文件 + 原子换名 + 父目录同步）。
///
/// # Errors
/// 序列化或写出失败。
pub fn write_state(workspace: &Path, state: &MigrationState) -> Result<(), BundleError> {
    let text =
        serde_json::to_string_pretty(state).map_err(|_| BundleError::Scan("migration_encode"))?;
    let final_path = workspace.join(MIGRATION_FILE);
    let temp = workspace.join(format!(".{MIGRATION_FILE}.tmp-{}", state.op_id));
    {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&temp)
            .map_err(|_| BundleError::Scan("migration_write"))?;
        file.write_all(text.as_bytes())
            .map_err(|_| BundleError::Scan("migration_write"))?;
        file.sync_all()
            .map_err(|_| BundleError::Scan("migration_sync"))?;
    }
    std::fs::rename(&temp, &final_path).map_err(|_| BundleError::Scan("migration_publish"))?;
    std::fs::File::open(workspace)
        .and_then(|dir| dir.sync_all())
        .map_err(|_| BundleError::Scan("migration_sync_dir"))?;
    Ok(())
}

/// 清除暂停状态（全部确认或新的整库恢复覆盖前）。
pub fn clear_state(workspace: &Path) {
    let _ = std::fs::remove_file(workspace.join(MIGRATION_FILE));
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::archive::{ExportQueueRecord, QueueItem, QueueItemState, QueueState};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v327-migration-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(row_id: &str, ordinal: u32, state: QueueItemState, journal: Option<&str>) -> QueueItem {
        QueueItem {
            photo_id: format!("photo-{row_id}"),
            row_id: Some(row_id.to_string()),
            binding_sha256: "sha-x".to_string(),
            variant_id: None,
            revision_token: None,
            file_name: format!("{row_id}.png"),
            format: "png".to_string(),
            size: "original".to_string(),
            imaging_engine: "0.30.0".to_string(),
            dependency_digest: "d".to_string(),
            frozen_document: None,
            frozen_privacy: None,
            output: None,
            configured_output: false,
            dimensions: None,
            journal_key: journal.map(str::to_string),
            destination: None,
            source_path: None,
            reason: None,
            ordinal,
            state,
            bytes: None,
        }
    }

    #[test]
    fn photo_queue_batch_classifies_into_pause_state() {
        let workspace = temp("photo");
        let archive = crate::archive::Archive::open(&workspace).unwrap();
        let record = ExportQueueRecord {
            batch_id: "photo-batch".to_string(),
            target_dir: workspace.join("old-out"),
            format: "png".to_string(),
            size: "original".to_string(),
            items: vec![
                item("done", 1, QueueItemState::Published, Some("pub-old")),
                item(
                    "unsettled",
                    2,
                    QueueItemState::Pending,
                    Some("pub-missing-key"),
                ),
                item("fresh", 3, QueueItemState::Pending, None),
                item("review", 4, QueueItemState::NeedsReconcile, None),
            ],
            stopped: false,
        };
        archive
            .put_export_queue(&record, QueueState::Stopped)
            .unwrap();
        let snapshot = workspace.join("snapshot.sqlite3");
        archive.consistent_snapshot_into(&snapshot).unwrap();
        let state = collect_migration_state(&snapshot, &workspace, "op-1", "pub-mig").unwrap();
        let batch = state.batch("photo", "photo-batch").unwrap();
        assert!(batch.paused);
        let class_of = |id: &str| {
            batch
                .rows
                .iter()
                .find(|row| row.row_id == id)
                .unwrap()
                .class
        };
        assert_eq!(class_of("done"), MigrationClass::SourceCompleted);
        assert_eq!(class_of("unsettled"), MigrationClass::NeedsReconcile);
        assert_eq!(class_of("fresh"), MigrationClass::Resumable);
        assert_eq!(class_of("review"), MigrationClass::NeedsReconcile);
        let fresh = batch.rows.iter().find(|row| row.row_id == "fresh").unwrap();
        assert!(fresh.new_attempt);
        assert!(fresh.attempt_id.contains("pub-mig-photo-photo-batch"));

        // 持久化往返。
        write_state(&workspace, &state).unwrap();
        let loaded = read_state(&workspace).unwrap().unwrap();
        assert_eq!(loaded, state);

        // 重开核对：旧成片缺失的已核实发布行降为待核对，不再自动重做。
        let mut edited = state.clone();
        edited.batches[0].rows.push(MigrationRow {
            row_id: "artifact".to_string(),
            ordinal: 5,
            class: MigrationClass::VerifiedPublished,
            new_attempt: false,
            attempt_id: String::new(),
            reason: "migration.verified_published".to_string(),
            file_name: "gone.png".to_string(),
            sha256: Some("a".repeat(64)),
            old_attempt_key: None,
        });
        refresh_migration_state(&mut edited, &workspace);
        let row = edited.batches[0]
            .rows
            .iter()
            .find(|row| row.row_id == "artifact")
            .unwrap();
        assert_eq!(row.class, MigrationClass::NeedsReconcile);
        assert_eq!(row.reason, "migration.needs_reconcile");

        std::fs::remove_dir_all(&workspace).ok();
    }
}
