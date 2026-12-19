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

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use super::ArchiveError;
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

/// 同步撤销中的一项：够用于按确切身份恢复到写前状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoEntry {
    pub photo_id: String,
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
    /// 原片内容摘要；续跑前复核。
    pub binding_sha256: String,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueState {
    Running,
    Stopped,
    Finished,
}

impl QueueState {
    fn as_str(self) -> &'static str {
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
    /// 记录最近一批可撤销同步；新批覆盖旧批（撤销入口只对最近一批有效）。
    /// 批次序号在档库内单调分配，跨重启不复用，不依赖同秒的时间戳或 `batch_id` 字典序。
    pub(crate) fn put_sync_undo(&self, record: &SyncUndoRecord) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        // 每次写入都取当前最大 seq +1。batch_id 是进程内作业号、重开会复用，同一
        // id 也可能是「新批」而非「同批重试」；两种情况下它都是最近一次有写入的
        // 操作，都该拿到最大 seq。同批重试再写一次也没问题——撤销仍指向同一 batch_id。
        let max_seq: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(CAST(json_extract(payload, '$.seq') AS INTEGER)), 0)
                 FROM sync_undo",
                [],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("undo_seq"))?;
        let mut stored = record.clone();
        stored.seq = u64::try_from(max_seq.max(0))
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let payload =
            serde_json::to_string(&stored).map_err(|_| ArchiveError::Write("undo_encode"))?;
        conn.execute(
            "INSERT INTO sync_undo (batch_id, payload, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(batch_id) DO UPDATE SET payload = excluded.payload, created_at = excluded.created_at",
            params![record.batch_id, payload, super::now_seconds()],
        )
        .map_err(|_| ArchiveError::Write("undo_put"))?;
        Ok(())
    }

    /// 读回最近一批可撤销同步（按持久 seq，不按秒级时间/字符串排序）。
    pub(crate) fn latest_sync_undo(&self) -> Result<Option<SyncUndoRecord>, ArchiveError> {
        let conn = self.connection()?;
        let payload: Option<String> = conn
            .query_row(
                "SELECT payload FROM sync_undo
                 ORDER BY CAST(json_extract(payload, '$.seq') AS INTEGER) DESC, created_at DESC
                 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("undo_latest"))?;
        match payload {
            None => Ok(None),
            Some(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|_| ArchiveError::Write("undo_decode")),
        }
    }

    /// 撤销完成后清除凭据，避免重复撤销。
    pub(crate) fn clear_sync_undo(&self, batch_id: &str) -> Result<(), ArchiveError> {
        let conn = self.connection()?;
        conn.execute(
            "DELETE FROM sync_undo WHERE batch_id = ?1",
            params![batch_id],
        )
        .map_err(|_| ArchiveError::Write("undo_clear"))?;
        Ok(())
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

    /// 撤销「另建版本／无档首存」：在同事务按确切 token 与当前指针核对后，
    /// 移除该版本的方案行与历史，并把当前指针恢复到写前值（或空）。
    ///
    /// 保守条件：版本仍有保存点、指针已不指向它、token／修订不符或仍被活动编辑引用时，
    /// 整笔拒绝，由调用方列出原因并跳过。不改写其它方案。
    pub(crate) fn undo_remove_variant(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        created_revision: u64,
        created_token: &str,
        restore_pointer: Option<&str>,
    ) -> Result<(), ArchiveError> {
        use rusqlite::{TransactionBehavior, params};
        use std::os::unix::ffi::OsStrExt;

        if self.is_sealed() {
            return Err(ArchiveError::Sealed);
        }
        let mut guard = self.connection()?;
        let conn: &mut Connection = &mut guard;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| ArchiveError::Write("undo_remove_begin"))?;
        // 核对确切方案头与修订 token。
        let head: Option<(i64, String)> = tx
            .query_row(
                "SELECT revision, revision_token FROM photo_edit
                  WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
                params![
                    binding.canonical_path.as_os_str().as_bytes(),
                    binding.sha256,
                    variant_id
                ],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .map_err(|_| ArchiveError::Write("undo_remove_probe"))?;
        let Some((revision, token)) = head else {
            return Err(ArchiveError::Rejected);
        };
        if revision != i64::try_from(created_revision).unwrap_or(i64::MAX) || token != created_token
        {
            return Err(ArchiveError::Rejected);
        }
        // 有保存点引用则拒绝，避免抹掉用户显式保留的节点。
        let points: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM save_point WHERE variant_id = ?1",
                params![variant_id],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("undo_remove_points"))?;
        if points > 0 {
            return Err(ArchiveError::Rejected);
        }
        // 当前指针必须仍指向本版本；否则已被改动，整笔拒绝。
        let pointer: String = tx
            .query_row(
                "SELECT current_variant_id FROM photo_source
                  WHERE source_path = ?1 AND source_sha256 = ?2",
                params![
                    binding.canonical_path.as_os_str().as_bytes(),
                    binding.sha256
                ],
                |row| row.get(0),
            )
            .map_err(|_| ArchiveError::Write("undo_remove_pointer"))?;
        if pointer != variant_id {
            return Err(ArchiveError::Rejected);
        }
        // 删除顺序：历史步骤 → 位置 → 方案行 → 恢复指针。
        for sql in [
            "DELETE FROM edit_step WHERE variant_id = ?1",
            "DELETE FROM history_position WHERE variant_id = ?1",
        ] {
            tx.execute(sql, params![variant_id])
                .map_err(|_| ArchiveError::Write("undo_remove_history"))?;
        }
        tx.execute(
            "DELETE FROM photo_edit
              WHERE source_path = ?1 AND source_sha256 = ?2 AND variant_id = ?3",
            params![
                binding.canonical_path.as_os_str().as_bytes(),
                binding.sha256,
                variant_id
            ],
        )
        .map_err(|_| ArchiveError::Write("undo_remove_row"))?;
        tx.execute(
            "UPDATE photo_source SET current_variant_id = ?1
              WHERE source_path = ?2 AND source_sha256 = ?3 AND current_variant_id = ?4",
            params![
                restore_pointer.unwrap_or(""),
                binding.canonical_path.as_os_str().as_bytes(),
                binding.sha256,
                variant_id
            ],
        )
        .map_err(|_| ArchiveError::Write("undo_remove_restore"))?;
        super::variants::commit_barrier(tx, self)
    }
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
                binding_sha256: "d".repeat(64),
                variant_id: Some("v1".into()),
                revision_token: Some("t1".into()),
                file_name: "p1.jpg".into(),
                format: "jpeg".into(),
                size: "fit2048".into(),
                imaging_engine: "0.17.0".into(),
                dependency_digest: "e".repeat(64),
                frozen_document: None,
                frozen_privacy: None,
                ordinal: 1,
                state: QueueItemState::NeedsReconcile,
                bytes: None,
            }],
            stopped: false,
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
