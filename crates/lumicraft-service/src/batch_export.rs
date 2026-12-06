//! C11 单张与批量导出：接纳 → 冻结 → 串行执行 → 可查询终态。
//!
//! 三道边界不可交换：先在会话／组锁内确定范围与当前确认，再在存档只读事务里冻结
//! 非当前项的原始行，最后才逐项探源、成像、编码、发布。票一旦建好就不再读实时
//! 勾选、草稿或后续确认；执行与重试都先验原片内容。
//!
//! 唯一的占用是批次工作位；全部终态（含失败／停止）都在同一处归还。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lumicraft_core::{EditDocument, RenderPlan, RenderTarget};
use serde::Deserialize;

use crate::archive::{FrozenArchive, Lookup, SourceBinding};
use crate::error::ServiceError;
use crate::export::OutputFormat;
use crate::workspace::{MAX_GROUP_ITEMS, Workspace, WorkspaceEntry};
use crate::{EditorService, ImagingSnapshot, SourceRef};

/// 输出尺寸。只有两档：原尺寸与长边最多 2048。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OutputSize {
    Original,
    Fit2048,
}

impl OutputSize {
    /// 后端唯一接受的目标规格。
    #[must_use]
    pub const fn render_target(self) -> RenderTarget {
        match self {
            Self::Original => RenderTarget::Full,
            Self::Fit2048 => RenderTarget::Fit {
                width: 2048,
                height: 2048,
            },
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Original => "original",
            Self::Fit2048 => "fit2048",
        }
    }
}

/// 导出范围。与 C09 清单顺序一致；所选可包含当前照片。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "scope", rename_all = "camelCase")]
pub enum ExportScope {
    Current,
    Selected { selected_ids: Vec<String> },
    All,
}

/// 一次导出的接纳请求。路径只来自服务侧清单，前端只给 ID 与目标目录。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportRequest {
    pub workspace_id: String,
    pub current_photo_id: String,
    pub activation_id: u64,
    pub base_revision: u64,
    pub scope: ExportScope,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub target_dir: PathBuf,
    /// 单张可指定成片文件；批量必须为 `None`。
    pub target_file: Option<PathBuf>,
}

/// 冻结后的单项票；所有字段在接纳后不再变化。
#[derive(Debug, Clone)]
pub struct ExportTicket {
    pub photo_id: String,
    pub path: PathBuf,
    pub source: SourceRef,
    pub binding: SourceBinding,
    pub snapshot: ImagingSnapshot,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub plan_id: String,
    pub file_name: String,
    pub target: PathBuf,
    /// 准备失败原因（稳定码）。有值的项不会被派工，重试也不可用。
    pub prepare_failure: Option<String>,
}

/// 一项的终态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchItemState {
    Pending,
    Running,
    Published {
        file_name: String,
        bytes: u64,
    },
    Failed {
        reason: String,
        retryable: bool,
        attempt: u64,
    },
    Cancelled {
        attempt: u64,
    },
    NotRun,
    Skipped {
        reason: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchItem {
    pub photo_id: String,
    pub state: BatchItemState,
}

/// 批次状态。按 ID 与照片 ID 可查询，切图／换组不丢。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportBatch {
    pub id: u64,
    pub items: Vec<BatchItem>,
    pub done: bool,
    pub stopped: bool,
    pub format: OutputFormat,
    pub size: OutputSize,
}

impl ExportBatch {
    /// 线上回执：只给 ID、状态与稳定原因，不暴露绝对路径。
    #[must_use]
    pub fn wire(&self) -> serde_json::Value {
        let items = self
            .items
            .iter()
            .map(|item| {
                let (status, reason, file_name, bytes, attempt) = match &item.state {
                    BatchItemState::Pending => ("pending", None, None, None, None),
                    BatchItemState::Running => ("running", None, None, None, None),
                    BatchItemState::Published { file_name, bytes } => (
                        "published",
                        None,
                        Some(file_name.clone()),
                        Some(*bytes),
                        None,
                    ),
                    BatchItemState::Failed {
                        reason, attempt, ..
                    } => ("failed", Some(reason.clone()), None, None, Some(*attempt)),
                    BatchItemState::Cancelled { attempt } => {
                        ("cancelled", None, None, None, Some(*attempt))
                    }
                    BatchItemState::NotRun => ("notRun", None, None, None, None),
                    BatchItemState::Skipped { reason } => {
                        ("skipped", Some(reason.clone()), None, None, None)
                    }
                };
                serde_json::json!({
                    "photoId": item.photo_id,
                    "status": status,
                    "reason": reason,
                    "fileName": file_name,
                    "bytes": bytes,
                    "attempt": attempt,
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "batchId": self.id,
            "items": items,
            "done": self.done,
            "stopped": self.stopped,
            "format": self.format.as_str(),
            "size": self.size.as_str(),
        })
    }
}

/// 在办批次：票、状态与取消标志。
#[derive(Debug)]
pub struct ActiveBatch {
    pub id: u64,
    pub batch: ExportBatch,
    pub tickets: Vec<ExportTicket>,
    pub stop: Arc<AtomicBool>,
    /// 当前项的取消标志；发布截止点之前生效，之后不再回滚。
    pub current_cancel: Arc<AtomicBool>,
    /// 每项尝试代次，只增不复用；迟到回包按它拒绝。
    pub attempts: std::collections::HashMap<String, u64>,
}

/// 已终态但仍保留冻结票的批次：只允许针对性重试，不再派发其它项。
#[derive(Debug)]
pub struct RetiredBatch {
    pub batch: ExportBatch,
    pub tickets: Vec<ExportTicket>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum BatchStart {
    Accepted(ExportBatch),
    Busy,
}

/// 冻结票元数据上限：防止大量照片的分时快照把内存吃满。
const MAX_TICKET_METADATA_BYTES: usize = 64 * 1024 * 1024;

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("batch.lock"))
}

/// 文件名只用单个合法分量，避免路径穿越。
fn safe_stem(name: &str) -> String {
    let stem: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\0' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let stem = stem.trim().trim_end_matches('.');
    if stem.is_empty() {
        "export".to_string()
    } else {
        stem.to_string()
    }
}

/// 可重试：目录、写入、预算与发布竞争。源／快照／坏档／取消都不可重试。
fn retryable(error: &ServiceError) -> bool {
    match error {
        ServiceError::Budget(_) | ServiceError::Busy(_) => true,
        ServiceError::Io(io) => io.stable_code().starts_with("io.publish"),
        _ => false,
    }
}

/// 一次 prepare 的只读结果：源结论 + 文档 + 修订。不持有会话租约。
struct PreparedItem {
    source: SourceRef,
    binding: SourceBinding,
    document: EditDocument,
    revision: u64,
}

impl EditorService {
    #[must_use]
    pub fn batch_busy(&self) -> bool {
        self.batch.lock().is_ok_and(|slot| slot.is_some())
    }

    /// 接纳一批导出：核对组／激活／当前确认修订，按清单顺序展开范围，冻结每图编辑。
    ///
    /// # Errors
    ///
    /// 无会话、无存档、令牌过期、范围为空或越组、目录非法、已有批次在跑。
    #[allow(clippy::too_many_lines)]
    pub fn export_begin(&self, req: &BatchExportRequest) -> Result<BatchStart, ServiceError> {
        if self.batch_busy() {
            return Ok(BatchStart::Busy);
        }
        if !req.target_dir.is_dir() {
            return Err(ServiceError::Fault("target_directory"));
        }
        // 接纳锁内一次取会话、账本与组：范围与当前确认在同一边界固定。
        let (group, current_source, current_binding, current_snapshot) = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if group.id != req.workspace_id {
                return Err(ServiceError::Stale("workspace"));
            }
            if state.activation_id != req.activation_id {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() || ledger.revision() != req.base_revision {
                return Err(ServiceError::Stale("revision"));
            }
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            snapshot.validate_params()?;
            (
                group,
                session.source.clone(),
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                snapshot,
            )
        };
        let ids = resolve_scope(&group, &req.current_photo_id, &req.scope)?;
        let entries: Vec<WorkspaceEntry> = ids
            .iter()
            .map(|id| {
                group
                    .find(id)
                    .cloned()
                    .ok_or(ServiceError::Fault("workspace.photo"))
            })
            .collect::<Result<_, _>>()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // 同一次只读事务截下所有路径的原始行；其后的保存不进入这批票。
        let paths: Vec<PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
        let frozen: FrozenArchive = archive.frozen_rows(&paths)?;

        let names = allocate_names(&entries, req.format.extension());
        let mut metadata = 0usize;
        let mut tickets = Vec::with_capacity(entries.len());
        for (entry, file_name) in entries.iter().zip(names) {
            let is_current = entry.photo_id == req.current_photo_id;
            // 当前项在同一状态锁内已取到确认快照与源结论，不再读存档视图。
            let (snapshot, source, binding) = if is_current {
                (
                    current_snapshot.clone(),
                    current_source.clone(),
                    current_binding.clone(),
                )
            } else if let Some(reason) = entry.failure.as_deref() {
                let _ = reason;
                tickets.push(failed_ticket(entry, req, file_name, "source.unavailable"));
                continue;
            } else {
                match self.prepare_noncurrent(entry, &frozen) {
                    Ok(item) => {
                        let Ok(snapshot) = Self::snapshot_for(&item) else {
                            tickets.push(failed_ticket(entry, req, file_name, "document.invalid"));
                            continue;
                        };
                        (snapshot, item.source, item.binding)
                    }
                    Err(reason) => {
                        tickets.push(failed_ticket(entry, req, file_name, reason));
                        continue;
                    }
                }
            };
            metadata = metadata.saturating_add(snapshot_json_len(&snapshot));
            if metadata > MAX_TICKET_METADATA_BYTES {
                return Err(ServiceError::Budget("batch_metadata"));
            }
            let target = req.size.render_target();
            let plan = RenderPlan::compile(&snapshot, target)?;
            let target_path = match req.target_file.as_deref() {
                Some(file) if entries.len() == 1 => file.to_path_buf(),
                Some(_) => return Err(ServiceError::Fault("target_file_scope")),
                None => req.target_dir.join(&file_name),
            };
            tickets.push(ExportTicket {
                photo_id: entry.photo_id.clone(),
                path: entry.path.clone(),
                source,
                binding,
                snapshot,
                format: req.format,
                size: req.size,
                plan_id: plan.plan_id,
                file_name,
                target: target_path,
                prepare_failure: None,
            });
        }
        let id = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let batch = ExportBatch {
            id,
            items: tickets
                .iter()
                .map(|ticket| BatchItem {
                    photo_id: ticket.photo_id.clone(),
                    state: match &ticket.prepare_failure {
                        Some(reason) => BatchItemState::Failed {
                            reason: reason.clone(),
                            retryable: false,
                            attempt: 0,
                        },
                        None => BatchItemState::Pending,
                    },
                })
                .collect(),
            done: false,
            stopped: false,
            format: req.format,
            size: req.size,
        };
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Ok(BatchStart::Busy);
        }
        *slot = Some(ActiveBatch {
            id,
            batch: batch.clone(),
            tickets,
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
        });
        if let Ok(mut last) = self.last_batch.lock() {
            *last = None;
        }
        Ok(BatchStart::Accepted(batch))
    }

    /// 只读准备一个非当前项：探源 → 精确匹配冻结行 → 迁读。
    /// `Ok(None)` 表示存档读不明；`Err(code)` 表示该项有明确失败原因。
    fn prepare_noncurrent(
        &self,
        entry: &WorkspaceEntry,
        frozen: &FrozenArchive,
    ) -> Result<PreparedItem, &'static str> {
        let prepared = self
            .prepare_source(&entry.path)
            .map_err(|_| "source.unavailable")?;
        let kind = prepared.session.source.source_kind();
        let extent = prepared.session.source.effective_size;
        let binding = SourceBinding::new(
            prepared.binding.canonical_path.clone(),
            prepared.session.source.identity.as_hex(),
        );
        let (document, revision) =
            match crate::archive::Archive::lookup_frozen(frozen, &binding, kind, extent) {
                Lookup::Matched(record) => (record.document, record.revision),
                Lookup::Clean => (EditDocument::baseline(), 0),
                Lookup::SourceChanged { .. } => return Err("source.changed"),
                Lookup::Incompatible(_) => return Err("archive.incompatible"),
            };
        Ok(PreparedItem {
            source: prepared.session.source.clone(),
            binding,
            document,
            revision,
        })
    }

    fn snapshot_for(prepared: &PreparedItem) -> Result<ImagingSnapshot, ServiceError> {
        let snapshot = lumicraft_io::snapshot_with_document(
            &prepared.source,
            &prepared.document,
            prepared.revision,
        );
        snapshot.validate_params()?;
        Ok(snapshot)
    }

    /// 在后台工作位串行跑完一批；同一时刻只有一批。
    ///
    /// # Errors
    ///
    /// 批次号不存在或与当前不符。
    pub fn export_start(self: &Arc<Self>, id: u64) -> Result<(), ServiceError> {
        let service = Arc::clone(self);
        std::thread::Builder::new()
            .name(format!("lumicraft-export-{id}"))
            .spawn(move || {
                let _ = service.export_drive(id);
            })
            .map_err(|_| ServiceError::Busy("batch.thread"))?;
        Ok(())
    }

    /// 串行执行一批；测试可直接驱动，桌面走 [`Self::export_start`]。
    ///
    /// # Errors
    ///
    /// 批次号不存在或与当前不符。
    pub fn export_drive(&self, id: u64) -> Result<ExportBatch, ServiceError> {
        let tickets = {
            let slot = lock(&self.batch)?;
            let active = slot
                .as_ref()
                .filter(|a| a.id == id)
                .ok_or(ServiceError::Stale("batch"))?;
            active.tickets.clone()
        };
        for ticket in tickets {
            // 停止与派工在同一锁边界仲裁：停止先落就不再派工。
            let (allowed, cancel) = {
                let slot = lock(&self.batch)?;
                let active = slot
                    .as_ref()
                    .filter(|a| a.id == id)
                    .ok_or(ServiceError::Stale("batch"))?;
                (
                    !active.stop.load(Ordering::SeqCst),
                    Arc::clone(&active.current_cancel),
                )
            };
            if !allowed {
                self.export_mark(id, &ticket.photo_id, BatchItemState::NotRun)?;
                if let Ok(mut slot) = lock(&self.batch)
                    && let Some(active) = slot.as_mut().filter(|a| a.id == id)
                {
                    active.batch.stopped = true;
                }
                continue;
            }
            let attempt = {
                let slot = lock(&self.batch)?;
                let active = slot
                    .as_ref()
                    .filter(|a| a.id == id)
                    .ok_or(ServiceError::Stale("batch"))?;
                let next = active.attempts.get(&ticket.photo_id).copied().unwrap_or(0) + 1;
                drop(slot);
                let mut slot = lock(&self.batch)?;
                if let Some(active) = slot.as_mut().filter(|a| a.id == id) {
                    active.attempts.insert(ticket.photo_id.clone(), next);
                }
                next
            };
            cancel.store(false, Ordering::SeqCst);
            self.export_mark(id, &ticket.photo_id, BatchItemState::Running)?;
            let result = self.execute_ticket(&ticket, &cancel);
            match result {
                Ok(report) => {
                    // 发布已经由 hard_link 裁决，停止请求不能回滚已发布项。
                    self.export_mark(
                        id,
                        &ticket.photo_id,
                        BatchItemState::Published {
                            file_name: ticket.file_name.clone(),
                            bytes: report.bytes,
                        },
                    )?;
                }
                Err(error) => {
                    let state = if matches!(error, ServiceError::Cancelled(_)) {
                        BatchItemState::Cancelled { attempt }
                    } else {
                        BatchItemState::Failed {
                            reason: error.stable_code(),
                            retryable: retryable(&error),
                            attempt,
                        }
                    };
                    self.export_mark(id, &ticket.photo_id, state)?;
                }
            }
        }
        self.export_finish(id)
    }

    /// 查询当前或最近一批，切图／换组不影响。
    #[must_use]
    pub fn export_status(&self, id: u64) -> Option<ExportBatch> {
        if let Ok(slot) = self.batch.lock()
            && let Some(active) = slot.as_ref().filter(|a| a.id == id)
        {
            return Some(active.batch.clone());
        }
        self.last_batch
            .lock()
            .ok()
            .and_then(|last| last.as_ref().filter(|b| b.id == id).cloned())
    }

    /// 最近一批（前端不按 ID 查询时的入口）。
    #[must_use]
    pub fn export_last(&self) -> Option<ExportBatch> {
        if let Ok(slot) = self.batch.lock()
            && let Some(active) = slot.as_ref()
        {
            return Some(active.batch.clone());
        }
        self.last_batch.lock().ok().and_then(|last| last.clone())
    }

    /// 请求停止：不冒充当前项已取消，未派发项由驱动循环标未运行。
    pub fn export_stop(&self, id: u64) -> bool {
        if let Ok(mut slot) = self.batch.lock()
            && let Some(active) = slot.as_mut().filter(|a| a.id == id)
        {
            active.stop.store(true, Ordering::SeqCst);
            active.current_cancel.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    /// 只重试原批中指定、仍有冻结票且可恢复的失败项；可换目录，规格不变。
    ///
    /// # Errors
    ///
    /// 批次或照片不存在、状态不可重试、目标目录非法、原片已变化。
    pub fn export_retry(
        &self,
        id: u64,
        photo_id: &str,
        target_dir: Option<&PathBuf>,
    ) -> Result<(), ServiceError> {
        // 原批可能已终态：票保留在 retired 槽里，仍只允许指定失败项重试。
        let mut slot = lock(&self.batch)?;
        if slot.as_ref().is_some_and(|a| a.id == id) {
            // 在办批次：沿用下面的路径。
        } else {
            drop(slot);
            return self.retry_retired(id, photo_id, target_dir);
        }
        let active = slot
            .as_mut()
            .filter(|a| a.id == id)
            .ok_or(ServiceError::Stale("batch"))?;
        let item = active
            .batch
            .items
            .iter_mut()
            .find(|i| i.photo_id == photo_id)
            .ok_or(ServiceError::Fault("batch.photo"))?;
        let BatchItemState::Failed {
            retryable, attempt, ..
        } = &item.state
        else {
            return Err(ServiceError::Fault("batch.not_retryable"));
        };
        if !retryable {
            return Err(ServiceError::Fault("batch.not_retryable"));
        }
        let attempt = *attempt;
        let ticket = active
            .tickets
            .iter_mut()
            .find(|t| t.photo_id == photo_id)
            .ok_or(ServiceError::Fault("batch.no_ticket"))?;
        // 重试必须先验原片；内容变了就提示新建导出，不重绑新源。
        let _verified = crate::reopen_and_verify(
            &ticket.path,
            ticket.source.identity,
            self.budget.config().max_source_bytes,
        )?;
        if let Some(dir) = target_dir {
            if !dir.is_dir() {
                return Err(ServiceError::Fault("target_directory"));
            }
            ticket.target = dir.join(&ticket.file_name);
        }
        active.stop.store(false, Ordering::SeqCst);
        let _ = attempt;
        item.state = BatchItemState::Pending;
        active.batch.done = false;
        active.batch.stopped = false;
        let _ = attempt;
        Ok(())
    }

    /// 从已终态批次中重试指定失败项：恢复票与状态到唯一工作位。
    fn retry_retired(
        &self,
        id: u64,
        photo_id: &str,
        target_dir: Option<&PathBuf>,
    ) -> Result<(), ServiceError> {
        let mut retired = lock(&self.retired_batch)?;
        let retained = retired
            .as_mut()
            .filter(|r| r.batch.id == id)
            .ok_or(ServiceError::Stale("batch"))?;
        let item = retained
            .batch
            .items
            .iter_mut()
            .find(|i| i.photo_id == photo_id)
            .ok_or(ServiceError::Fault("batch.photo"))?;
        let BatchItemState::Failed { retryable, .. } = &item.state else {
            return Err(ServiceError::Fault("batch.not_retryable"));
        };
        if !retryable {
            return Err(ServiceError::Fault("batch.not_retryable"));
        }
        let ticket = retained
            .tickets
            .iter_mut()
            .find(|t| t.photo_id == photo_id)
            .ok_or(ServiceError::Fault("batch.no_ticket"))?;
        let _verified = crate::reopen_and_verify(
            &ticket.path,
            ticket.source.identity,
            self.budget.config().max_source_bytes,
        )?;
        if let Some(dir) = target_dir {
            if !dir.is_dir() {
                return Err(ServiceError::Fault("target_directory"));
            }
            ticket.target = dir.join(&ticket.file_name);
        }
        let mut batch = retained.batch.clone();
        let tickets = retained.tickets.clone();
        let ticket = tickets
            .into_iter()
            .find(|t| t.photo_id == photo_id)
            .expect("刚找到的票");
        batch.items.retain(|i| i.photo_id == photo_id);
        if let Some(item) = batch.items.first_mut() {
            item.state = BatchItemState::Pending;
        }
        batch.done = false;
        batch.stopped = false;
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("batch"));
        }
        *slot = Some(ActiveBatch {
            id,
            batch,
            tickets: vec![ticket],
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
        });
        *retired = None;
        Ok(())
    }

    fn export_mark(
        &self,
        id: u64,
        photo_id: &str,
        state: BatchItemState,
    ) -> Result<(), ServiceError> {
        let mut slot = lock(&self.batch)?;
        let active = slot
            .as_mut()
            .filter(|a| a.id == id)
            .ok_or(ServiceError::Stale("batch"))?;
        if let Some(item) = active
            .batch
            .items
            .iter_mut()
            .find(|i| i.photo_id == photo_id)
        {
            item.state = state;
        }
        Ok(())
    }

    fn export_finish(&self, id: u64) -> Result<ExportBatch, ServiceError> {
        let mut slot = lock(&self.batch)?;
        if slot.as_ref().is_none_or(|a| a.id != id) {
            return Err(ServiceError::Stale("batch"));
        }
        let mut active = slot.take().ok_or(ServiceError::Stale("batch"))?;
        active.batch.done = true;
        if let Ok(mut retired) = lock(&self.retired_batch) {
            *retired = Some(crate::batch_export::RetiredBatch {
                batch: active.batch.clone(),
                tickets: active.tickets.clone(),
            });
        }
        if let Ok(mut last) = self.last_batch.lock() {
            *last = Some(active.batch.clone());
        }
        Ok(active.batch)
    }

    /// 执行一张冻结票：重验源 → 计划核对 → 共享成像 → 共用编码发布器。
    fn execute_ticket(
        &self,
        ticket: &ExportTicket,
        cancel: &AtomicBool,
    ) -> Result<crate::ExportResult, ServiceError> {
        self.execute_frozen(
            &crate::FrozenExport {
                snapshot: ticket.snapshot.clone(),
                source: ticket.source.clone(),
                path: ticket.path.clone(),
                plan_id: ticket.plan_id.clone(),
                format: ticket.format,
                size: ticket.size,
                target: ticket.target.clone(),
            },
            cancel,
        )
    }
}

/// 整批唯一命名：先保留每个不同的自然名，再按清单顺序给同名项加可用序号。
/// 序号避开其它自然名与已分配名，不探测磁盘；别名由最终发布裁决。
fn allocate_names(entries: &[WorkspaceEntry], extension: &str) -> Vec<String> {
    let natural: Vec<String> = entries
        .iter()
        .map(|e| {
            let stem = std::path::Path::new(&e.name)
                .file_stem()
                .map_or_else(|| e.name.clone(), |s| s.to_string_lossy().to_string());
            format!("{}.{}", safe_stem(&stem), extension)
        })
        .collect();
    let reserved: BTreeSet<String> = natural.iter().cloned().collect();
    let mut used = BTreeSet::new();
    natural
        .into_iter()
        .map(|name| {
            if used.insert(name.clone()) {
                return name;
            }
            let stem = name
                .strip_suffix(&format!(".{extension}"))
                .unwrap_or(&name)
                .to_string();
            let mut n = 2;
            loop {
                let candidate = format!("{stem}-{n}.{extension}");
                if !reserved.contains(&candidate) && used.insert(candidate.clone()) {
                    return candidate;
                }
                n += 1;
            }
        })
        .collect()
}

fn failed_ticket(
    entry: &WorkspaceEntry,
    req: &BatchExportRequest,
    file_name: String,
    reason: &'static str,
) -> ExportTicket {
    let _ = req;
    ExportTicket {
        photo_id: entry.photo_id.clone(),
        path: entry.path.clone(),
        source: crate::placeholder_export_source(),
        binding: SourceBinding::new(entry.path.clone(), "0".repeat(64)),
        snapshot: crate::placeholder_export_snapshot(),
        format: req.format,
        size: req.size,
        plan_id: String::new(),
        file_name,
        target: PathBuf::new(),
        prepare_failure: Some(reason.to_string()),
    }
}

fn snapshot_json_len(snapshot: &ImagingSnapshot) -> usize {
    // 元数据预算只需量级正确且确定：参数、局部、修补点的条目数是主要来源。
    snapshot.params.iter().count() * 64
        + snapshot.local_regions.len() * 256
        + snapshot.repair_spots.len() * 64
        + 512
}

fn resolve_scope(
    group: &Workspace,
    current: &str,
    scope: &ExportScope,
) -> Result<Vec<String>, ServiceError> {
    if group.find(current).is_none() {
        return Err(ServiceError::Fault("workspace.photo"));
    }
    let mut ids: Vec<String> = match scope {
        ExportScope::Current => vec![current.to_string()],
        ExportScope::Selected { selected_ids } => {
            if selected_ids.is_empty() {
                return Err(ServiceError::Fault("export.empty"));
            }
            selected_ids.clone()
        }
        ExportScope::All => group.entries.iter().map(|e| e.photo_id.clone()).collect(),
    };
    if ids.is_empty() || ids.len() > MAX_GROUP_ITEMS {
        return Err(ServiceError::Fault("export.empty"));
    }
    let mut seen = BTreeSet::new();
    ids.retain(|id| group.find(id).is_some() && seen.insert(id.clone()));
    let order: Vec<&str> = group.entries.iter().map(|e| e.photo_id.as_str()).collect();
    ids.sort_by_key(|id| order.iter().position(|x| *x == id).unwrap_or(usize::MAX));
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, name: &str) -> WorkspaceEntry {
        WorkspaceEntry {
            photo_id: id.into(),
            path: PathBuf::from(id),
            name: name.into(),
            failure: None,
        }
    }

    #[test]
    fn scope_expands_in_workspace_order_and_deduplicates() {
        let workspace = Workspace {
            id: "w1".into(),
            current: Some("p1".into()),
            entries: vec![
                entry("p3", "p3.png"),
                entry("p1", "p1.png"),
                entry("p2", "p2.png"),
            ],
        };
        let ids = resolve_scope(
            &workspace,
            "p1",
            &ExportScope::Selected {
                selected_ids: vec!["p2".into(), "p1".into(), "p2".into(), "missing".into()],
            },
        )
        .unwrap();
        assert_eq!(ids, vec!["p1", "p2"]);
    }

    #[test]
    fn real_writer_enospc_classification_is_retryable() {
        use lumicraft_io::{IoError, IoErrorCode, Stage};

        // C12-R04：Full PNG 写行／收尾的底层 ENOSPC 必须落到这里，
        // 不能因为流式编码器把它误标成 `io.encode.*` 而丢掉原票重试。
        let disk = ServiceError::Io(IoError::new(Stage::Publish, IoErrorCode::DiskWriteFailed));
        assert!(retryable(&disk));
        let encode = ServiceError::Io(IoError::new(Stage::Encode, IoErrorCode::EncodeFailed));
        assert!(!retryable(&encode));
    }

    #[test]
    fn names_avoid_other_natural_names_without_disk_probe() {
        let entries = vec![
            entry("1", "a.png"),
            entry("2", "a.jpg"),
            entry("3", "a-2.png"),
        ];
        let names = allocate_names(&entries, "png");
        assert_eq!(names, vec!["a.png", "a-3.png", "a-2.png"]);
    }
}
