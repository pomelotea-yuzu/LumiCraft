//! V3-10 · 批量同步的整批撤销凭据与可继续导出队列的持久化。
//!
//! 两张表都只存**可核验的元数据与规范化文档**，不存原片字节、像素或可重建缓存：
//! - `sync_undo`：最近一次有成功写入的同步批次，逐项记录可恢复到前态的凭据。
//! - `export_queue`：已接纳的导出批次，冻结局内每一项的身份、输出计划与成像版本；
//!   重开时按冻结输入重建票，只续跑未完成项。
//!
//! 写入全部走 `Archive::connection()` 的既有事务边界；这里只提供有界的结构化读写，
//! 不碰方案行、历史表或当前指针（撤销通过已有的条件写入口完成）。
//! 接入方在 V3-10 的同步／导出服务中逐项启用；未接入前保留结构定义与读写能力。

#![allow(dead_code, reason = "档库基础设施先于服务层落地；接入后逐项移除")]

use std::path::PathBuf;

use lumicraft_core::{EditDocument, ImageVersions};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};

use super::variants::{
    commit_barrier, new_id, save_exact_variant_checked_in, save_exact_variant_in,
    save_variant_no_record_in,
};
use super::{ArchiveError, StoredRangeObject, VariantSave};
use crate::archive::SourceBinding;

/// 整批撤销凭据表与导出队列表的 DDL。fresh 库与升级库都走同一份常量，保证列集合一致。
pub(crate) const BATCH_OPS_SCHEMA_SQL: &str = "\
CREATE TABLE IF NOT EXISTS sync_undo (
    batch_id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS export_queue (
    batch_id TEXT PRIMARY KEY,
    payload TEXT NOT NULL,
    state TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);";

/// V4-10/11：同步事务实际落盘的版本身份与动作（另建副本、替换或无档首存）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncRowSaved {
    pub variant_id: String,
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    /// replaced / newVersion / firstSave
    pub action: &'static str,
}

/// V4-10/13：撤回动作类型：恢复既有版本、移除另建副本、撤销无档首存。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SyncUndoActionKind {
    Replaced,
    Created,
    FirstSave,
}

impl SyncUndoActionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Replaced => "replaced",
            Self::Created => "created",
            Self::FirstSave => "firstSave",
        }
    }

    pub(crate) const fn from_action(action: &UndoAction) -> Self {
        match action {
            UndoAction::Replaced { .. } => Self::Replaced,
            UndoAction::Created { .. } => Self::Created,
            UndoAction::NoRecordFirst { .. } => Self::FirstSave,
        }
    }
}

/// 同步撤销中的一项：够用于按确切身份恢复到写前状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoEntry {
    pub photo_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_id: Option<usize>,
    /// 原片内容摘要（不含路径），撤销前复核。
    pub binding_sha256: String,
    /// 写入采用的动作，决定恢复方式。
    pub action: UndoAction,
}

/// 一项同步的写入动作。`Replaced` 恢复目标版本的前态文档；`Created` 撤销新建副本并
/// 恢复原当前指针；`NoRecordFirst` 撤销无档首存后回到无档状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum UndoAction {
    Replaced {
        variant_id: String,
        /// 写前修订与 token；撤销时按它们核对当前仍是本批写入后的状态。
        before_revision: u64,
        before_token: String,
        after_revision: u64,
        after_token: String,
        /// 写前的规范化文档 JSON（`EditDocument::to_json`）。
        before_document: String,
        document_schema: i64,
        image_versions: String,
    },
    Created {
        variant_id: String,
        created_revision: u64,
        created_token: String,
        /// 写前的当前指针；`None` 表示写前无档。
        previous_current: Option<String>,
    },
    NoRecordFirst {
        variant_id: String,
        created_revision: u64,
        created_token: String,
    },
}

/// 一整批同步的撤销凭据。只有含成功写入的批次才落这条记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncUndoRecord {
    pub batch_id: String,
    /// 跨重启单调递增的批次序号：最近一批按它判定，不用秒级时间或 `batch_id` 字符串排序。
    /// 旧档缺省 0；新写入由档库在事务内分配当前最大 +1。
    #[serde(default)]
    pub seq: u64,
    /// 参考照片的内容摘要，重开后核对来源未变。
    pub source_sha256: String,
    pub workspace_id: String,
    pub entries: Vec<UndoEntry>,
}

/// 队列里一项的冻结输出计划。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueItem {
    pub photo_id: String,
    /// 稳定行 ID（排版成片）；旧照片队列缺省，续跑时回退到 `photo_id`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_id: Option<String>,
    /// 原片内容摘要；续跑前复核。
    pub binding_sha256: String,
    /// FIX10：归档稳定照片身份（`photo_source.source_id`），跨重连/恢复重绑定位原照片；
    /// 旧票缺省。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<i64>,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
    /// 接纳时冻结的确认修订号；续跑/重启不再读当前档库修订。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen_revision: Option<u64>,
    /// 计划文件名（单个合法分量，含扩展名）。
    pub file_name: String,
    pub format: String,
    pub size: String,
    /// 成像引擎版本与依赖摘要，无法还原时单项受阻。
    pub imaging_engine: String,
    pub dependency_digest: String,
    /// V3-11/R1：接纳时冻结的确认文档 JSON；续跑按它重建原配方，不读当前新修订。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen_document: Option<String>,
    /// V3-11/R1：接纳时冻结的隐私白名单 key；续跑按它重建输出设置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frozen_privacy: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) output: Option<crate::export_finish::FrozenOutput>,
    #[serde(default)]
    pub(crate) configured_output: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimensions: Option<(u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) journal_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) destination: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source_path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// 接纳时的序号，重试与跳过都不重新编号。
    pub ordinal: u32,
    pub state: QueueItemState,
    /// 已发布项的字节数；仅 `Published` 有值。
    pub bytes: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum QueueItemState {
    Pending,
    Published,
    Failed,
    NotRun,
    Skipped,
    /// 需要用户核对：发布意图已写但终态不明，或成片被改动。
    NeedsReconcile,
}

impl QueueItem {
    /// 稳定项键：排版成片用行 ID，旧照片队列回退到照片 ID。
    #[must_use]
    pub fn identity(&self) -> &str {
        self.row_id.as_deref().unwrap_or(&self.photo_id)
    }
}

impl QueueItemState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Published => "published",
            Self::Failed => "failed",
            Self::NotRun => "notRun",
            Self::Skipped => "skipped",
            Self::NeedsReconcile => "needsReconcile",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "pending" => Some(Self::Pending),
            "published" => Some(Self::Published),
            "failed" => Some(Self::Failed),
            "notRun" => Some(Self::NotRun),
            "skipped" => Some(Self::Skipped),
            "needsReconcile" => Some(Self::NeedsReconcile),
            _ => None,
        }
    }
}

/// 一整批导出任务的冻结快照。目录路径用原生字节存储，避免非 UTF-8 路径损坏。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportQueueRecord {
    pub batch_id: String,
    pub target_dir: PathBuf,
    pub format: String,
    pub size: String,
    pub items: Vec<QueueItem>,
    /// 批次是否已停止接项。
    pub stopped: bool,
    /// V4-11：接纳时绑定的目标目录身份（规范路径 + dev:ino）；旧队列为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_dir_identity: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueState {
    Running,
    Stopped,
    Finished,
}

impl QueueState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopped => "stopped",
            Self::Finished => "finished",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "running" => Some(Self::Running),
            "stopped" => Some(Self::Stopped),
            "finished" => Some(Self::Finished),
            _ => None,
        }
    }
}

impl super::Archive {
    pub(crate) fn latest_sync_undo(&self) -> Result<Option<SyncUndoRecord>, ArchiveError> {
        let conn = self.connection()?;
        latest_sync_undo_in(&conn)
    }

    #[cfg(test)]
    fn put_sync_undo(&self, record: &SyncUndoRecord) -> Result<(), ArchiveError> {
        let mut conn = self.connection()?;
        let tx = conn
            .transaction()
            .map_err(|_| ArchiveError::Write("undo_begin"))?;
        let mut record = record.clone();
        record.seq = latest_sync_undo_in(&tx)?.map_or(1, |last| last.seq + 1);
        store_latest_sync_undo(&tx, &record)?;
        commit_barrier(tx, self)
    }

    /// 接纳时落一条导出队列；同一批次幂等覆盖（重启续跑只认冻结输入）。
    pub(crate) fn put_export_queue(
        &self,
        record: &ExportQueueRecord,
        state: QueueState,
    ) -> Result<(), ArchiveError> {
        let payload =
            serde_json::to_string(record).map_err(|_| ArchiveError::Write("queue_encode"))?;
        let now = super::now_seconds();
        let conn = self.connection()?;
        conn.execute(
            "INSERT INTO export_queue (batch_id, payload, state, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)
             ON CONFLICT(batch_id) DO UPDATE SET
                 payload = excluded.payload, state = excluded.state, updated_at = excluded.updated_at",
            params![record.batch_id, payload, state.as_str(), now],
        )
        .map_err(|_| ArchiveError::Write("queue_put"))?;
        Ok(())
    }

    /// 仅更新批次状态，不重写冻结 payload。
    pub(crate) fn set_export_queue_state(
        &self,
        batch_id: &str,
        state: QueueState,
    ) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        conn.execute(
            "UPDATE export_queue SET state = ?2, updated_at = ?3 WHERE batch_id = ?1",
            params![batch_id, state.as_str(), super::now_seconds()],
        )
        .map_err(|_| ArchiveError::Write("queue_state"))?;
        Ok(())
    }

    /// 列出未完成的导出批次，按接纳顺序（创建时间 + 批次号）。
    pub(crate) fn unfinished_export_queues(
        &self,
    ) -> Result<Vec<(String, QueueState, ExportQueueRecord)>, ArchiveError> {
        let conn = self.connection()?;
        let rows: Vec<(String, String, String)> = conn
            .prepare(
                "SELECT batch_id, state, payload FROM export_queue
                 WHERE state != 'finished' ORDER BY created_at ASC, batch_id ASC",
            )
            .and_then(|mut stmt| {
                stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .map_err(|_| ArchiveError::Write("queue_list"))?;
        let mut out = Vec::with_capacity(rows.len());
        for (id, state, payload) in rows {
            let Some(state) = QueueState::parse(&state) else {
                continue;
            };
            let Ok(record) = serde_json::from_str::<ExportQueueRecord>(&payload) else {
                continue;
            };
            out.push((id, state, record));
        }
        Ok(out)
    }

    /// 读一条导出队列；不存在返回 `None`。
    #[allow(dead_code, reason = "重启续跑入口与测试按需读取单条队列")]
    pub(crate) fn export_queue(
        &self,
        batch_id: &str,
    ) -> Result<Option<ExportQueueRecord>, ArchiveError> {
        let conn = self.connection()?;
        let payload: Option<String> = conn
            .query_row(
                "SELECT payload FROM export_queue WHERE batch_id = ?1",
                params![batch_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("queue_get"))?;
        match payload {
            None => Ok(None),
            Some(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|_| ArchiveError::Write("queue_decode")),
        }
    }

    /// 完成后删除活动队列；发布回执由 `PublishJournal` 单独保存，可继续按回执核对。
    #[allow(dead_code, reason = "批次结算入口调用")]
    pub(crate) fn remove_export_queue(&self, batch_id: &str) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        conn.execute(
            "DELETE FROM export_queue WHERE batch_id = ?1",
            params![batch_id],
        )
        .map_err(|_| ArchiveError::Write("queue_remove"))?;
        Ok(())
    }

    /// 续跑前按批次 ID 复核绑定摘要，返回冻结项；摘要变化时调用方按受阻处理。
    #[allow(dead_code, reason = "续跑入口核对冻结输入")]
    pub(crate) fn verify_queue_binding(
        &self,
        batch_id: &str,
        binding: &SourceBinding,
    ) -> Result<bool, ArchiveError> {
        let Some(record) = self.export_queue(batch_id)? else {
            return Ok(false);
        };
        Ok(record
            .items
            .iter()
            .any(|item| item.binding_sha256 == binding.sha256))
    }

    /// 按内容摘要解析唯一规范路径，供撤销把「不含路径」的凭据转回绑定。
    /// 同摘要对应多路径（不应发生）或找不到都返回 `None`，调用方按受阻处理。
    pub(crate) fn binding_by_sha(
        &self,
        sha256: &str,
    ) -> Result<Option<SourceBinding>, ArchiveError> {
        use std::os::unix::ffi::OsStrExt;
        let conn = self.connection()?;
        let rows: Vec<Vec<u8>> = conn
            .prepare(
                "SELECT DISTINCT source_path FROM photo_source
                  WHERE source_sha256 = ?1 UNION
                 SELECT DISTINCT source_path FROM photo_edit WHERE source_sha256 = ?1",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![sha256], |row| row.get(0))
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .map_err(|_| ArchiveError::Write("binding_by_sha"))?;
        if rows.len() != 1 {
            return Ok(None);
        }
        Ok(Some(SourceBinding::new(
            PathBuf::from(std::ffi::OsStr::from_bytes(&rows[0])),
            sha256.to_string(),
        )))
    }

    /// FIX10：按版本身份（`variant_id` + 内容摘要）解析唯一规范路径。
    /// 同字节不同来源的两张照片在恢复重绑后仍各自凭版本定位；多路径或查不到返回 `None`。
    pub(crate) fn binding_for_variant(
        &self,
        variant_id: &str,
        sha256: &str,
    ) -> Result<Option<SourceBinding>, ArchiveError> {
        use std::os::unix::ffi::OsStrExt;
        if variant_id.is_empty() {
            return Ok(None);
        }
        let conn = self.connection()?;
        let rows: Vec<Vec<u8>> = conn
            .prepare(
                "SELECT DISTINCT source_path FROM photo_edit
                  WHERE variant_id = ?1 AND source_sha256 = ?2",
            )
            .and_then(|mut stmt| {
                stmt.query_map(params![variant_id, sha256], |row| row.get(0))
                    .map(|rows| rows.filter_map(Result::ok).collect())
            })
            .map_err(|_| ArchiveError::Write("binding_variant"))?;
        if rows.len() != 1 {
            return Ok(None);
        }
        Ok(Some(SourceBinding::new(
            PathBuf::from(std::ffi::OsStr::from_bytes(&rows[0])),
            sha256.to_string(),
        )))
    }

    pub(crate) fn commit_sync_row(
        &self,
        write: &SyncWrite<'_>,
    ) -> Result<SyncRowSaved, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        if !write
            .versions
            .accepts_document_schema(write.document.schema)
        {
            return Err(ArchiveError::Rejected);
        }
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("sync_begin"))?;
        let saved = persist_sync_variant(&tx, write)?;
        commit_barrier(tx, self)?;
        Ok(saved)
    }

    /// 查写后版本的确切归属。重连移动路径时版本和令牌保持，同内容文件仍各有独立凭据。
    pub(crate) fn sync_undo_binding(
        &self,
        entry: &UndoEntry,
    ) -> Result<Option<SourceBinding>, ArchiveError> {
        let conn = self.connection()?;
        sync_undo_binding_in(&conn, entry)
    }

    /// V4-10/13：撤回预查与执行共用的档内动作判据（版头、指针、版本唯一与引用）。
    pub(crate) fn assess_sync_undo_entry(
        &self,
        entry: &UndoEntry,
    ) -> Result<UndoEntryAssessment, ArchiveError> {
        let conn = self.connection()?;
        assess_sync_undo_entry_in(&conn, entry)
    }

    pub(crate) fn restore_sync_row(
        &self,
        batch_id: &str,
        binding: &SourceBinding,
        entry: &UndoEntry,
    ) -> Result<Option<VariantSave>, ArchiveError> {
        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        let mut conn = self.connection()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("undo_begin"))?;
        let mut record = latest_sync_undo_in(&tx)?.ok_or(ArchiveError::Rejected)?;
        if record.batch_id != batch_id || !record.entries.contains(entry) {
            return Err(ArchiveError::Rejected);
        }
        let assessment = assess_sync_undo_entry_in(&tx, entry)?;
        if assessment.reason.is_some() {
            return Err(ArchiveError::Rejected);
        }
        let restored = match &entry.action {
            UndoAction::Replaced {
                variant_id,
                after_revision,
                after_token,
                before_document,
                image_versions,
                ..
            } => {
                let document = EditDocument::from_json(before_document)
                    .map_err(|_| ArchiveError::Write("undo_document"))?;
                let versions = serde_json::from_str(image_versions)
                    .map_err(|_| ArchiveError::Write("undo_versions"))?;
                let saved = save_exact_variant_checked_in(
                    &tx,
                    binding,
                    variant_id,
                    *after_revision,
                    after_token,
                    after_revision
                        .checked_add(1)
                        .ok_or(ArchiveError::Rejected)?,
                    &document,
                    &versions,
                )?;
                Self::append_sync_history_in(
                    &tx, binding, variant_id, &saved, &document, &versions, None,
                )?;
                Some(saved)
            }
            UndoAction::Created { .. } | UndoAction::NoRecordFirst { .. } => {
                undo_remove_variant_in(&tx, binding, &entry.action)?;
                None
            }
        };
        record.entries.retain(|pending| pending != entry);
        // 保留空记录作为最后一批的标记，撤销完成后不会露出旧批。
        store_latest_sync_undo(&tx, &record)?;
        commit_barrier(tx, self)?;
        Ok(restored)
    }
}

pub(crate) struct SyncWrite<'a> {
    pub batch_id: &'a str,
    pub source_sha256: &'a str,
    pub workspace_id: &'a str,
    pub photo_id: &'a str,
    pub row_id: usize,
    pub binding: &'a SourceBinding,
    pub exact: Option<(&'a str, u64, &'a str)>,
    pub no_record: bool,
    pub new_version: bool,
    pub legacy_variant: Option<&'a str>,
    pub legacy_revision: Option<u64>,
    pub revision: u64,
    pub document: &'a EditDocument,
    pub versions: &'a ImageVersions,
    pub before: &'a EditDocument,
    pub before_versions: &'a ImageVersions,
    pub objects: &'a [StoredRangeObject],
}

impl UndoAction {
    #[must_use]
    pub fn kind(&self) -> SyncUndoActionKind {
        SyncUndoActionKind::from_action(self)
    }

    pub(crate) fn written_head(&self) -> (&str, u64, &str) {
        match self {
            Self::Replaced {
                variant_id,
                after_revision,
                after_token,
                ..
            } => (variant_id, *after_revision, after_token),
            Self::Created {
                variant_id,
                created_revision,
                created_token,
                ..
            }
            | Self::NoRecordFirst {
                variant_id,
                created_revision,
                created_token,
            } => (variant_id, *created_revision, created_token),
        }
    }
}

pub(crate) struct UndoEntryAssessment {
    pub binding: Option<SourceBinding>,
    pub variant_name: Option<String>,
    pub reason: Option<&'static str>,
}

fn sync_undo_binding_in(
    conn: &Connection,
    entry: &UndoEntry,
) -> Result<Option<SourceBinding>, ArchiveError> {
    use std::os::unix::ffi::OsStrExt;
    let (variant, _revision, _token) = entry.action.written_head();
    let mut stmt = conn
        .prepare(
            "SELECT source_path FROM photo_edit
         WHERE source_sha256 = ?1 AND variant_id = ?2
         LIMIT 2",
        )
        .map_err(|_| ArchiveError::Write("undo_binding"))?;
    let paths = stmt
        .query_map(params![entry.binding_sha256, variant], |row| {
            row.get::<_, Vec<u8>>(0)
        })
        .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
        .map_err(|_| ArchiveError::Write("undo_binding"))?;
    Ok((paths.len() == 1).then(|| {
        SourceBinding::new(
            PathBuf::from(std::ffi::OsStr::from_bytes(&paths[0])),
            entry.binding_sha256.clone(),
        )
    }))
}

fn undo_references_in(
    conn: &Connection,
    binding: &SourceBinding,
    variant_id: &str,
    first_save: bool,
) -> Result<bool, ArchiveError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM save_point WHERE variant_id = ?1)
         OR EXISTS(SELECT 1 FROM photo_set_member WHERE path_bytes = ?2
                   AND (variant_id = ?1 OR (?3 AND variant_id = '')))",
        params![variant_id, binding.path_bytes(), first_save],
        |row| row.get(0),
    )
    .map_err(|_| ArchiveError::Write("undo_refs"))
}

fn assess_sync_undo_entry_in(
    conn: &Connection,
    entry: &UndoEntry,
) -> Result<UndoEntryAssessment, ArchiveError> {
    let Some(binding) = sync_undo_binding_in(conn, entry)? else {
        return Ok(UndoEntryAssessment {
            binding: None,
            variant_name: None,
            reason: Some("undo.locate"),
        });
    };
    let (variant_id, revision, token) = entry.action.written_head();
    let row: Option<(String, i64, String)> = conn
        .query_row(
            "SELECT variant_name, revision, revision_token FROM photo_edit
         WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
            params![binding.path_bytes(), binding.sha256, variant_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("undo_assess"))?;
    let Some((variant_name, stored_rev, stored_token)) = row else {
        return Ok(UndoEntryAssessment {
            binding: Some(binding),
            variant_name: None,
            reason: Some("undo.locate"),
        });
    };
    if u64::try_from(stored_rev).ok() != Some(revision) || stored_token != token {
        return Ok(UndoEntryAssessment {
            binding: Some(binding),
            variant_name: Some(variant_name),
            reason: Some("undo.head_changed"),
        });
    }
    let reason = match &entry.action {
        UndoAction::Replaced { .. } => None,
        UndoAction::Created { .. } | UndoAction::NoRecordFirst { .. } => {
            let first_save = matches!(entry.action, UndoAction::NoRecordFirst { .. });
            let pointer: Option<String> = conn
                .query_row(
                    "SELECT current_variant_id FROM photo_source
                 WHERE source_path = ?1 AND source_sha256 = ?2",
                    params![binding.path_bytes(), binding.sha256],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| ArchiveError::Write("undo_assess_pointer"))?;
            match pointer {
                None => Some("undo.locate"),
                Some(current)
                    if (!first_save && current == variant_id)
                        || (first_save && current != variant_id) =>
                {
                    Some("undo.current_version")
                }
                Some(_) => {
                    let other_versions = if first_save {
                        let count: i64 = conn
                            .query_row(
                                "SELECT COUNT(*) FROM photo_edit
                             WHERE source_path = ?1 AND source_sha256 = ?2",
                                params![binding.path_bytes(), binding.sha256],
                                |row| row.get(0),
                            )
                            .map_err(|_| ArchiveError::Write("undo_assess_versions"))?;
                        count > 1
                    } else {
                        false
                    };
                    if other_versions {
                        Some("undo.other_versions")
                    } else if undo_references_in(conn, &binding, variant_id, first_save)? {
                        Some("undo.referenced")
                    } else {
                        None
                    }
                }
            }
        }
    };
    Ok(UndoEntryAssessment {
        binding: Some(binding),
        variant_name: Some(variant_name),
        reason,
    })
}

fn latest_sync_undo_in(conn: &Connection) -> Result<Option<SyncUndoRecord>, ArchiveError> {
    let payload: Option<String> = conn
        .query_row(
            "SELECT payload FROM sync_undo
         ORDER BY CAST(json_extract(payload, '$.seq') AS INTEGER) DESC, created_at DESC, rowid DESC
         LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| ArchiveError::Write("undo_latest"))?;
    payload
        .map(|text| serde_json::from_str(&text).map_err(|_| ArchiveError::Write("undo_decode")))
        .transpose()
}

fn store_latest_sync_undo(
    tx: &Transaction<'_>,
    record: &SyncUndoRecord,
) -> Result<(), ArchiveError> {
    let payload = serde_json::to_string(record).map_err(|_| ArchiveError::Write("undo_encode"))?;
    tx.execute(
        "INSERT INTO sync_undo (batch_id, payload, created_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(batch_id) DO UPDATE SET payload = excluded.payload",
        params![record.batch_id, payload, super::now_seconds()],
    )
    .map_err(|_| ArchiveError::Write("undo_put"))?;
    tx.execute(
        "DELETE FROM sync_undo WHERE batch_id <> ?1",
        params![record.batch_id],
    )
    .map_err(|_| ArchiveError::Write("undo_retire"))?;
    Ok(())
}

#[allow(
    clippy::too_many_lines,
    reason = "同一事务统一生成与落盘三种同步撤销凭据"
)]
fn persist_sync_variant(
    tx: &Transaction<'_>,
    w: &SyncWrite<'_>,
) -> Result<SyncRowSaved, ArchiveError> {
    let latest = latest_sync_undo_in(tx)?;
    // 重发同一已提交目标时不再次分配版本或推进修订。
    if let Some(entry) = latest
        .as_ref()
        .filter(|record| record.batch_id == w.batch_id)
        .and_then(|record| {
            record
                .entries
                .iter()
                .find(|entry| entry.photo_id == w.photo_id && entry.row_id == Some(w.row_id))
        })
    {
        let (id, revision, token) = entry.action.written_head();
        let (variant_id, variant_name): (String, String) = tx
            .query_row(
                "SELECT variant_id, variant_name FROM photo_edit WHERE source_path = ?1
             AND source_sha256 = ?2 AND variant_id = ?3 AND revision = ?4 AND revision_token = ?5",
                params![
                    w.binding.path_bytes(),
                    w.binding.sha256,
                    id,
                    stored_revision(revision)?,
                    token
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(|_| ArchiveError::Rejected)?;
        let action = match entry.action {
            UndoAction::Replaced { .. } => "replaced",
            UndoAction::Created { .. } => "newVersion",
            UndoAction::NoRecordFirst { .. } => "firstSave",
        };
        return Ok(SyncRowSaved {
            variant_id,
            variant_name,
            revision,
            revision_token: token.to_owned(),
            action,
        });
    }
    let (saved, action) = match (w.exact, w.no_record, w.new_version) {
        (Some((id, old, token)), false, true) => {
            let (saved, variant_id) = insert_sync_copy(tx, w, id, old, token)?;
            let action = UndoAction::Created {
                variant_id,
                created_revision: saved.revision,
                created_token: saved.revision_token.clone(),
                previous_current: None,
            };
            (saved, action)
        }
        (Some((id, old, token)), false, false) => {
            let saved = save_exact_variant_checked_in(
                tx, w.binding, id, old, token, w.revision, w.document, w.versions,
            )?;
            let action = UndoAction::Replaced {
                variant_id: id.to_owned(),
                before_revision: old,
                before_token: token.to_owned(),
                after_revision: saved.revision,
                after_token: saved.revision_token.clone(),
                before_document: w
                    .before
                    .to_json()
                    .map_err(|_| ArchiveError::Write("undo_document"))?,
                document_schema: i64::from(w.before.schema),
                image_versions: serde_json::to_string(w.before_versions)
                    .map_err(|_| ArchiveError::Write("undo_versions"))?,
            };
            (saved, action)
        }
        (None, true, _) => {
            let saved =
                save_variant_no_record_in(tx, w.binding, w.revision, w.document, w.versions)?;
            let variant_id = tx
                .query_row(
                    "SELECT variant_id FROM photo_edit WHERE photo_id = ?1",
                    params![saved.photo_id],
                    |row| row.get(0),
                )
                .map_err(|_| ArchiveError::Write("sync_first_variant"))?;
            let action = UndoAction::NoRecordFirst {
                variant_id,
                created_revision: saved.revision,
                created_token: saved.revision_token.clone(),
            };
            (saved, action)
        }
        (None, false, false) => {
            for object in w.objects {
                super::Archive::insert_range_object_in(tx, object)?;
            }
            let saved = save_exact_variant_in(
                tx,
                w.binding,
                w.legacy_variant,
                w.legacy_revision,
                w.revision,
                w.document,
                w.versions,
            )?;
            let (variant_id, variant_name): (String, String) = tx
                .query_row(
                    "SELECT variant_id, variant_name FROM photo_edit WHERE source_path = ?1
                 AND source_sha256 = ?2 AND photo_id = ?3",
                    params![w.binding.path_bytes(), w.binding.sha256, saved.photo_id],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .map_err(|_| ArchiveError::Write("sync_saved_info"))?;
            return Ok(SyncRowSaved {
                variant_id,
                variant_name,
                revision: saved.revision,
                revision_token: saved.revision_token,
                action: "replaced",
            });
        }
        _ => return Err(ArchiveError::Rejected),
    };
    for object in w.objects {
        super::Archive::insert_range_object_in(tx, object)?;
    }
    let (id, _, _) = action.written_head();
    let before = w
        .exact
        .filter(|_| !w.new_version)
        .map(|(_, old, _)| (w.before, w.before_versions, old));
    super::Archive::append_sync_history_in(
        tx, w.binding, id, &saved, w.document, w.versions, before,
    )?;
    let action_kind = match &action {
        UndoAction::Replaced { .. } => "replaced",
        UndoAction::Created { .. } => "newVersion",
        UndoAction::NoRecordFirst { .. } => "firstSave",
    };
    let (variant_id, variant_name): (String, String) = tx
        .query_row(
            "SELECT variant_id, variant_name FROM photo_edit WHERE source_path = ?1
         AND source_sha256 = ?2 AND photo_id = ?3",
            params![w.binding.path_bytes(), w.binding.sha256, saved.photo_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(|_| ArchiveError::Write("sync_saved_info"))?;
    let mut record = match latest {
        Some(record) if record.batch_id == w.batch_id => record,
        previous => SyncUndoRecord {
            batch_id: w.batch_id.to_owned(),
            seq: previous.map_or(1, |old| old.seq.saturating_add(1)),
            source_sha256: w.source_sha256.to_owned(),
            workspace_id: w.workspace_id.to_owned(),
            entries: Vec::new(),
        },
    };
    record.entries.push(UndoEntry {
        photo_id: w.photo_id.to_owned(),
        row_id: Some(w.row_id),
        binding_sha256: w.binding.sha256.clone(),
        action,
    });
    store_latest_sync_undo(tx, &record)?;
    Ok(SyncRowSaved {
        variant_id,
        variant_name,
        revision: saved.revision,
        revision_token: saved.revision_token,
        action: action_kind,
    })
}

fn insert_sync_copy(
    tx: &Transaction<'_>,
    w: &SyncWrite<'_>,
    base: &str,
    revision: u64,
    token: &str,
) -> Result<(VariantSave, String), ArchiveError> {
    let id = new_id("v");
    let revision_token = new_id("r");
    let name = "同步副本";
    let existing: i64 = tx
        .query_row(
            "SELECT COUNT(*) FROM photo_edit WHERE source_path = ?1 AND source_sha256 = ?2",
            params![w.binding.path_bytes(), w.binding.sha256],
            |row| row.get(0),
        )
        .map_err(|_| ArchiveError::Write("sync_copy_names"))?;
    let mut suffix = existing.max(1);
    let name = loop {
        let candidate = format!("{name} {suffix}");
        let name_exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM photo_edit
              WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_name = ?3)",
                params![w.binding.path_bytes(), w.binding.sha256, candidate],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("sync_copy_names"))?;
        if !name_exists {
            break candidate;
        }
        suffix = suffix.checked_add(1).ok_or(ArchiveError::Rejected)?;
    };
    let changed = tx.execute(
        "INSERT INTO photo_edit (source_id, source_path, source_sha256, variant_id, variant_name,
            revision, revision_token, document_schema, image_versions, document, updated_at)
         SELECT source_id, source_path, source_sha256, ?6, ?7, 1, ?8, ?9, ?10, ?11, ?12
          FROM photo_edit WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3
           AND revision = ?4 AND revision_token = ?5",
        params![w.binding.path_bytes(), w.binding.sha256, base, stored_revision(revision)?, token, id, name, revision_token,
            w.document.schema, serde_json::to_string(w.versions).map_err(|_| ArchiveError::Write("sync_versions"))?,
            w.document.to_json().map_err(|_| ArchiveError::Write("sync_document"))?, super::now_seconds()],
    ).map_err(|_| ArchiveError::Write("sync_copy_insert"))?;
    if changed != 1 {
        return Err(ArchiveError::Rejected);
    }
    Ok((
        VariantSave {
            photo_id: tx.last_insert_rowid(),
            variant_id: id.clone(),
            revision: 1,
            revision_token,
        },
        id,
    ))
}

fn stored_revision(value: u64) -> Result<i64, ArchiveError> {
    i64::try_from(value).map_err(|_| ArchiveError::Rejected)
}

fn undo_remove_variant_in(
    tx: &Transaction<'_>,
    binding: &SourceBinding,
    action: &UndoAction,
) -> Result<(), ArchiveError> {
    let (id, revision, token) = action.written_head();
    let pointer: String = tx.query_row(
        "SELECT current_variant_id FROM photo_source WHERE source_path = ?1 AND source_sha256 = ?2",
        params![binding.path_bytes(), binding.sha256], |row| row.get(0),
    ).map_err(|_| ArchiveError::Write("undo_remove_pointer"))?;
    let first = matches!(action, UndoAction::NoRecordFirst { .. });
    if (first && pointer != id) || (!first && pointer == id) {
        return Err(ArchiveError::Rejected);
    }
    let referenced: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM save_point WHERE variant_id = ?1)
          OR EXISTS(SELECT 1 FROM photo_set_member WHERE path_bytes = ?2
                    AND (variant_id = ?1 OR (?3 AND variant_id = '')))",
            params![id, binding.path_bytes(), first],
            |row| row.get(0),
        )
        .map_err(|_| ArchiveError::Write("undo_remove_refs"))?;
    if referenced {
        return Err(ArchiveError::Rejected);
    }
    let changed = tx
        .execute(
            "DELETE FROM photo_edit WHERE source_path = ?1 AND source_sha256 = ?2
         AND variant_id = ?3 AND revision = ?4 AND revision_token = ?5",
            params![
                binding.path_bytes(),
                binding.sha256,
                id,
                stored_revision(revision)?,
                token
            ],
        )
        .map_err(|_| ArchiveError::Write("undo_remove_row"))?;
    if changed != 1 {
        return Err(ArchiveError::Rejected);
    }
    for sql in [
        "DELETE FROM edit_step WHERE variant_id = ?1",
        "DELETE FROM history_position WHERE variant_id = ?1",
    ] {
        tx.execute(sql, params![id])
            .map_err(|_| ArchiveError::Write("undo_remove_history"))?;
    }
    if first {
        // 只有仍为唯一版本才能恢复到无档，已有别的版本时不能留下悬空指针。
        let changed = tx
            .execute(
                "DELETE FROM photo_source WHERE source_path = ?1 AND source_sha256 = ?2
             AND current_variant_id = ?3 AND NOT EXISTS (
                SELECT 1 FROM photo_edit WHERE source_path = ?1 AND source_sha256 = ?2)",
                params![binding.path_bytes(), binding.sha256, id],
            )
            .map_err(|_| ArchiveError::Write("undo_remove_first"))?;
        if changed != 1 {
            return Err(ArchiveError::Rejected);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn undo_record_roundtrip_preserves_each_action_kind() {
        let record = SyncUndoRecord {
            batch_id: "b-1".into(),
            seq: 0,
            source_sha256: "a".repeat(64),
            workspace_id: "w-1".into(),
            entries: vec![
                UndoEntry {
                    photo_id: "p1".into(),
                    row_id: None,
                    binding_sha256: "b".repeat(64),
                    action: UndoAction::Replaced {
                        variant_id: "v1".into(),
                        before_revision: 3,
                        before_token: "t3".into(),
                        after_revision: 4,
                        after_token: "t4".into(),
                        before_document: "{}".into(),
                        document_schema: 16,
                        image_versions: "{}".into(),
                    },
                },
                UndoEntry {
                    photo_id: "p2".into(),
                    row_id: None,
                    binding_sha256: "c".repeat(64),
                    action: UndoAction::NoRecordFirst {
                        variant_id: "v2".into(),
                        created_revision: 1,
                        created_token: "t1".into(),
                    },
                },
            ],
        };
        let json = serde_json::to_string(&record).unwrap();
        let back: SyncUndoRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, record);
        assert!(matches!(
            back.entries[0].action,
            UndoAction::Replaced { .. }
        ));
        assert!(matches!(
            back.entries[1].action,
            UndoAction::NoRecordFirst { .. }
        ));
    }

    #[test]
    fn latest_undo_follows_monotonic_seq_not_batch_id_or_seconds() {
        // 批次 id 是进程内作业号，重开后复用（sync-1、sync-2、sync-1）；
        // 同秒写入时按 batch_id 字典序会错误地选 sync-2。seq 才代表真实先后。
        let dir = std::env::temp_dir().join(format!(
            "lc-fix09-undo-seq-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let record = |batch: &str, tag: &str| SyncUndoRecord {
            batch_id: batch.into(),
            seq: 0,
            source_sha256: "a".repeat(64),
            workspace_id: "w".into(),
            entries: vec![UndoEntry {
                photo_id: tag.into(),
                row_id: None,
                binding_sha256: "b".repeat(64),
                action: UndoAction::Replaced {
                    variant_id: tag.into(),
                    before_revision: 1,
                    before_token: "t1".into(),
                    after_revision: 2,
                    after_token: "t2".into(),
                    before_document: "{}".into(),
                    document_schema: 16,
                    image_versions: "{}".into(),
                },
            }],
        };

        {
            let archive = super::super::Archive::open(&dir).unwrap();
            archive.put_sync_undo(&record("sync-1", "first")).unwrap();
            archive.put_sync_undo(&record("sync-2", "second")).unwrap();
            // 第三批作业号又是 sync-1（重开后计数器复位），覆盖同 id 行。
            archive.put_sync_undo(&record("sync-1", "third")).unwrap();
        }
        // 重开档库后读最近一批。
        let archive = super::super::Archive::open(&dir).unwrap();
        let latest = archive.latest_sync_undo().unwrap().unwrap();
        assert_eq!(latest.batch_id, "sync-1", "最近一批应是最后写入的 sync-1");
        assert_eq!(latest.entries[0].photo_id, "third", "应是第三批的条目");
        assert_eq!(latest.seq, 3, "第三批拿到最大序号");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn queue_record_roundtrip_keeps_plan_and_states() {
        let record = ExportQueueRecord {
            batch_id: "e-1".into(),
            target_dir: PathBuf::from("/tmp/out"),
            format: "jpeg".into(),
            size: "fit2048".into(),
            items: vec![QueueItem {
                photo_id: "p1".into(),
                row_id: None,
                binding_sha256: "d".repeat(64),
                source_id: None,
                variant_id: Some("v1".into()),
                revision_token: Some("t1".into()),
                frozen_revision: None,
                file_name: "p1.jpg".into(),
                format: "jpeg".into(),
                size: "fit2048".into(),
                imaging_engine: "0.17.0".into(),
                dependency_digest: "e".repeat(64),
                frozen_document: None,
                frozen_privacy: None,
                output: None,
                configured_output: false,
                dimensions: None,
                journal_key: None,
                destination: None,
                source_path: None,
                reason: None,
                ordinal: 1,
                state: QueueItemState::NeedsReconcile,
                bytes: None,
            }],
            stopped: false,
            target_dir_identity: None,
        };
        let json = serde_json::to_string(&record).unwrap();
        let back: ExportQueueRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back, record);
        assert_eq!(back.items[0].state.as_str(), "needsReconcile");
        assert_eq!(
            QueueItemState::parse("notRun"),
            Some(QueueItemState::NotRun)
        );
    }
}
