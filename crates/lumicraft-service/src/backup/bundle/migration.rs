//! V4-02 · 完整备份恢复后的冻结队列迁移服务：持久暂停、逐行分类与授权状态。
//!
//! 迁移状态与授权保存在档库独立表中（见 `archive::queue_migration`），不再使用旁文件；
//! V3-27 的旁文件只在首次升级后由档库打开入口核对并导入。源发布事实（源档已完成 / 已核实
//! 发布 / 待核对）在恢复候选私有副本上按快照队列记录与只读旧证据重建；再次完整恢复时旧
//! 目标授权失效并重建暂停。普通队列载荷保存入口无权改动迁移表。

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::apply;
use crate::error::ServiceError;

use super::BundleError;
use super::queue_migration::{FrozenRow, MigrationClass, MigrationOptions, classify};
use crate::archive::{
    self, Archive, StoredMigrationBatch, StoredMigrationRow, StoredMigrationState,
};

/// 迁移状态展示格式版本（界面与状态读取共用）。
pub const MIGRATION_STATE_SCHEMA: u32 = 1;

/// 一行冻结输入的迁移状态（含冻结规格与旧目标提示）。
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
    /// 该行已知的实际旧目的地（照片重试/逐行目标）；只读保留。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_destination: Option<String>,
    /// 缺失依赖时的已知来源提示（重连入口展示）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_hint: Option<String>,
}

/// 一个冻结批次（照片导出队列或排版出片票）的迁移状态。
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

/// 持久化的迁移状态投影（从档库读取）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationState {
    pub schema: u32,
    pub op_id: String,
    pub batches: Vec<MigrationBatch>,
}

impl MigrationState {
    /// 找到指定批次的记录。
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

/// 服务端统一的迁移判断结果。
#[allow(
    clippy::large_enum_variant,
    reason = "授权批次按队列读取，承载完整逐行计划供当次判断使用"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MigrationAccess {
    /// 普通本机队列（无迁移记录）：沿用原行为。
    Ordinary,
    /// 迁移批次尚未确认或被暂停：禁止写入旧目标、续跑、重试与派工。
    Paused(&'static str),
    /// 已确认的目标授权（含代次与逐行计划）。
    Authorized(StoredMigrationBatch),
}

impl MigrationAccess {
    #[must_use]
    pub fn authorized(&self) -> Option<&StoredMigrationBatch> {
        match self {
            Self::Authorized(batch) => Some(batch),
            Self::Ordinary | Self::Paused(_) => None,
        }
    }
}

/// 读取某队列批次的迁移授权状态；普通本机队列返回 [`MigrationAccess::Ordinary`]。
/// 旁文件导入影响不明时（`pause_all`）两类持久队列续跑一律暂停。
///
/// # Errors
///
/// 读取档库失败。
pub fn access(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
) -> Result<MigrationAccess, crate::error::ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| crate::error::ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Ok(MigrationAccess::Paused("migration.import_paused"));
    }
    match state.batch(queue_kind, batch_id) {
        None => Ok(MigrationAccess::Ordinary),
        Some(batch) if batch.paused || batch.state != "confirmed" => {
            Ok(MigrationAccess::Paused("migration.paused"))
        }
        Some(batch) => Ok(MigrationAccess::Authorized(batch.clone())),
    }
}

/// 某行是否已获新目标授权（批次已确认且逐行确认、计划文件名与目标完整）。
#[must_use]
pub fn row_authorized<'a>(
    batch: &'a StoredMigrationBatch,
    row_id: &str,
) -> Option<&'a StoredMigrationRow> {
    if batch.paused || batch.state != "confirmed" {
        return None;
    }
    batch.rows.iter().find(|row| {
        row.row_id == row_id
            && row.confirmed
            && row.planned_target.is_some()
            && row.planned_file_name.is_some()
    })
}

/// 领取／结算前核对：当前迁移授权仍处于原代次且覆盖该行与计划目标。
///
/// # Errors
///
/// 批次被暂停、代次变化或该行未获授权时返回稳定错误码。
pub fn ensure_row_authorized(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
    row_id: &str,
    expected_generation: u64,
) -> Result<StoredMigrationRow, crate::error::ServiceError> {
    use crate::error::ServiceError;
    let access = access(archive, queue_kind, batch_id)?;
    match access {
        MigrationAccess::Paused(reason) => Err(ServiceError::Fault(reason)),
        MigrationAccess::Ordinary => Err(ServiceError::Fault("migration.missing")),
        MigrationAccess::Authorized(batch) => {
            if batch.generation != expected_generation {
                return Err(ServiceError::Fault("migration.generation"));
            }
            row_authorized(&batch, row_id)
                .cloned()
                .ok_or(ServiceError::Fault("migration.row_unauthorized"))
        }
    }
}

/// 照片队列领取前核对：暂停、代次变化、行未授权或目标与计划不符时拒绝派工。
///
/// # Errors
///
/// 读取档库失败或授权不成立。
pub fn ensure_photo_row_claim(
    archive: &Archive,
    batch_id: &str,
    row_id: &str,
    target: &Path,
    file_name: &str,
    expected_generation: Option<u64>,
) -> Result<(), crate::error::ServiceError> {
    use crate::error::ServiceError;
    match access(archive, "photo", batch_id)? {
        MigrationAccess::Ordinary => {
            if expected_generation.is_some() {
                return Err(ServiceError::Fault("migration.missing"));
            }
            Ok(())
        }
        MigrationAccess::Paused(reason) => Err(ServiceError::Fault(reason)),
        MigrationAccess::Authorized(batch) => {
            let Some(expected) = expected_generation else {
                return Err(ServiceError::Fault("migration.generation"));
            };
            if batch.generation != expected {
                return Err(ServiceError::Fault("migration.generation"));
            }
            let Some(row) = row_authorized(&batch, row_id) else {
                return Err(ServiceError::Fault("migration.row_unauthorized"));
            };
            let planned_target = row.planned_target.as_deref().unwrap_or_default();
            if planned_target.is_empty()
                || Path::new(planned_target) != target
                || row.planned_file_name.as_deref() != Some(file_name)
            {
                return Err(ServiceError::Fault("migration.plan_mismatch"));
            }
            Ok(())
        }
    }
}

/// 照片结算前核对：晚到的结算（代次变化或被暂停）不得覆盖后续确认，返回是否允许写回。
///
/// # Errors
///
/// 读取档库失败。
pub fn settlement_allowed(
    archive: &Archive,
    batch_id: &str,
    expected_generation: Option<u64>,
) -> Result<bool, crate::error::ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| crate::error::ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Ok(false);
    }
    match (state.batch("photo", batch_id), expected_generation) {
        (None, None) => Ok(true),
        (None, Some(_)) | (Some(_), None) => Ok(false),
        (Some(batch), Some(generation)) => {
            Ok(!batch.paused && batch.state == "confirmed" && batch.generation == generation)
        }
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

/// 在候选档库中写入本次完整恢复的迁移身份与逐批暂停分类（同一事务替换旧迁移状态与授权）。
///
/// `candidate_db` 是私有暂存候选（可为来源快照或重绑定副本）；`workspace` 只用于只读核对
/// 旧发布证据（旧目标文件与本机发布账本）。无待续队列也记录本次恢复身份。返回批次数量。
///
/// # Errors
///
/// 候选库不可读写、队列载荷损坏或分类输入非法。
#[allow(
    clippy::too_many_lines,
    reason = "两类队列按稳定行身份逐批分类并写入候选档库"
)]
pub fn write_restore_state(
    candidate_db: &Path,
    workspace: &Path,
    op_id: &str,
    attempt_prefix: &str,
) -> Result<usize, BundleError> {
    let conn = Connection::open(candidate_db).map_err(|_| BundleError::Scan("migration_open"))?;
    let mut stored = Vec::new();
    let mut seq = 1_u64;

    // 排版出片票：冻结行、尝试与预期摘要作为源发布事实。
    let tickets: Vec<(String, String)> = conn
        .prepare("SELECT batch_id, payload FROM layout_ticket WHERE state != 'finished'")
        .map_err(|_| BundleError::Scan("migration_layout_prepare"))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| BundleError::Scan("migration_layout_query"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| BundleError::Scan("migration_layout_row"))?;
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
            .map(|(decision, row)| StoredMigrationRow {
                row_id: decision.row_id,
                ordinal: decision.ordinal,
                class: decision.class.as_str().to_string(),
                reason: decision.reason.to_string(),
                new_attempt: decision.new_attempt,
                attempt_id: decision.attempt_id,
                old_target: ticket.target_dir.clone(),
                old_destination: None,
                file_name: row.file_name.clone(),
                sha256: row.sha256.clone(),
                // 旧尝试身份与证据一并保留（已核实发布与待核对行都保存旧尝试键）。
                old_attempt_key: if matches!(
                    decision.class,
                    MigrationClass::VerifiedPublished | MigrationClass::NeedsReconcile
                ) {
                    frozen
                        .iter()
                        .find(|f| f.row_id == row.row_id)
                        .and_then(|f| f.old_attempt.clone())
                } else {
                    None
                },
                source_hint: None,
                planned_file_name: None,
                planned_target: None,
                confirmed: false,
                generation: 0,
            })
            .collect();
        stored.push(StoredMigrationBatch {
            queue_kind: "layout".to_string(),
            batch_id: ticket.batch_id.clone(),
            restore_op_id: op_id.to_string(),
            paused: true,
            old_target: ticket.target_dir.clone(),
            target_dir: None,
            state: "paused".to_string(),
            plan_digest: None,
            dir_identity: None,
            confirmed_at: None,
            generation: 0,
            rows,
        });
    }

    // 照片导出队列：稳定行 ID 优先取 row_id，旧照片行回退 photo_id。
    let records: Vec<(String, String)> = conn
        .prepare("SELECT batch_id, payload FROM export_queue WHERE state != 'finished'")
        .map_err(|_| BundleError::Scan("migration_queue_prepare"))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(|_| BundleError::Scan("migration_queue_query"))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| BundleError::Scan("migration_queue_row"))?;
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
            .map(|(decision, item)| StoredMigrationRow {
                row_id: decision.row_id,
                ordinal: decision.ordinal,
                class: decision.class.as_str().to_string(),
                reason: decision.reason.to_string(),
                new_attempt: decision.new_attempt,
                attempt_id: decision.attempt_id,
                old_target: record.target_dir.to_string_lossy().to_string(),
                old_destination: item
                    .destination
                    .as_ref()
                    .map(|path| path.to_string_lossy().to_string()),
                file_name: item.file_name.clone(),
                sha256: None,
                old_attempt_key: if decision.class == MigrationClass::VerifiedPublished {
                    item.journal_key.clone()
                } else if decision.class == MigrationClass::NeedsReconcile {
                    item.journal_key
                        .clone()
                        .or_else(|| Some(format!("photo:{}:{}", record.batch_id, item.identity())))
                } else {
                    None
                },
                source_hint: item
                    .source_path
                    .as_ref()
                    .map(|path| path.to_string_lossy().to_string()),
                planned_file_name: None,
                planned_target: None,
                confirmed: false,
                generation: 0,
            })
            .collect();
        stored.push(StoredMigrationBatch {
            queue_kind: "photo".to_string(),
            batch_id: record.batch_id.clone(),
            restore_op_id: op_id.to_string(),
            paused: true,
            old_target: record.target_dir.to_string_lossy().to_string(),
            target_dir: None,
            state: "paused".to_string(),
            plan_digest: None,
            dir_identity: None,
            confirmed_at: None,
            generation: 0,
            rows,
        });
    }

    archive::queue_migration::replace_restore_state(&conn, op_id, &stored)
        .map_err(|_| BundleError::Scan("migration_persist"))?;
    Ok(stored.len())
}

fn state_from_stored(state: &StoredMigrationState) -> Result<MigrationState, BundleError> {
    let mut batches = Vec::with_capacity(state.batches.len());
    for batch in &state.batches {
        let mut rows = Vec::with_capacity(batch.rows.len());
        for row in &batch.rows {
            let class =
                MigrationClass::parse(&row.class).ok_or(BundleError::Scan("migration_class"))?;
            rows.push(MigrationRow {
                row_id: row.row_id.clone(),
                ordinal: row.ordinal,
                class,
                new_attempt: row.new_attempt,
                attempt_id: row.attempt_id.clone(),
                reason: row.reason.clone(),
                file_name: row.file_name.clone(),
                sha256: row.sha256.clone(),
                old_attempt_key: row.old_attempt_key.clone(),
                old_destination: row.old_destination.clone(),
                source_hint: row.source_hint.clone(),
            });
        }
        batches.push(MigrationBatch {
            queue_kind: batch.queue_kind.clone(),
            batch_id: batch.batch_id.clone(),
            old_target: batch.old_target.clone(),
            paused: batch.paused,
            target_dir: batch.target_dir.clone(),
            rows,
        });
    }
    Ok(MigrationState {
        schema: MIGRATION_STATE_SCHEMA,
        op_id: state.restore_op_id.clone().unwrap_or_default(),
        batches,
    })
}

/// 从已接入档库读取迁移状态；普通本机库（无恢复记录）返回 `None`。
///
/// # Errors
///
/// 读取失败或迁移行类别损坏。
pub fn read_state(archive: &Archive) -> Result<Option<MigrationState>, BundleError> {
    let state = archive
        .migration_state()
        .map_err(|_| BundleError::Scan("migration_read"))?;
    if state.is_empty() {
        return Ok(None);
    }
    state_from_stored(&state).map(Some)
}

/// 未接档时只读读取档库文件的迁移状态（展示用）；无表或无记录返回 `None`。
///
/// # Errors
///
/// 读取失败或迁移行类别损坏。
pub fn read_state_file(db_path: &Path) -> Result<Option<MigrationState>, BundleError> {
    let Some(state) = archive::read_migration_state_file(db_path)
        .map_err(|_| BundleError::Scan("migration_read"))?
    else {
        return Ok(None);
    };
    if state.is_empty() {
        return Ok(None);
    }
    state_from_stored(&state).map(Some)
}

/// 由界面状态批次构造待落库的迁移批次：保留已有持久字段（旧目标、旧目的地、摘要与授权），
/// 把暂停、目标、逐行分类与新尝试更新进去；仅供迁移服务在授权确认时调用。
#[must_use]
pub fn build_stored_batch(
    batch: &MigrationBatch,
    restore_op_id: &str,
    existing: Option<&StoredMigrationBatch>,
    confirmed: bool,
) -> StoredMigrationBatch {
    let generation = existing.map_or(0, |stored| stored.generation + 1);
    let rows = batch
        .rows
        .iter()
        .map(|row| {
            let template = existing.and_then(|stored| {
                stored
                    .rows
                    .iter()
                    .find(|candidate| candidate.row_id == row.row_id)
            });
            StoredMigrationRow {
                row_id: row.row_id.clone(),
                ordinal: row.ordinal,
                class: row.class.as_str().to_string(),
                reason: row.reason.clone(),
                new_attempt: row.new_attempt,
                attempt_id: row.attempt_id.clone(),
                old_target: template.map_or_else(
                    || batch.old_target.clone(),
                    |stored| stored.old_target.clone(),
                ),
                old_destination: row
                    .old_destination
                    .clone()
                    .or_else(|| template.and_then(|stored| stored.old_destination.clone())),
                file_name: row.file_name.clone(),
                sha256: row.sha256.clone(),
                old_attempt_key: row.old_attempt_key.clone(),
                source_hint: template.and_then(|stored| stored.source_hint.clone()),
                planned_file_name: if confirmed && row.new_attempt {
                    Some(row.file_name.clone())
                } else {
                    template.and_then(|stored| stored.planned_file_name.clone())
                },
                planned_target: if confirmed && row.new_attempt {
                    batch.target_dir.as_ref().map(|dir| {
                        Path::new(dir)
                            .join(&row.file_name)
                            .to_string_lossy()
                            .to_string()
                    })
                } else {
                    template.and_then(|stored| stored.planned_target.clone())
                },
                confirmed: if confirmed {
                    row.new_attempt || row.class == MigrationClass::Resumable
                } else {
                    template.is_some_and(|stored| stored.confirmed)
                },
                generation,
            }
        })
        .collect();
    StoredMigrationBatch {
        queue_kind: batch.queue_kind.clone(),
        batch_id: batch.batch_id.clone(),
        restore_op_id: existing
            .map_or(restore_op_id, |stored| stored.restore_op_id.as_str())
            .to_string(),
        paused: batch.paused,
        old_target: batch.old_target.clone(),
        target_dir: batch.target_dir.clone(),
        state: if confirmed || !batch.paused {
            "confirmed".to_string()
        } else {
            "paused".to_string()
        },
        plan_digest: existing.and_then(|stored| stored.plan_digest.clone()),
        dir_identity: existing.and_then(|stored| stored.dir_identity.clone()),
        confirmed_at: if confirmed {
            Some(crate::backup::flow::now_secs())
        } else {
            existing.and_then(|stored| stored.confirmed_at)
        },
        generation,
        rows,
    }
}

/// 读取原始存储状态（未接档读取用）。
///
/// # Errors
///
/// 读取失败。
pub fn read_stored_file(db_path: &Path) -> Result<Option<StoredMigrationState>, BundleError> {
    archive::read_migration_state_file(db_path).map_err(|_| BundleError::Scan("migration_read"))
}

/// 另存一份的计划摘要（展示与确认绑定）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationSaveAsPlan {
    pub queue_kind: String,
    pub batch_id: String,
    pub row_id: String,
    pub old_destination: Option<String>,
    pub old_attempt_key: Option<String>,
    pub target_dir: String,
    pub file_name: String,
    pub planned_target: String,
    pub plan_digest: String,
}

/// 另存一份确认结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationSaveAsOutcome {
    pub queue_kind: String,
    pub batch_id: String,
    pub row_id: String,
    pub planned_target: String,
    pub already_confirmed: bool,
}

fn hex_digest(text: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(text.as_bytes());
    let mut out = String::with_capacity(64);
    for byte in hasher.finalize() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn target_identity(target_dir: &Path) -> Result<(String, String), ServiceError> {
    let canonical = std::fs::canonicalize(target_dir)
        .map_err(|_| ServiceError::Fault("migration.target_dir"))?;
    let meta =
        std::fs::metadata(&canonical).map_err(|_| ServiceError::Fault("migration.target_dir"))?;
    if !meta.is_dir() {
        return Err(ServiceError::Fault("migration.target_dir"));
    }
    let canonical_text = canonical.to_string_lossy().to_string();
    let identity = format!("{canonical_text}:{}:{}", meta.dev(), meta.ino());
    Ok((canonical_text, identity))
}

fn trimmed(path: &str) -> &str {
    path.trim_end_matches('/')
}

fn join_under(parent: &str, child: &str) -> bool {
    let base = trimmed(parent);
    let candidate = trimmed(child);
    candidate == base || candidate.starts_with(&format!("{base}/"))
}

fn ensure_target_independent(
    target_canonical: &str,
    old_paths: &[String],
) -> Result<(), ServiceError> {
    for old in old_paths {
        if old.is_empty() {
            continue;
        }
        let old_resolved = std::fs::canonicalize(old).map_or_else(
            |_| trimmed(old).to_string(),
            |path| path.to_string_lossy().to_string(),
        );
        if join_under(&old_resolved, target_canonical)
            || join_under(target_canonical, &old_resolved)
        {
            return Err(ServiceError::Fault("migration.target_overlap"));
        }
    }
    Ok(())
}

#[allow(
    clippy::too_many_arguments,
    reason = "计划摘要绑定恢复、批次、行、目录与旧尝试事实"
)]
fn save_as_digest(
    op_id: &str,
    queue_kind: &str,
    batch_id: &str,
    row: &StoredMigrationRow,
    dir_identity: &str,
    target_dir: &str,
    file_name: &str,
    planned_target: &str,
) -> String {
    let mut text = String::new();
    for part in [
        op_id,
        queue_kind,
        batch_id,
        row.row_id.as_str(),
        dir_identity,
        target_dir,
        file_name,
        planned_target,
        row.file_name.as_str(),
        row.sha256.as_deref().unwrap_or(""),
        row.old_attempt_key.as_deref().unwrap_or(""),
        row.old_target.as_str(),
        row.old_destination.as_deref().unwrap_or(""),
    ] {
        text.push_str(part);
        text.push('\u{1f}');
    }
    hex_digest(&text)
}

fn new_attempt_id(
    op_id: &str,
    queue_kind: &str,
    batch_id: &str,
    row_id: &str,
    tag: &str,
) -> String {
    format!("{op_id}-{tag}-{queue_kind}-{batch_id}-{row_id}")
}

fn mark_resumable(row: &mut StoredMigrationRow, reason: &str, attempt_id: String) {
    row.class = "resumable".to_string();
    row.reason = reason.to_string();
    row.new_attempt = true;
    row.attempt_id = attempt_id;
}

fn reconcile_photo_row(
    row: &mut StoredMigrationRow,
    journal: &lumicraft_io::PublishJournal,
    attempt_id: String,
) {
    let Some(key) = row.old_attempt_key.clone() else {
        row.reason = "migration.evidence_missing".to_string();
        return;
    };
    let expected_target = row.old_destination.clone().unwrap_or_else(|| {
        Path::new(&row.old_target)
            .join(&row.file_name)
            .to_string_lossy()
            .to_string()
    });
    match journal.intent(&key) {
        Ok(Some(intent)) => {
            let target_matches = intent.target.to_string_lossy() == expected_target
                || std::fs::canonicalize(&intent.target)
                    .ok()
                    .zip(std::fs::canonicalize(&expected_target).ok())
                    .is_some_and(|(left, right)| left == right);
            if !target_matches {
                // 键匹配但该次尝试的实际目的地不符：保留待核对。
                row.reason = "migration.target_mismatch".to_string();
                return;
            }
            if matches!(
                journal.terminal(&key),
                Some(lumicraft_io::PublishSettlement::NotPublished(_))
            ) {
                // 仅有可信未发布终态能证明未发布。
                mark_resumable(row, "migration.not_published", attempt_id);
                return;
            }
            if journal.verify_target(&intent) {
                let _ = journal.settle(&key, &lumicraft_io::PublishSettlement::Published);
                row.class = "verifiedPublished".to_string();
                row.reason = "migration.verified_published".to_string();
                row.new_attempt = false;
                row.attempt_id.clear();
                return;
            }
            // 旧盘离线、文件缺失或内容不符：保持待核对。
            row.reason = "migration.needs_reconcile".to_string();
        }
        Ok(None) => {
            if matches!(
                journal.terminal(&key),
                Some(lumicraft_io::PublishSettlement::NotPublished(_))
            ) {
                mark_resumable(row, "migration.not_published", attempt_id);
            } else {
                row.reason = "migration.ledger_missing".to_string();
            }
        }
        Err(_) => {
            row.reason = "migration.ledger_unreadable".to_string();
        }
    }
}

fn reconcile_layout_row(row: &mut StoredMigrationRow) {
    let Some(expected) = row.sha256.clone() else {
        row.reason = "migration.evidence_missing".to_string();
        return;
    };
    let path = Path::new(&row.old_target).join(&row.file_name);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.is_file() => match file_sha256(&path) {
            Some(actual) if actual.eq_ignore_ascii_case(&expected) => {
                row.class = "verifiedPublished".to_string();
                row.reason = "migration.verified_published".to_string();
                row.new_attempt = false;
                row.attempt_id.clear();
            }
            Some(_) => row.reason = "migration.file_mismatch".to_string(),
            None => row.reason = "migration.file_unreadable".to_string(),
        },
        Ok(_) => row.reason = "migration.target_conflict".to_string(),
        Err(_) => row.reason = "migration.file_missing".to_string(),
    }
}

/// 只读核对某批次的旧发布证据：匹配成片补记为已核实发布（照片同时补记账本终态），
/// 证据不足、账本不可读、目标不符或旧盘离线保持待核对；源档已完成行不因旧盘离线降级。
/// 只读取旧目录，不改动、不清理旧文件。已确认批次只返回当前状态（核对晚于确认不覆盖）。
///
/// # Errors
///
/// 档库未接入、旁文件导入暂停中、批次不存在或持久化失败。
pub fn reconcile_batch(
    archive: &Archive,
    workspace: &Path,
    queue_kind: &str,
    batch_id: &str,
) -> Result<MigrationState, ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Err(ServiceError::Fault("migration.import_paused"));
    }
    let Some(batch) = state.batch(queue_kind, batch_id).cloned() else {
        return Err(ServiceError::Fault("migration.unknown_batch"));
    };
    let op_id = state.restore_op_id.clone().unwrap_or_default();
    if !batch.paused || batch.state == "confirmed" {
        return read_state(archive)
            .map_err(ServiceError::from)?
            .ok_or(ServiceError::Fault("migration.none"));
    }
    let mut updated = batch.clone();
    let journal = lumicraft_io::PublishJournal::new(workspace);
    for row in &mut updated.rows {
        if row.class != "needsReconcile" {
            continue;
        }
        let attempt_id = new_attempt_id(&op_id, queue_kind, batch_id, &row.row_id, "reconcile");
        match queue_kind {
            "photo" => reconcile_photo_row(row, &journal, attempt_id),
            "layout" => reconcile_layout_row(row),
            _ => return Err(ServiceError::Fault("migration.queue_kind")),
        }
    }
    archive
        .put_migration_batch(&updated)
        .map_err(|_| ServiceError::Fault("migration.persist"))?;
    read_state(archive)
        .map_err(ServiceError::from)?
        .ok_or(ServiceError::Fault("migration.none"))
}

/// 冻结输入是否存在（照片看冻结文档，排版看冻结场景文档与行）；缺件不能另存。
fn frozen_input_present(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
    row_id: &str,
) -> Result<bool, ServiceError> {
    match queue_kind {
        "photo" => {
            let record = archive
                .export_queue(batch_id)
                .map_err(|_| ServiceError::Fault("migration.queue_load"))?
                .ok_or(ServiceError::Fault("migration.queue_missing"))?;
            Ok(record
                .items
                .iter()
                .find(|item| item.identity() == row_id)
                .is_some_and(|item| item.frozen_document.is_some()))
        }
        "layout" => {
            let ticket = archive
                .load_layout_ticket(batch_id)
                .map_err(|_| ServiceError::Fault("migration.ticket_load"))?
                .ok_or(ServiceError::Fault("migration.ticket_missing"))?;
            let row_present = ticket.rows.iter().any(|row| row.row_id == row_id);
            let scene_present = !ticket.scene.document_json.trim().is_empty()
                && !ticket.scene.engine.trim().is_empty();
            Ok(row_present && scene_present)
        }
        _ => Err(ServiceError::Fault("migration.queue_kind")),
    }
}

fn plan_save_as_for_row(
    op_id: &str,
    batch: &StoredMigrationBatch,
    row: &StoredMigrationRow,
    target_dir: &Path,
) -> Result<MigrationSaveAsPlan, ServiceError> {
    let (canonical_dir, dir_identity) = target_identity(target_dir)?;
    let mut old_paths = vec![row.old_target.clone(), batch.old_target.clone()];
    if let Some(destination) = &row.old_destination {
        old_paths.push(destination.clone());
        if let Some(parent) = Path::new(destination).parent() {
            old_paths.push(parent.to_string_lossy().to_string());
        }
    }
    ensure_target_independent(&canonical_dir, &old_paths)?;
    let file_name = apply::conflict_free_name(Path::new(&canonical_dir), &row.file_name);
    let planned_target = Path::new(&canonical_dir)
        .join(&file_name)
        .to_string_lossy()
        .to_string();
    let plan_digest = save_as_digest(
        op_id,
        &batch.queue_kind,
        &batch.batch_id,
        row,
        &dir_identity,
        &canonical_dir,
        &file_name,
        &planned_target,
    );
    Ok(MigrationSaveAsPlan {
        queue_kind: batch.queue_kind.clone(),
        batch_id: batch.batch_id.clone(),
        row_id: row.row_id.clone(),
        old_destination: row.old_destination.clone(),
        old_attempt_key: row.old_attempt_key.clone(),
        target_dir: canonical_dir,
        file_name,
        planned_target,
        plan_digest,
    })
}

/// 为待核对且输入齐备的行生成独立「另存一份」计划（只读，不写盘、不改授权）。
///
/// # Errors
///
/// 批次或行不存在、非待核对行、冻结输入缺失、目标目录与旧路径重叠或不可用。
pub fn save_as_plan(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
    row_id: &str,
    target_dir: &Path,
) -> Result<MigrationSaveAsPlan, ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Err(ServiceError::Fault("migration.import_paused"));
    }
    let Some(batch) = state.batch(queue_kind, batch_id).cloned() else {
        return Err(ServiceError::Fault("migration.unknown_batch"));
    };
    let Some(row) = batch.rows.iter().find(|row| row.row_id == row_id) else {
        return Err(ServiceError::Fault("migration.row_missing"));
    };
    if row.class != "needsReconcile" {
        return Err(ServiceError::Fault("migration.row_not_reconcilable"));
    }
    if !frozen_input_present(archive, queue_kind, batch_id, row_id)? {
        return Err(ServiceError::Fault("migration.input_missing"));
    }
    let op_id = state.restore_op_id.unwrap_or_default();
    plan_save_as_for_row(&op_id, &batch, row, target_dir)
}

/// 确认待核对行的「另存一份」：只接纳原计划，保留旧尝试事实，新目标与队列载荷同事务落盘。
/// 重复确认同一计划返回已接纳状态且不重复推进代次。
///
/// # Errors
///
/// 计划过时或不匹配、行不可另存、输入缺失、目标被占或写盘失败。
#[allow(
    clippy::too_many_lines,
    reason = "另存确认需核对计划、更新迁移行与对应队列载荷同事务落盘"
)]
pub fn save_as_confirm(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
    row_id: &str,
    target_dir: &Path,
    plan_digest: &str,
) -> Result<MigrationSaveAsOutcome, ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Err(ServiceError::Fault("migration.import_paused"));
    }
    let op_id = state.restore_op_id.clone().unwrap_or_default();
    let Some(batch) = state.batch(queue_kind, batch_id).cloned() else {
        return Err(ServiceError::Fault("migration.unknown_batch"));
    };
    let Some(row) = batch.rows.iter().find(|row| row.row_id == row_id).cloned() else {
        return Err(ServiceError::Fault("migration.row_missing"));
    };
    let (canonical_dir, dir_identity) = target_identity(target_dir)?;
    // 重复确认：已授权同一计划时返回已接纳，不再推进代次或重复派工。
    if row.confirmed
        && let (Some(file_name), Some(planned_target)) = (
            row.planned_file_name.as_deref(),
            row.planned_target.as_deref(),
        )
    {
        let saved = save_as_digest(
            &op_id,
            queue_kind,
            batch_id,
            &row,
            &dir_identity,
            &canonical_dir,
            file_name,
            planned_target,
        );
        if saved == plan_digest {
            return Ok(MigrationSaveAsOutcome {
                queue_kind: queue_kind.to_string(),
                batch_id: batch_id.to_string(),
                row_id: row_id.to_string(),
                planned_target: planned_target.to_string(),
                already_confirmed: true,
            });
        }
        return Err(ServiceError::Stale("migration.plan"));
    }
    if row.class != "needsReconcile" {
        return Err(ServiceError::Fault("migration.row_not_reconcilable"));
    }
    if !frozen_input_present(archive, queue_kind, batch_id, row_id)? {
        return Err(ServiceError::Fault("migration.input_missing"));
    }
    let plan = plan_save_as_for_row(&op_id, &batch, &row, target_dir)?;
    if plan.plan_digest != plan_digest {
        return Err(ServiceError::Stale("migration.plan"));
    }
    let next_generation = batch.generation + 1;
    let new_attempt = new_attempt_id(&op_id, queue_kind, batch_id, row_id, "saveas");
    let mut updated = batch.clone();
    updated.paused = false;
    updated.state = "confirmed".to_string();
    updated.target_dir = Some(canonical_dir.clone());
    updated.dir_identity = Some(dir_identity.clone());
    updated.plan_digest = Some(plan.plan_digest.clone());
    updated.confirmed_at = Some(crate::backup::flow::now_secs());
    updated.generation = next_generation;
    for target in &mut updated.rows {
        if target.row_id != row_id {
            continue;
        }
        target.class = "resumable".to_string();
        target.reason = "migration.save_as".to_string();
        target.new_attempt = true;
        target.attempt_id.clone_from(&new_attempt);
        target.planned_file_name = Some(plan.file_name.clone());
        target.planned_target = Some(plan.planned_target.clone());
        target.confirmed = true;
        target.generation = next_generation;
        // 旧尝试键、旧预期摘要与旧实际目的地保留不改。
    }
    match queue_kind {
        "layout" => {
            let mut ticket = archive
                .load_layout_ticket(batch_id)
                .map_err(|_| ServiceError::Fault("migration.ticket_load"))?
                .ok_or(ServiceError::Fault("migration.ticket_missing"))?;
            let Some(ticket_row) = ticket.rows.iter_mut().find(|row| row.row_id == row_id) else {
                return Err(ServiceError::Fault("migration.row_missing"));
            };
            ticket_row.state = crate::layout_ticket::RowState::Pending;
            ticket_row.file_name.clone_from(&plan.file_name);
            ticket_row.bytes = None;
            ticket_row.reason = None;
            ticket_row.sha256 = None;
            ticket.stopped = false;
            let ticket_state = if ticket.is_settled() {
                "finished"
            } else {
                "running"
            };
            archive
                .update_migration_batch_with_ticket(&updated, &ticket, ticket_state)
                .map_err(|_| ServiceError::Fault("migration.ticket_persist"))?;
        }
        "photo" => {
            let mut record = archive
                .export_queue(batch_id)
                .map_err(|_| ServiceError::Fault("migration.queue_load"))?
                .ok_or(ServiceError::Fault("migration.queue_missing"))?;
            let Some(item) = record
                .items
                .iter_mut()
                .find(|item| item.identity() == row_id)
            else {
                return Err(ServiceError::Fault("migration.row_missing"));
            };
            item.state = crate::archive::QueueItemState::Pending;
            item.file_name.clone_from(&plan.file_name);
            item.destination = Some(PathBuf::from(&plan.planned_target));
            item.journal_key = None;
            item.bytes = None;
            item.reason = None;
            record.target_dir = PathBuf::from(&canonical_dir);
            record.target_dir_identity = Some(dir_identity.clone());
            record.stopped = false;
            archive
                .update_migration_batch_with_queue(
                    &updated,
                    &record,
                    crate::archive::QueueState::Stopped,
                )
                .map_err(|_| ServiceError::Fault("migration.queue_persist"))?;
        }
        _ => return Err(ServiceError::Fault("migration.queue_kind")),
    }
    Ok(MigrationSaveAsOutcome {
        queue_kind: queue_kind.to_string(),
        batch_id: batch_id.to_string(),
        row_id: row_id.to_string(),
        planned_target: plan.planned_target,
        already_confirmed: false,
    })
}

/// 核对两类队列冻结输入（照片冻结票的来源/修订/成像规格/受管资源；排版的冻结场景来源修订、
/// 素材与字形），逐行标记缺件并报告已知来源，其余行保持可续。列表核对不渲染整行。
/// 缺少足以重建的旧冻结记录时保留可检查的行并阻断，绝不借用当前编辑替它出片。
/// 重连（补齐原片/修订/素材/字形）后重新调用同一入口即可恢复可续。
///
/// # Errors
///
/// 档库未接入、旁文件导入暂停中或批次/队列记录缺失。
#[allow(
    clippy::too_many_lines,
    reason = "按两类队列各自的冻结输入路径逐行核对并更新分类"
)]
pub fn verify_inputs(
    service: &crate::EditorService,
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
) -> Result<MigrationState, ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Err(ServiceError::Fault("migration.import_paused"));
    }
    let Some(batch) = state.batch(queue_kind, batch_id).cloned() else {
        return Err(ServiceError::Fault("migration.unknown_batch"));
    };
    let op_id = state.restore_op_id.clone().unwrap_or_default();
    let record = if queue_kind == "photo" {
        Some(
            archive
                .export_queue(batch_id)
                .map_err(|_| ServiceError::Fault("migration.queue_load"))?
                .ok_or(ServiceError::Fault("migration.queue_missing"))?,
        )
    } else {
        None
    };
    // 排版同一票共享冻结场景：同次核对只解析一次素材与字形依赖。
    let layout_check = if queue_kind == "layout" {
        let ticket = archive
            .load_layout_ticket(batch_id)
            .map_err(|_| ServiceError::Fault("migration.ticket_load"))?
            .ok_or(ServiceError::Fault("migration.ticket_missing"))?;
        Some(service.check_layout_scene_dependencies(archive, &ticket.scene))
    } else {
        None
    };
    if !matches!(queue_kind, "photo" | "layout") {
        return Err(ServiceError::Fault("migration.queue_kind"));
    }
    let mut updated = batch.clone();
    let confirmed_plan = batch.state == "confirmed" && !batch.paused;
    for row in &mut updated.rows {
        if matches!(row.class.as_str(), "sourceCompleted" | "verifiedPublished") {
            continue;
        }
        if confirmed_plan && row.confirmed {
            // 已确认行在实际准备与渲染时由现有加载器复核；列表核对不改写其授权。
            continue;
        }
        let outcome: Result<(), ServiceError> = match queue_kind {
            "photo" => {
                let Some(record) = &record else {
                    continue;
                };
                match record
                    .items
                    .iter()
                    .find(|item| item.identity() == row.row_id)
                {
                    Some(item) => service.rebuild_frozen_ticket(record, item).map(|_| ()),
                    None => Err(ServiceError::Fault("migration.row_missing")),
                }
            }
            "layout" => layout_check.clone().unwrap_or(Ok(())),
            _ => unreachable!(),
        };
        match outcome {
            Ok(()) => {
                if row.class == "missingDependency" {
                    if row.old_attempt_key.is_some() {
                        // 旧尝试证据尚未核对：输入补齐后回到待核对，不直接派工。
                        row.class = "needsReconcile".to_string();
                        row.reason = "migration.needs_reconcile".to_string();
                        row.new_attempt = false;
                        row.attempt_id.clear();
                    } else {
                        row.class = "resumable".to_string();
                        row.reason = "migration.resumable".to_string();
                        row.new_attempt = true;
                        row.attempt_id =
                            new_attempt_id(&op_id, queue_kind, batch_id, &row.row_id, "recheck");
                    }
                }
            }
            Err(error) => {
                let code = error.stable_code();
                row.class = "missingDependency".to_string();
                row.reason = code;
                row.new_attempt = false;
                row.attempt_id.clear();
                if queue_kind == "photo" && row.source_hint.is_none() {
                    row.source_hint = record.as_ref().and_then(|record| {
                        record
                            .items
                            .iter()
                            .find(|item| item.identity() == row.row_id)
                            .map(|item| {
                                item.source_path.as_ref().map_or_else(
                                    || item.binding_sha256.clone(),
                                    |path| path.to_string_lossy().to_string(),
                                )
                            })
                    });
                }
            }
        }
    }
    archive
        .put_migration_batch(&updated)
        .map_err(|_| ServiceError::Fault("migration.persist"))?;
    read_state(archive)
        .map_err(ServiceError::from)?
        .ok_or(ServiceError::Fault("migration.none"))
}

/// 目标目录计划中的一行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationTargetRowPlan {
    pub row_id: String,
    pub ordinal: u32,
    /// `write`（可派工）、`skip`（已完成）或 `blocked`（原因见 reason）。
    pub action: String,
    pub reason: Option<String>,
    pub old_destination: Option<String>,
    pub file_name: Option<String>,
    pub planned_target: Option<String>,
}

/// 新目标目录的出片计划（只读预检结果，确认只接纳原计划）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationTargetPlan {
    pub queue_kind: String,
    pub batch_id: String,
    pub restore_op_id: String,
    pub target_dir: String,
    pub dir_identity: String,
    pub plan_digest: String,
    pub rows: Vec<MigrationTargetRowPlan>,
}

/// 新目标确认结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationTargetConfirm {
    pub queue_kind: String,
    pub batch_id: String,
    pub target_dir: String,
    pub plan_digest: String,
    pub already_confirmed: bool,
    /// 本次授权可派工的行。
    pub authorized: Vec<String>,
    /// 已有完成结果而跳过的行。
    pub skipped: Vec<String>,
    /// 阻断行与原因。
    pub blocked: Vec<(String, String)>,
    /// 确认后实际续跑成功的行（兼容入口填写）。
    pub continued: Vec<String>,
    pub continued_batch: Option<String>,
    pub failed: Vec<(String, String)>,
    pub settled: Vec<String>,
    pub attention: Vec<String>,
}

fn plan_file_name(dir: &Path, base: &str, used: &mut BTreeSet<String>) -> String {
    let base_name = if base.trim().is_empty() {
        "export".to_string()
    } else {
        base.to_string()
    };
    let (stem, ext) = match base_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (base_name.clone(), String::new()),
    };
    for index in 0..10_000_u32 {
        let candidate = if index == 0 {
            base_name.clone()
        } else {
            format!("{stem}-{index}{ext}")
        };
        if !used.contains(&candidate) && !dir.join(&candidate).exists() {
            used.insert(candidate.clone());
            return candidate;
        }
    }
    base_name
}

#[allow(
    clippy::too_many_lines,
    reason = "按旧目标排除、完成事实与避让规则逐行生成目标计划"
)]
fn build_target_plan(
    archive: &Archive,
    op_id: &str,
    batch: &StoredMigrationBatch,
    target_dir: &Path,
) -> Result<MigrationTargetPlan, ServiceError> {
    let (canonical_dir, dir_identity) = target_identity(target_dir)?;
    let mut old_paths = vec![batch.old_target.clone()];
    for row in &batch.rows {
        old_paths.push(row.old_target.clone());
        if let Some(destination) = &row.old_destination {
            old_paths.push(destination.clone());
            if let Some(parent) = Path::new(destination).parent() {
                old_paths.push(parent.to_string_lossy().to_string());
            }
        }
    }
    ensure_target_independent(&canonical_dir, &old_paths)?;
    let photo_record = if batch.queue_kind == "photo" {
        Some(
            archive
                .export_queue(&batch.batch_id)
                .map_err(|_| ServiceError::Fault("migration.queue_load"))?
                .ok_or(ServiceError::Fault("migration.queue_missing"))?,
        )
    } else {
        None
    };
    let layout_ticket = if batch.queue_kind == "layout" {
        Some(
            archive
                .load_layout_ticket(&batch.batch_id)
                .map_err(|_| ServiceError::Fault("migration.ticket_load"))?
                .ok_or(ServiceError::Fault("migration.ticket_missing"))?,
        )
    } else {
        None
    };
    if !matches!(batch.queue_kind.as_str(), "photo" | "layout") {
        return Err(ServiceError::Fault("migration.queue_kind"));
    }
    let mut used = BTreeSet::new();
    let mut rows_plan = Vec::with_capacity(batch.rows.len());
    let mut digest = String::new();
    for part in [
        op_id,
        batch.queue_kind.as_str(),
        batch.batch_id.as_str(),
        dir_identity.as_str(),
        canonical_dir.as_str(),
    ] {
        digest.push_str(part);
        digest.push('\u{1f}');
    }
    for row in &batch.rows {
        let already_done = match batch.queue_kind.as_str() {
            "photo" => photo_record
                .as_ref()
                .and_then(|record| {
                    record
                        .items
                        .iter()
                        .find(|item| item.identity() == row.row_id)
                })
                .is_some_and(|item| {
                    matches!(
                        item.state,
                        crate::archive::QueueItemState::Published
                            | crate::archive::QueueItemState::Skipped
                    )
                }),
            "layout" => layout_ticket
                .as_ref()
                .and_then(|ticket| ticket.rows.iter().find(|item| item.row_id == row.row_id))
                .is_some_and(|item| {
                    matches!(
                        item.state,
                        crate::layout_ticket::RowState::Published
                            | crate::layout_ticket::RowState::Cancelled
                    )
                }),
            _ => false,
        };
        let (action, reason, file_name, planned_target) =
            if matches!(row.class.as_str(), "sourceCompleted" | "verifiedPublished") {
                (
                    "skip".to_string(),
                    Some(format!("migration.{}", row.class)),
                    None,
                    None,
                )
            } else if already_done {
                (
                    "skip".to_string(),
                    Some("migration.existing_result".to_string()),
                    None,
                    None,
                )
            } else if row.class == "resumable" {
                let name = plan_file_name(Path::new(&canonical_dir), &row.file_name, &mut used);
                let target = Path::new(&canonical_dir)
                    .join(&name)
                    .to_string_lossy()
                    .to_string();
                ("write".to_string(), None, Some(name), Some(target))
            } else {
                ("blocked".to_string(), Some(row.reason.clone()), None, None)
            };
        let _ = write!(
            digest,
            "{}|{}|{}|{}|{}|{}|{}|{}|{}\u{1f}",
            row.row_id,
            row.ordinal,
            action,
            row.sha256.as_deref().unwrap_or(""),
            row.old_attempt_key.as_deref().unwrap_or(""),
            row.old_target,
            row.old_destination.as_deref().unwrap_or(""),
            file_name.as_deref().unwrap_or(""),
            planned_target.as_deref().unwrap_or(""),
        );
        rows_plan.push(MigrationTargetRowPlan {
            row_id: row.row_id.clone(),
            ordinal: row.ordinal,
            action,
            reason,
            old_destination: row
                .old_destination
                .clone()
                .or_else(|| Some(row.old_target.clone())),
            file_name,
            planned_target,
        });
    }
    Ok(MigrationTargetPlan {
        queue_kind: batch.queue_kind.clone(),
        batch_id: batch.batch_id.clone(),
        restore_op_id: op_id.to_string(),
        target_dir: canonical_dir,
        dir_identity,
        plan_digest: hex_digest(&digest),
        rows: rows_plan,
    })
}

/// 为新目标目录生成迁移出片计划（只读，不写盘、不改授权）：列出实际路径、逐行文件名、
/// 顺延避让结果与阻断原因；拒绝与已知旧目录/每行旧实际目的地重叠的目标。
///
/// # Errors
///
/// 无迁移批次、旁文件导入暂停中、目标目录不可用或与旧路径重叠。
pub fn plan_target(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
    target_dir: &Path,
) -> Result<MigrationTargetPlan, ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Err(ServiceError::Fault("migration.import_paused"));
    }
    let Some(batch) = state.batch(queue_kind, batch_id).cloned() else {
        return Err(ServiceError::Fault("migration.unknown_batch"));
    };
    let op_id = state.restore_op_id.unwrap_or_default();
    build_target_plan(archive, &op_id, &batch, target_dir)
}

/// 确认新目标计划：只接纳原计划（摘要不符要求刷新），授权与对应队列变更同一事务落盘。
/// 重复确认同一计划返回已接纳状态且不重复推进代次；目标或文件冲突变化使原计划失效。
///
/// # Errors
///
/// 计划过时/不匹配、批次缺失、目标重叠或写盘失败。
#[allow(
    clippy::too_many_lines,
    reason = "计划确认需核对摘要并同事务更新逐行授权与两类队列载荷"
)]
pub fn confirm_target(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
    target_dir: &Path,
    plan_digest: &str,
) -> Result<MigrationTargetConfirm, ServiceError> {
    let state = archive
        .migration_state()
        .map_err(|_| ServiceError::Fault("migration.read"))?;
    if state.import_pause_all {
        return Err(ServiceError::Fault("migration.import_paused"));
    }
    let Some(batch) = state.batch(queue_kind, batch_id).cloned() else {
        return Err(ServiceError::Fault("migration.unknown_batch"));
    };
    let op_id = state.restore_op_id.clone().unwrap_or_default();
    let plan = build_target_plan(archive, &op_id, &batch, target_dir)?;
    if plan.plan_digest != plan_digest {
        return Err(ServiceError::Stale("migration.plan"));
    }
    let authorized: Vec<String> = plan
        .rows
        .iter()
        .filter(|row| row.action == "write")
        .map(|row| row.row_id.clone())
        .collect();
    let skipped: Vec<String> = plan
        .rows
        .iter()
        .filter(|row| row.action == "skip")
        .map(|row| row.row_id.clone())
        .collect();
    let blocked: Vec<(String, String)> = plan
        .rows
        .iter()
        .filter(|row| row.action == "blocked")
        .map(|row| {
            (
                row.row_id.clone(),
                row.reason
                    .clone()
                    .unwrap_or_else(|| "migration.blocked".to_string()),
            )
        })
        .collect();
    let plan_write_rows: Vec<&str> = plan
        .rows
        .iter()
        .filter(|row| row.action == "write")
        .map(|row| row.row_id.as_str())
        .collect();
    let all_plan_rows_authorized = plan_write_rows
        .iter()
        .all(|row_id| row_authorized(&batch, row_id).is_some());
    if batch.state == "confirmed"
        && !batch.paused
        && batch.target_dir.as_deref() == Some(plan.target_dir.as_str())
        && batch.plan_digest.as_deref() == Some(plan.plan_digest.as_str())
        && all_plan_rows_authorized
    {
        // 重复确认同一计划且仍全部授权：返回已接纳状态，不推进代次、不重复派工。
        return Ok(MigrationTargetConfirm {
            queue_kind: queue_kind.to_string(),
            batch_id: batch_id.to_string(),
            target_dir: plan.target_dir,
            plan_digest: plan.plan_digest,
            already_confirmed: true,
            authorized,
            skipped,
            blocked,
            continued: Vec::new(),
            continued_batch: None,
            failed: Vec::new(),
            settled: Vec::new(),
            attention: Vec::new(),
        });
    }
    let next_generation = batch.generation + 1;
    let mut updated = batch.clone();
    updated.paused = false;
    updated.state = "confirmed".to_string();
    updated.target_dir = Some(plan.target_dir.clone());
    updated.dir_identity = Some(plan.dir_identity.clone());
    updated.plan_digest = Some(plan.plan_digest.clone());
    updated.confirmed_at = Some(crate::backup::flow::now_secs());
    updated.generation = next_generation;
    for row in &mut updated.rows {
        let Some(plan_row) = plan.rows.iter().find(|item| item.row_id == row.row_id) else {
            continue;
        };
        match plan_row.action.as_str() {
            "write" => {
                row.class = "resumable".to_string();
                row.reason = "migration.resumable".to_string();
                row.confirmed = true;
                row.planned_file_name.clone_from(&plan_row.file_name);
                row.planned_target.clone_from(&plan_row.planned_target);
                row.generation = next_generation;
                if row.attempt_id.is_empty() {
                    row.new_attempt = true;
                    row.attempt_id =
                        new_attempt_id(&op_id, queue_kind, batch_id, &row.row_id, "plan");
                }
            }
            "skip" => {
                row.confirmed = false;
                row.planned_file_name = None;
                row.planned_target = None;
            }
            _ => {
                row.confirmed = false;
                row.planned_file_name = None;
                row.planned_target = None;
                if let Some(reason) = &plan_row.reason {
                    row.reason.clone_from(reason);
                }
            }
        }
    }
    match queue_kind {
        "layout" => {
            let mut ticket = archive
                .load_layout_ticket(batch_id)
                .map_err(|_| ServiceError::Fault("migration.ticket_load"))?
                .ok_or(ServiceError::Fault("migration.ticket_missing"))?;
            ticket.target_dir.clone_from(&plan.target_dir);
            ticket.stopped = false;
            for plan_row in &plan.rows {
                let Some(row) = ticket.rows.iter_mut().find(|r| r.row_id == plan_row.row_id) else {
                    continue;
                };
                match plan_row.action.as_str() {
                    "write" => {
                        if row.state != crate::layout_ticket::RowState::Published {
                            row.state = crate::layout_ticket::RowState::Pending;
                            row.file_name = plan_row.file_name.clone().unwrap_or_default();
                            row.bytes = None;
                            row.reason = None;
                            row.sha256 = None;
                        }
                    }
                    "skip" => {
                        // 已核实发布的补记为已完成并记录旧成片字节数；源档已完成保持原样。
                        let is_verified = updated.rows.iter().any(|saved| {
                            saved.row_id == row.row_id && saved.class == "verifiedPublished"
                        });
                        if is_verified {
                            row.state = crate::layout_ticket::RowState::Published;
                            if row.bytes.is_none() {
                                let old_path = Path::new(&updated.old_target).join(&row.file_name);
                                row.bytes = std::fs::metadata(&old_path).map(|m| m.len()).ok();
                            }
                            // 成片留在旧目标目录；切到新目标后不再按新目录重核该行。
                            row.sha256 = None;
                            row.reason = None;
                        }
                    }
                    "blocked" => {
                        row.state = crate::layout_ticket::RowState::NeedsReconcile;
                        row.reason.clone_from(&plan_row.reason);
                    }
                    _ => {}
                }
            }
            let ticket_state = if ticket.is_settled() {
                "finished"
            } else {
                "running"
            };
            archive
                .update_migration_batch_with_ticket(&updated, &ticket, ticket_state)
                .map_err(|_| ServiceError::Fault("migration.ticket_persist"))?;
        }
        "photo" => {
            let mut record = archive
                .export_queue(batch_id)
                .map_err(|_| ServiceError::Fault("migration.queue_load"))?
                .ok_or(ServiceError::Fault("migration.queue_missing"))?;
            record.target_dir = PathBuf::from(&plan.target_dir);
            record.target_dir_identity = Some(plan.dir_identity.clone());
            record.stopped = false;
            for plan_row in &plan.rows {
                let Some(item) = record
                    .items
                    .iter_mut()
                    .find(|i| i.identity() == plan_row.row_id)
                else {
                    continue;
                };
                match plan_row.action.as_str() {
                    "write" => {
                        item.state = crate::archive::QueueItemState::Pending;
                        item.file_name = plan_row.file_name.clone().unwrap_or_default();
                        item.destination = plan_row.planned_target.clone().map(PathBuf::from);
                        item.journal_key = None;
                        item.bytes = None;
                        item.reason = None;
                    }
                    "skip" => {
                        let row_class = updated
                            .rows
                            .iter()
                            .find(|row| row.row_id == plan_row.row_id)
                            .map(|row| row.class.as_str());
                        if row_class == Some("verifiedPublished") {
                            item.state = crate::archive::QueueItemState::Published;
                            item.reason = None;
                        }
                    }
                    "blocked" => {
                        item.state = crate::archive::QueueItemState::NeedsReconcile;
                        item.reason.clone_from(&plan_row.reason);
                    }
                    _ => {}
                }
            }
            archive
                .update_migration_batch_with_queue(
                    &updated,
                    &record,
                    crate::archive::QueueState::Stopped,
                )
                .map_err(|_| ServiceError::Fault("migration.queue_persist"))?;
        }
        _ => return Err(ServiceError::Fault("migration.queue_kind")),
    }
    Ok(MigrationTargetConfirm {
        queue_kind: queue_kind.to_string(),
        batch_id: batch_id.to_string(),
        target_dir: plan.target_dir,
        plan_digest: plan.plan_digest,
        already_confirmed: false,
        authorized,
        skipped,
        blocked,
        continued: Vec::new(),
        continued_batch: None,
        failed: Vec::new(),
        settled: Vec::new(),
        attention: Vec::new(),
    })
}

/// 目标冲突或计划失效时停住受影响行，等待重新规划（保留已完成行与其他授权行）。
///
/// # Errors
///
/// 读档或写档失败。
pub fn mark_row_requires_replan(
    archive: &Archive,
    queue_kind: &str,
    batch_id: &str,
    row_id: &str,
    reason: &str,
) -> Result<(), ServiceError> {
    let Some(mut batch) = archive
        .migration_batch(queue_kind, batch_id)
        .map_err(|_| ServiceError::Fault("migration.read"))?
    else {
        return Ok(());
    };
    if let Some(row) = batch.rows.iter_mut().find(|row| row.row_id == row_id) {
        row.confirmed = false;
        row.planned_file_name = None;
        row.planned_target = None;
        row.reason = reason.to_string();
    }
    archive
        .put_migration_batch(&batch)
        .map_err(|_| ServiceError::Fault("migration.persist"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::archive::{ExportQueueRecord, QueueItem, QueueItemState, QueueState, SourceBinding};
    use crate::layout_ticket::{FrozenScene, LayoutTicket, LayoutTicketRow, RowState};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v402-migration-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn item(
        row_id: Option<&str>,
        ordinal: u32,
        state: QueueItemState,
        journal: Option<&str>,
    ) -> QueueItem {
        QueueItem {
            photo_id: format!("photo-{}", row_id.unwrap_or("legacy")),
            row_id: row_id.map(str::to_string),
            binding_sha256: "sha-x".to_string(),
            source_id: None,
            variant_id: None,
            revision_token: None,
            frozen_revision: None,
            file_name: format!("{}.png", row_id.unwrap_or("legacy")),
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

    fn layout_ticket(batch_id: &str, target: &str) -> LayoutTicket {
        let row =
            |row_id: &str, ordinal: u32, state: RowState, attempt: u64, sha: Option<String>| {
                LayoutTicketRow {
                    row_id: row_id.to_string(),
                    index: ordinal - 1,
                    ordinal,
                    x: 0,
                    y: 0,
                    width: 10,
                    height: 10,
                    file_name: format!("{row_id}.png"),
                    format: "png".to_string(),
                    state,
                    bytes: None,
                    reason: None,
                    attempt,
                    sha256: sha,
                    scene_index: 0,
                    draft_row_id: String::new(),
                    publish_intent: None,
                }
            };
        LayoutTicket {
            batch_id: batch_id.to_string(),
            target_dir: target.to_string(),
            scene: FrozenScene {
                document_key: "doc".to_string(),
                engine: "0.30.0".to_string(),
                source_refs: Vec::new(),
                object_refs: Vec::new(),
                document_json: "{}".to_string(),
                caption_texts: Vec::new(),
                caption_glyphs: Vec::new(),
                text_glyphs: Vec::new(),

                text_glyphs_frozen: false,
            },
            rows: vec![
                row("mix:r1", 1, RowState::Published, 1, None),
                row("mix:r2", 2, RowState::Running, 1, Some("a".repeat(64))),
                row("mix:r3", 3, RowState::Failed, 2, Some("b".repeat(64))),
                row("mix:r4", 4, RowState::Pending, 0, None),
            ],
            stopped: false,
            frozen_revision: 1,
            mode: "whole".to_string(),
            scene_width: 0,
            scene_height: 0,
            scenes: Vec::new(),
            draft_id: String::new(),
            directory_key: String::new(),
        }
    }

    #[test]
    fn candidate_state_is_persisted_in_db_and_rebuild_invalidates_old_authorization() {
        let workspace = temp("persist");
        let archive = Archive::open(&workspace).unwrap();
        let record = ExportQueueRecord {
            batch_id: "photo-batch".to_string(),
            target_dir: workspace.join("old-out"),
            format: "png".to_string(),
            size: "original".to_string(),
            items: vec![
                item(Some("done"), 1, QueueItemState::Published, Some("pub-old")),
                item(Some("fresh"), 2, QueueItemState::Pending, None),
                item(None, 3, QueueItemState::NeedsReconcile, None),
            ],
            stopped: false,
            target_dir_identity: None,
        };
        archive
            .put_export_queue(&record, QueueState::Stopped)
            .unwrap();
        archive
            .put_layout_ticket(&layout_ticket("mix-batch", "/old-out"), "running")
            .unwrap();
        let snapshot = workspace.join("snapshot.sqlite3");
        archive.consistent_snapshot_into(&snapshot).unwrap();
        drop(archive);

        let count = write_restore_state(&snapshot, &workspace, "op-1", "pub-mig").unwrap();
        assert_eq!(count, 2, "照片与排版批次都应写入");
        let state = read_state_file(&snapshot)
            .unwrap()
            .expect("候选库应有迁移状态");
        assert_eq!(state.op_id, "op-1");
        let photo = state.batch("photo", "photo-batch").unwrap();
        assert!(photo.paused);
        assert_eq!(photo.target_dir, None);
        assert_eq!(
            photo.old_target,
            workspace.join("old-out").to_string_lossy()
        );
        let class_of = |id: &str| {
            photo
                .rows
                .iter()
                .find(|row| row.row_id == id)
                .unwrap()
                .class
        };
        assert_eq!(class_of("done"), MigrationClass::SourceCompleted);
        assert_eq!(class_of("fresh"), MigrationClass::Resumable);
        // 旧照片行缺 row_id 时回退 photo_id。
        let legacy = photo
            .rows
            .iter()
            .find(|row| row.row_id == "photo-legacy")
            .unwrap();
        assert_eq!(legacy.class, MigrationClass::NeedsReconcile);
        assert_eq!(legacy.old_destination, None);
        let layout = state.batch("layout", "mix-batch").unwrap();
        let lclass = |id: &str| {
            layout
                .rows
                .iter()
                .find(|row| row.row_id == id)
                .unwrap()
                .class
        };
        assert_eq!(lclass("mix:r1"), MigrationClass::SourceCompleted);
        assert_eq!(lclass("mix:r3"), MigrationClass::NeedsReconcile);
        assert_eq!(lclass("mix:r4"), MigrationClass::Resumable);

        // 模拟旧目标授权已确认，再做一次完整恢复：旧授权失效、恢复身份更新。
        {
            let conn = Connection::open(&snapshot).unwrap();
            conn.execute(
                "UPDATE queue_migration_batch SET state = 'confirmed', paused = 0, target_dir = '/confirmed-old' WHERE queue_kind = 'photo' AND batch_id = 'photo-batch'",
                [],
            )
            .unwrap();
        }
        write_restore_state(&snapshot, &workspace, "op-2", "pub-mig-2").unwrap();
        let again = read_state_file(&snapshot).unwrap().unwrap();
        assert_eq!(again.op_id, "op-2");
        let photo = again.batch("photo", "photo-batch").unwrap();
        assert!(photo.paused);
        assert_eq!(photo.target_dir, None, "再次完整恢复时旧的目标授权失效");
        let fresh = photo.rows.iter().find(|row| row.row_id == "fresh").unwrap();
        assert!(fresh.new_attempt);
        assert!(fresh.attempt_id.contains("pub-mig-2"));

        // 旧版本无迁移表返回 None；普通库不产生恢复身份。
        let old_db = workspace.join("old.sqlite3");
        {
            let conn = Connection::open(&old_db).unwrap();
            conn.execute_batch("CREATE TABLE photo_edit (photo_id INTEGER);")
                .unwrap();
        }
        assert!(read_state_file(&old_db).unwrap().is_none());
        drop(record);
        drop(SourceBinding::new(workspace.clone(), "x".repeat(64)));
        std::fs::remove_dir_all(&workspace).ok();
    }
}
