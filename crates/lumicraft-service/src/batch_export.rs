//! C11 单张与批量导出：接纳 → 冻结 → 串行执行 → 可查询终态。
//!
//! 三道边界不可交换：先在会话／组锁内确定范围与当前确认，再在存档只读事务里冻结
//! 非当前项的原始行，最后才逐项探源、成像、编码、发布。票一旦建好就不再读实时
//! 勾选、草稿或后续确认；执行与重试都先验原片内容。
//!
//! 唯一的占用是批次工作位；全部终态（含失败／停止）都在同一处归还。

use std::collections::{BTreeSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lumicraft_core::{BoundInput, EditDocument, RenderTarget};
use serde::Deserialize;

use crate::archive::{
    FrozenArchive, Lookup, SourceBinding, StrictFrozenRow, StrictHeader, StrictRequest,
};
use crate::error::ServiceError;
use crate::export::OutputFormat;
use crate::export_manifest::{digest_bounded, strict_scope_ids};
#[cfg(test)]
use crate::export_probe::ExportProbePoint;
use crate::workspace::{MAX_GROUP_ITEMS, Workspace, WorkspaceEntry};
use crate::{EditorService, ImagingSnapshot, PreparedSource, SourceRef};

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
pub struct ExportVariantChoice {
    pub photo_id: String,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub revision_token: Option<String>,
}

/// UI03 R05：Current 范围展示时固定的完整来源确认。缺一不可，空身份分支显式给出，
/// 不靠空串回读实时状态补齐。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CurrentConfirmation {
    pub source_photo_id: String,
    /// 原片内容摘要，不含路径。
    pub binding_sha256: String,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    /// 合法首存前的空身份分支；与确切方案身份二选一。
    #[serde(default)]
    pub no_record: bool,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub revision_token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExportRequest {
    pub workspace_id: String,
    pub current_photo_id: String,
    pub activation_id: u64,
    pub base_revision: u64,
    /// 确认面板展示过的当前方案与修订身份；不回读实时状态补齐。
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub base_revision_token: Option<String>,
    /// UI03 R05：Current 范围正式接纳的来源确认；仅旧兼容调用缺省。
    #[serde(default)]
    pub current_confirmation: Option<CurrentConfirmation>,
    #[serde(default)]
    pub target_variants: Vec<ExportVariantChoice>,
    pub scope: ExportScope,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub target_dir: PathBuf,
    /// 单张可指定成片文件；批量必须为 `None`。
    pub target_file: Option<PathBuf>,
    /// FIX05：所选／整组必须带已展示的一次性清单 ID；当前范围不用。
    #[serde(default)]
    pub manifest_id: Option<u64>,
}

/// 冻结后的单项票；所有字段在接纳后不再变化。
#[derive(Debug, Clone)]
pub struct ExportTicket {
    pub photo_id: String,
    pub path: PathBuf,
    pub source: SourceRef,
    pub binding: SourceBinding,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
    pub snapshot: ImagingSnapshot,
    /// 已绑定输入：接纳后不再回读候选位置，随票共享租约。
    pub inputs: Vec<Arc<BoundInput>>,
    /// 接纳时冻结的 LUT 持有者；派工与重试只认票内绑定。
    pub local_lut: Option<lumicraft_core::VerifiedLut>,
    /// C14：接纳时冻结的确认人物覆盖；派工与重试只认票内绑定。
    pub person: Option<crate::person::PersonAttachment>,
    /// C15：接纳时冻结的确认皮肤精修与依赖；执行与重试只认票内绑定。
    pub skin: Option<crate::archive::SkinAttachment>,
    /// C16：接纳时冻结的确认形变；执行与重试只认票内绑定。
    pub warp: Option<crate::warp::WarpAttachment>,
    /// C17：接纳时冻结的确认美妆；在办持有租约，退役只留轻量原槽。
    pub makeup: Option<crate::archive::MakeupAttachment>,
    /// 原确认槽：仅有效形变／美妆保留，退役重取不读取活态方案。
    pub warp_slot: Option<lumicraft_core::WarpSlot>,
    pub makeup_slot: Option<lumicraft_core::MakeupSlot>,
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
                let (status, reason, file_name, bytes, attempt, retryable) = match &item.state {
                    BatchItemState::Pending => ("pending", None, None, None, None, false),
                    BatchItemState::Running => ("running", None, None, None, None, false),
                    BatchItemState::Published { file_name, bytes } => (
                        "published",
                        None,
                        Some(file_name.clone()),
                        Some(*bytes),
                        None,
                        false,
                    ),
                    BatchItemState::Failed {
                        reason,
                        attempt,
                        retryable,
                    } => (
                        "failed",
                        Some(reason.clone()),
                        None,
                        None,
                        Some(*attempt),
                        *retryable,
                    ),
                    BatchItemState::Cancelled { attempt } => {
                        ("cancelled", None, None, None, Some(*attempt), false)
                    }
                    BatchItemState::NotRun => ("notRun", None, None, None, None, false),
                    BatchItemState::Skipped { reason } => {
                        ("skipped", Some(reason.clone()), None, None, None, false)
                    }
                };
                serde_json::json!({
                    "photoId": item.photo_id,
                    "status": status,
                    "reason": reason,
                    "fileName": file_name,
                    "bytes": bytes,
                    "attempt": attempt,
                    // UI03 R06：权威的可重试投影，不靠错误码前缀或外部资源猜测。
                    "retryable": retryable,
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
    /// 在办重试：由唯一驱动在本轮队列里重新领取，不另起驱动。
    pub retry: Option<String>,
    /// UI03 R07：退役重试时同批其他项仍有效的轻量原票。终态重建时并回，
    /// 不让只点了一项的重试抹掉同批其他结果与原票资格。
    pub retained_tickets: Vec<RetiredTicket>,
}

/// 终态只留重试所需的原票约束与轻量元数据，不持有资源字节或租约。
#[derive(Debug, Clone)]
pub struct RetiredTicket {
    pub photo_id: String,
    pub path: PathBuf,
    pub source: crate::SourceRef,
    pub binding: SourceBinding,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
    pub snapshot: ImagingSnapshot,
    pub skin: Option<crate::archive::SkinAttachment>,
    pub skin_slot: Option<lumicraft_core::SkinSlot>,
    pub warp_slot: Option<lumicraft_core::WarpSlot>,
    pub makeup_slot: Option<lumicraft_core::MakeupSlot>,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub plan_id: String,
    pub file_name: String,
    pub target: PathBuf,
    pub attempt: u64,
}

#[derive(Debug)]
pub struct RetiredBatch {
    pub batch: ExportBatch,
    pub tickets: Vec<RetiredTicket>,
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

/// UI03 R05：Current 正式接纳核对展示时固定的来源确认；无确认走旧兼容路径。
/// 状态锁内调用，不回读实时状态补齐缺参；未首存须显式 `no_record`。
fn verify_current_identity(
    req: &BatchExportRequest,
    group: &Workspace,
    state: &crate::ServiceState,
) -> Result<(), ServiceError> {
    let identity = state.variant.as_ref();
    let Some(confirmed) = req.current_confirmation.as_ref() else {
        // 旧兼容：空身份由权威状态补齐；显式且不匹配的身份仍拒绝。
        if req
            .variant_id
            .as_deref()
            .is_some_and(|id| !id.is_empty() && identity.is_none_or(|v| v.variant_id != id))
            || req.base_revision_token.as_deref().is_some_and(|token| {
                !token.is_empty() && identity.is_none_or(|v| v.revision_token != token)
            })
        {
            return Err(ServiceError::Stale("variant"));
        }
        return Ok(());
    };
    let current_ok = group.current.as_deref() == Some(confirmed.source_photo_id.as_str())
        && req.current_photo_id == confirmed.source_photo_id;
    let binding = state
        .binding
        .as_ref()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let base_ok = confirmed.binding_sha256 == binding.sha256
        && confirmed.activation_id == req.activation_id
        && confirmed.base_revision == req.base_revision;
    let variant_ok = if confirmed.no_record {
        // 合法尚未物化方案身份：未建档或首次保存后的空默认行都算。
        identity.is_none_or(|v| v.variant_id.is_empty() && v.revision_token.is_empty())
    } else {
        let id_ok = confirmed
            .variant_id
            .as_deref()
            .is_some_and(|id| !id.is_empty());
        let token_ok = confirmed
            .revision_token
            .as_deref()
            .is_some_and(|t| !t.is_empty());
        id_ok
            && token_ok
            && identity.is_some_and(|v| {
                confirmed.variant_id.as_deref() == Some(v.variant_id.as_str())
                    && confirmed.revision_token.as_deref() == Some(v.revision_token.as_str())
            })
    };
    if !current_ok || !base_ok || !variant_ok {
        return Err(ServiceError::Stale("export.current"));
    }
    Ok(())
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
    variant_id: Option<String>,
    revision_token: Option<String>,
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
        if !matches!(req.scope, ExportScope::Current) {
            if req.manifest_id.is_none() {
                // 保留旧范围的结构错误，但合法范围也不能靠裸请求放行。
                if let Ok(state) = lock(&self.state)
                    && let Some(group) = &state.workspace
                    && let Some(current) = &group.current
                    && let Err(error) = strict_scope_ids(group, current, &req.scope)
                {
                    return Err(error);
                }
                return Err(ServiceError::Stale("manifest.none"));
            }
            if !req.target_dir.is_dir() {
                return Err(ServiceError::Fault("target_directory"));
            }
            self.begin_manifest_verify()?;
            let result = self.export_begin_with_manifest(req);
            self.end_manifest_verify();
            return result;
        }
        if self.batch_busy() {
            return Ok(BatchStart::Busy);
        }
        if !req.target_dir.is_dir() {
            return Err(ServiceError::Fault("target_directory"));
        }
        // 接纳锁内一次取会话、账本与组：范围与当前确认在同一边界固定。
        let (
            group,
            current_source,
            current_binding,
            current_variant,
            current_token,
            current_snapshot,
            current_skin_slot,
            current_warp_slot,
            current_makeup_slot,
        ) = {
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
            // UI03 R05：Current 正式接纳核对展示时固定的来源确认；兼容路径如旧。
            verify_current_identity(req, &group, &state)?;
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
                state.variant.as_ref().map(|v| v.variant_id.clone()),
                state.variant.as_ref().map(|v| v.revision_token.clone()),
                snapshot,
                ledger.confirmed().skin.clone(),
                ledger.confirmed().warp.clone(),
                ledger.confirmed().makeup.clone(),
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
            let (
                snapshot,
                source,
                binding,
                variant_id,
                revision_token,
                skin_slot,
                warp_slot,
                makeup_slot,
            ) = if is_current {
                (
                    current_snapshot.clone(),
                    current_source.clone(),
                    current_binding.clone(),
                    current_variant.clone(),
                    current_token.clone(),
                    current_skin_slot.clone(),
                    current_warp_slot.clone(),
                    current_makeup_slot.clone(),
                )
            } else if entry.failure.is_some() {
                tickets.push(failed_ticket(
                    entry,
                    req,
                    file_name,
                    "source.unavailable".to_string(),
                ));
                continue;
            } else {
                let choice = req
                    .target_variants
                    .iter()
                    .find(|choice| choice.photo_id == entry.photo_id);
                match self.prepare_noncurrent(
                    entry,
                    &frozen,
                    choice.and_then(|choice| choice.variant_id.as_deref()),
                    choice.and_then(|choice| choice.revision_token.as_deref()),
                ) {
                    Ok(item) => {
                        let Ok(snapshot) = Self::snapshot_for(&item) else {
                            tickets.push(failed_ticket(
                                entry,
                                req,
                                file_name,
                                "document.invalid".to_string(),
                            ));
                            continue;
                        };
                        (
                            snapshot,
                            item.source,
                            item.binding,
                            item.variant_id,
                            item.revision_token,
                            item.document.skin.clone(),
                            item.document.warp.clone(),
                            item.document.makeup.clone(),
                        )
                    }
                    Err(reason) => {
                        tickets.push(failed_ticket(entry, req, file_name, reason.to_string()));
                        continue;
                    }
                }
            };
            // 引用从这份已确认快照取；绑定在接纳边界逐项完成，失败只留回执。
            let snapshot = self.capture_external(&snapshot);
            let inputs = match self.prepare_external(&snapshot.external_refs) {
                Ok(inputs) => inputs,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            metadata = metadata
                .saturating_add(snapshot_json_len(&snapshot))
                .saturating_add(warp_metadata_len(warp_slot.as_ref()));
            if metadata > MAX_TICKET_METADATA_BYTES {
                return Err(ServiceError::Budget("batch_metadata"));
            }
            let local_lut = match self.prepare_local_lut(&snapshot) {
                Ok(lut) => lut,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let target = req.size.render_target();
            let person = match crate::person::resolve_person_attachment(self, &snapshot) {
                Ok(person) => person,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let skin = match crate::skin::resolve_skin_attachment(
                self,
                &snapshot,
                skin_slot.as_ref(),
                person.as_ref(),
            ) {
                Ok(skin) => skin,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let warp = match crate::warp::resolve_warp_attachment(
                self,
                &snapshot,
                warp_slot.as_ref(),
                person.as_ref(),
            ) {
                Ok(warp) => warp,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let makeup = match crate::makeup::resolve_makeup_attachment(
                self,
                &snapshot,
                makeup_slot.as_ref(),
                person.as_ref(),
            ) {
                Ok(makeup) => makeup,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let plan = match crate::person::compile_plan_with_deps(
                &snapshot,
                target,
                &inputs,
                local_lut.as_ref(),
                person.as_ref(),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
            ) {
                Ok(plan) => plan,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.to_string()));
                    continue;
                }
            };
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
                variant_id,
                revision_token,
                snapshot,
                inputs,
                local_lut,
                person,
                skin,
                warp_slot: warp.as_ref().and(warp_slot),
                warp,
                makeup,
                makeup_slot: makeup_slot.clone(),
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
        // UI03 R05：装批位前的短锁重验——身份在冻结后失效则不立批。
        if req.current_confirmation.is_some() {
            let state = lock(&self.state)?;
            if verify_current_identity(req, &group, &state).is_err() {
                return Err(ServiceError::Stale("export.current"));
            }
        }
        *slot = Some(ActiveBatch {
            id,
            batch: batch.clone(),
            tickets,
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
            retry: None,
            retained_tickets: Vec::new(),
        });
        if let Ok(mut last) = self.last_batch.lock() {
            *last = None;
        }
        Ok(BatchStart::Accepted(batch))
    }

    /// FIX05 D3 · 所选／整组接纳：清单表头 → 逐项重验 → 同事务严格冻结 → 原子装批位。
    /// 与当前范围的两条路径不共用宽松入口；`Busy` 不消费仍有效的清单。
    #[allow(clippy::too_many_lines)]
    fn export_begin_with_manifest(
        &self,
        req: &BatchExportRequest,
    ) -> Result<BatchStart, ServiceError> {
        let wanted_id = req
            .manifest_id
            .ok_or(ServiceError::Stale("manifest.none"))?;
        let (manifest, stored_bindings) = {
            let state = lock(&self.manifest)?;
            let found = state
                .current
                .as_ref()
                .ok_or(ServiceError::Stale("manifest.none"))?;
            if found.manifest_id != wanted_id {
                return Err(ServiceError::Stale("manifest.id"));
            }
            (found.clone(), state.bindings.clone())
        };
        let (
            group,
            current_source,
            current_binding,
            current_variant,
            current_token,
            _current_snapshot,
            current_document,
            current_revision,
        ) = {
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
            // UI03 R05：Current 正式接纳核对展示时固定的来源确认；兼容路径如旧。
            verify_current_identity(req, &group, &state)?;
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
                state.variant.as_ref().map(|v| v.variant_id.clone()),
                state.variant.as_ref().map(|v| v.revision_token.clone()),
                snapshot,
                ledger.confirmed().clone(),
                ledger.revision(),
            )
        };
        if manifest.workspace_id != req.workspace_id
            || manifest.current_photo_id != req.current_photo_id
            || manifest.activation_id != req.activation_id
            || manifest.base_revision != req.base_revision
            || manifest.variant_id.as_deref() != req.variant_id.as_deref()
            || manifest.revision_token.as_deref() != req.base_revision_token.as_deref()
        {
            return Err(ServiceError::Stale("manifest.header"));
        }
        let ids = strict_scope_ids(&group, &req.current_photo_id, &req.scope)?;
        if ids != manifest.photo_ids() {
            return Err(ServiceError::Stale("manifest.scope"));
        }
        let entries = ids
            .iter()
            .map(|id| {
                group
                    .find(id)
                    .cloned()
                    .ok_or(ServiceError::Fault("workspace.photo"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let still_live = || {
            lock(&self.manifest).is_ok_and(|state| {
                state
                    .current
                    .as_ref()
                    .is_some_and(|m| m.manifest_id == wanted_id)
            })
        };
        let max_bytes = self.budget.config().max_source_bytes;
        let mut verified: Vec<Option<PreparedSource>> = Vec::with_capacity(entries.len());
        let mut source_failures: Vec<Option<String>> = vec![None; entries.len()];
        for (index, entry) in entries.iter().enumerate() {
            let (canonical, sha) = match digest_bounded(&entry.path, max_bytes, &still_live) {
                Ok(pair) => pair,
                Err(error) => {
                    source_failures[index] = Some(error.stable_code());
                    verified.push(None);
                    continue;
                }
            };
            let stored = stored_bindings
                .get(index)
                .ok_or(ServiceError::Stale("manifest.bindings"))?;
            if stored.canonical_path != canonical || stored.sha256 != sha {
                source_failures[index] = Some("source.changed".to_string());
                verified.push(None);
                continue;
            }
            if let Ok(prepared) = self.prepare_source(&entry.path) {
                if entry.photo_id == req.current_photo_id
                    && (prepared.binding != current_binding || sha != current_binding.sha256)
                {
                    source_failures[index] = Some("source.changed".to_string());
                    verified.push(None);
                } else {
                    verified.push(Some(prepared));
                }
            } else {
                source_failures[index] = Some("source.unavailable".to_string());
                verified.push(None);
            }
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        if current_token.as_deref().is_none_or(str::is_empty) {
            let headers = archive.strict_headers(std::slice::from_ref(&current_binding))?;
            if !matches!(headers.first(), Some(StrictHeader::NoRecord)) {
                return Err(ServiceError::Stale("manifest.current"));
            }
        }
        // 这次只读事务就是非当前项的冻结截止点；安装批位之前的指针变化不再回读。
        let mut requests = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if entry.photo_id == req.current_photo_id
                || source_failures[index].is_some()
                || manifest
                    .row(&entry.photo_id)
                    .is_some_and(|row| row.kind == "unavailable")
            {
                continue;
            }
            let row = manifest
                .row(&entry.photo_id)
                .ok_or(ServiceError::Stale("manifest.row"))?;
            let prepared = verified[index]
                .as_ref()
                .ok_or(ServiceError::Fault("source.unavailable"))?;
            requests.push(StrictRequest {
                binding: prepared.binding.clone(),
                variant_id: row.variant_id.clone().unwrap_or_default(),
                revision_token: row.revision_token.clone().unwrap_or_default(),
                kind: prepared.info.source_kind,
                extent: prepared.info.effective_size,
            });
        }
        let frozen = if requests.is_empty() {
            Vec::new()
        } else {
            archive.strict_frozen_rows(&requests, MAX_TICKET_METADATA_BYTES)?
        };
        // 测试专用相位握手：截止点已过、批位未装；不新增生产等待点。
        #[cfg(test)]
        self.probe_wait(ExportProbePoint::ManifestFrozenBeforeInstall);
        let mut frozen_iter = frozen.into_iter();
        let names = allocate_names(&entries, req.format.extension());
        let mut metadata = 0usize;
        let mut tickets = Vec::with_capacity(entries.len());
        for (index, (entry, file_name)) in entries.iter().zip(names).enumerate() {
            if let Some(reason) = &source_failures[index] {
                tickets.push(failed_ticket(entry, req, file_name, reason.clone()));
                continue;
            }
            let row = manifest
                .row(&entry.photo_id)
                .ok_or(ServiceError::Stale("manifest.row"))?;
            let prepared = if entry.photo_id == req.current_photo_id {
                PreparedItem {
                    source: current_source.clone(),
                    binding: current_binding.clone(),
                    variant_id: current_variant.clone(),
                    revision_token: current_token.clone(),
                    document: current_document.clone(),
                    revision: current_revision,
                }
            } else if row.kind == "unavailable" {
                tickets.push(failed_ticket(
                    entry,
                    req,
                    file_name,
                    row.reason.unwrap_or("archive.unavailable").to_string(),
                ));
                continue;
            } else {
                let source = verified[index]
                    .as_ref()
                    .ok_or(ServiceError::Fault("source.unavailable"))?;
                match frozen_iter.next() {
                    Some(StrictFrozenRow::Matched(record)) => PreparedItem {
                        source: source.session.source.clone(),
                        binding: source.binding.clone(),
                        variant_id: row.variant_id.clone(),
                        revision_token: Some(record.revision_token.clone()),
                        document: record.document,
                        revision: record.revision,
                    },
                    Some(StrictFrozenRow::NoRecord) if row.kind == "noRecord" => PreparedItem {
                        source: source.session.source.clone(),
                        binding: source.binding.clone(),
                        variant_id: None,
                        revision_token: None,
                        document: EditDocument::baseline(),
                        revision: 0,
                    },
                    other => {
                        let reason = match other {
                            Some(StrictFrozenRow::Unavailable(code)) => code,
                            _ => "variant.stale",
                        };
                        tickets.push(failed_ticket(entry, req, file_name, reason.to_string()));
                        continue;
                    }
                }
            };
            let snapshot = match Self::snapshot_for(&prepared) {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let snapshot = self.capture_external(&snapshot);
            let inputs = match self.prepare_external(&snapshot.external_refs) {
                Ok(inputs) => inputs,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            metadata = metadata
                .saturating_add(snapshot_json_len(&snapshot))
                .saturating_add(warp_metadata_len(prepared.document.warp.as_ref()));
            if metadata > MAX_TICKET_METADATA_BYTES {
                return Err(ServiceError::Budget("batch_metadata"));
            }
            let local_lut = match self.prepare_local_lut(&snapshot) {
                Ok(lut) => lut,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let target = req.size.render_target();
            let person = match crate::person::resolve_person_attachment(self, &snapshot) {
                Ok(person) => person,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let skin = match crate::skin::resolve_skin_attachment(
                self,
                &snapshot,
                prepared.document.skin.as_ref(),
                person.as_ref(),
            ) {
                Ok(skin) => skin,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let warp = match crate::warp::resolve_warp_attachment(
                self,
                &snapshot,
                prepared.document.warp.as_ref(),
                person.as_ref(),
            ) {
                Ok(warp) => warp,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let makeup = match crate::makeup::resolve_makeup_attachment(
                self,
                &snapshot,
                prepared.document.makeup.as_ref(),
                person.as_ref(),
            ) {
                Ok(makeup) => makeup,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let plan = match crate::person::compile_plan_with_deps(
                &snapshot,
                target,
                &inputs,
                local_lut.as_ref(),
                person.as_ref(),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
            ) {
                Ok(plan) => plan,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.to_string()));
                    continue;
                }
            };
            let target_path = req.target_dir.join(&file_name);
            tickets.push(ExportTicket {
                photo_id: entry.photo_id.clone(),
                path: entry.path.clone(),
                source: prepared.source,
                binding: prepared.binding,
                variant_id: prepared.variant_id,
                revision_token: prepared.revision_token,
                snapshot,
                inputs,
                local_lut,
                person,
                skin,
                warp_slot: warp.as_ref().and(prepared.document.warp.clone()),
                warp,
                makeup,
                makeup_slot: prepared.document.makeup,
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
        // `state → batch → manifest` 的短锁序：锁内只比较与安装，不做 I/O。
        let state = lock(&self.state)?;
        if state
            .workspace
            .as_ref()
            .is_none_or(|g| g.id != req.workspace_id)
            || state.activation_id != req.activation_id
            || state
                .ledger
                .as_ref()
                .is_none_or(|ledger| ledger.is_frozen() || ledger.revision() != req.base_revision)
        {
            return Err(ServiceError::Stale("manifest.context"));
        }
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Ok(BatchStart::Busy);
        }
        let mut manifest_state = lock(&self.manifest)?;
        if manifest_state
            .current
            .as_ref()
            .is_none_or(|m| m.manifest_id != wanted_id)
        {
            return Err(ServiceError::Stale("manifest.consumed"));
        }
        manifest_state.current = None;
        manifest_state.bindings.clear();
        drop(manifest_state);
        *slot = Some(ActiveBatch {
            id,
            batch: batch.clone(),
            tickets,
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
            retry: None,
            retained_tickets: Vec::new(),
        });
        drop(slot);
        drop(state);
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
        variant_id: Option<&str>,
        revision_token: Option<&str>,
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
        let (document, revision, token) = match crate::archive::Archive::lookup_frozen_variant(
            frozen, &binding, variant_id, kind, extent,
        ) {
            Lookup::Matched(record) => (record.document, record.revision, record.revision_token),
            Lookup::Clean => (EditDocument::baseline(), 0, String::new()),
            Lookup::SourceChanged { .. } => return Err("source.changed"),
            Lookup::Incompatible(_) => return Err("archive.incompatible"),
        };
        if revision_token.is_some_and(|expected| expected != token) {
            return Err("variant.stale");
        }
        Ok(PreparedItem {
            source: prepared.session.source.clone(),
            binding,
            variant_id: variant_id.map(str::to_string),
            revision_token: Some(token),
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
        let mut queue: VecDeque<String> = {
            let slot = lock(&self.batch)?;
            let active = slot
                .as_ref()
                .filter(|a| a.id == id)
                .ok_or(ServiceError::Stale("batch"))?;
            active
                .batch
                .items
                .iter()
                .filter(|item| matches!(item.state, BatchItemState::Pending))
                .map(|item| item.photo_id.clone())
                .collect()
        };
        while let Some(photo_id) = queue.pop_front() {
            // 停止、领取与尝试号在同一锁边界仲裁：停止先落就不再派工。
            let claim = {
                let mut slot = lock(&self.batch)?;
                let active = slot
                    .as_mut()
                    .filter(|a| a.id == id)
                    .ok_or(ServiceError::Stale("batch"))?;
                let Some(item) = active
                    .batch
                    .items
                    .iter_mut()
                    .find(|item| item.photo_id == photo_id)
                else {
                    continue;
                };
                if !matches!(item.state, BatchItemState::Pending) {
                    continue;
                }
                let Some(ticket) = active
                    .tickets
                    .iter()
                    .find(|ticket| ticket.photo_id == photo_id && ticket.prepare_failure.is_none())
                    .cloned()
                else {
                    item.state = BatchItemState::Failed {
                        reason: "batch.no_ticket".to_string(),
                        retryable: false,
                        attempt: 0,
                    };
                    continue;
                };
                if active.stop.load(Ordering::SeqCst) {
                    item.state = BatchItemState::NotRun;
                    active.batch.stopped = true;
                    continue;
                }
                let attempt = active.attempts.entry(photo_id.clone()).or_insert(0);
                *attempt += 1;
                let attempt = *attempt;
                item.state = BatchItemState::Running;
                (ticket, Arc::clone(&active.current_cancel), attempt)
            };
            let (ticket, cancel, attempt) = claim;
            cancel.store(false, Ordering::SeqCst);
            let result = self.execute_ticket(&ticket, &cancel);
            let (state, release) = match result {
                Ok(report) => (
                    BatchItemState::Published {
                        file_name: ticket.file_name.clone(),
                        bytes: report.bytes,
                    },
                    true,
                ),
                Err(ServiceError::Cancelled(_)) => (BatchItemState::Cancelled { attempt }, true),
                Err(error) => {
                    let retry = retryable(&error);
                    (
                        BatchItemState::Failed {
                            reason: error.stable_code(),
                            retryable: retry,
                            attempt,
                        },
                        !retry,
                    )
                }
            };
            // 迟到回包按尝试号拒绝，不覆盖更新的重试结果。
            self.export_mark_attempt(id, &photo_id, attempt, state);
            if release {
                self.release_ticket_inputs(id, &photo_id);
            }
            // 在办重试必须由同一驱动重新领取；只在这一轮队列里插队。
            #[cfg(test)]
            self.probe_wait(ExportProbePoint::RetryBeforeTake);
            let next = {
                let mut slot = lock(&self.batch)?;
                let active = slot.as_mut().filter(|a| a.id == id);
                active
                    .filter(|a| !a.stop.load(Ordering::SeqCst))
                    .and_then(|a| a.retry.take())
            };
            if let Some(next) = next {
                queue.push_front(next);
            }
        }
        self.export_finish(id)
    }

    /// 本机取证：在派工前从已经接纳的单张原票读取实际冻结规格与成像身份。
    #[doc(hidden)]
    #[must_use]
    pub fn export_identity_for_evidence(&self, id: u64) -> Option<serde_json::Value> {
        let guard = self.batch.lock().ok()?;
        let active = guard.as_ref().filter(|batch| batch.id == id)?;
        let [ticket] = &active.tickets[..] else {
            return None;
        };
        if ticket.prepare_failure.is_some() {
            return None;
        }
        let plan = crate::person::compile_plan_with_deps(
            &ticket.snapshot,
            ticket.size.render_target(),
            &ticket.inputs,
            ticket.local_lut.as_ref(),
            ticket.person.as_ref(),
            ticket.skin.as_ref().map(|attachment| &attachment.binding),
            ticket.warp.as_ref().map(|attachment| &attachment.binding),
            ticket.makeup.as_ref().map(|attachment| &attachment.binding),
        )
        .ok()?;
        (plan.plan_id == ticket.plan_id).then(|| {
            serde_json::json!({
                "batchId": id,
                "photoId": ticket.photo_id,
                "variantId": ticket.variant_id,
                "revision": ticket.snapshot.revision,
                "revisionToken": ticket.revision_token,
                "imagingId": plan.imaging_id,
                "format": ticket.format.as_str(),
                "size": ticket.size.as_str(),
            })
        })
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

    /// 正式重试入口：终态恢复后由这里启动唯一工作者，失败不遗留 `Pending`。
    ///
    /// # Errors
    ///
    /// 批次或照片不存在、不可重试、目标目录非法、原片变化或启动工作失败。
    pub fn export_retry_with_worker(
        self: &Arc<Self>,
        id: u64,
        photo_id: &str,
        target_dir: Option<&PathBuf>,
        expected_attempt: Option<u64>,
    ) -> Result<(), ServiceError> {
        let terminal = lock(&self.retired_batch)?
            .as_ref()
            .is_some_and(|retired| retired.batch.id == id);
        self.export_retry(id, photo_id, target_dir, expected_attempt)?;
        if terminal && let Err(error) = self.export_start(id) {
            // 启动失败：把刚恢复的票退回可诊断的失败终态，批位与临时占用都归还。
            if let Ok(mut slot) = lock(&self.batch)
                && let Some(active) = slot.take()
            {
                let mut batch = active.batch;
                batch.done = true;
                if let Some(item) = batch
                    .items
                    .iter_mut()
                    .find(|item| item.photo_id == photo_id)
                {
                    item.state = BatchItemState::Failed {
                        reason: error.stable_code(),
                        retryable: true,
                        attempt: active.attempts.get(photo_id).copied().unwrap_or(0),
                    };
                }
                if let Ok(mut retired) = lock(&self.retired_batch) {
                    let mut rollback_tickets: Vec<RetiredTicket> = active
                        .tickets
                        .iter()
                        .map(|ticket| RetiredTicket {
                            photo_id: ticket.photo_id.clone(),
                            path: ticket.path.clone(),
                            source: ticket.source.clone(),
                            binding: ticket.binding.clone(),
                            variant_id: ticket.variant_id.clone(),
                            revision_token: ticket.revision_token.clone(),
                            snapshot: ticket.snapshot.clone(),
                            skin: ticket.skin.clone(),
                            skin_slot: None,
                            warp_slot: ticket.warp_slot.clone(),
                            makeup_slot: ticket.makeup_slot.clone(),
                            format: ticket.format,
                            size: ticket.size,
                            plan_id: ticket.plan_id.clone(),
                            file_name: ticket.file_name.clone(),
                            target: ticket.target.clone(),
                            attempt: active.attempts.get(&ticket.photo_id).copied().unwrap_or(0),
                        })
                        .collect();
                    // UI03 R07/R08：启动失败也保留同批其他有效原票，不因回滚丢失。
                    for retained in active.retained_tickets.iter().cloned() {
                        if !rollback_tickets
                            .iter()
                            .any(|t| t.photo_id == retained.photo_id)
                        {
                            rollback_tickets.push(retained);
                        }
                    }
                    *retired = Some(RetiredBatch {
                        batch,
                        tickets: rollback_tickets,
                    });
                }
            }
            return Err(error);
        }
        Ok(())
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
        expected_attempt: Option<u64>,
    ) -> Result<(), ServiceError> {
        // 原批可能已终态：终态只留轻量原票，按另一条两段核验路径恢复。
        {
            let slot = lock(&self.batch)?;
            if slot.as_ref().is_none_or(|a| a.id != id) {
                drop(slot);
                return self.retry_retired(id, photo_id, target_dir, expected_attempt);
            }
        }
        let (path, source, attempt) = {
            let slot = lock(&self.batch)?;
            let active = slot
                .as_ref()
                .filter(|a| a.id == id)
                .ok_or(ServiceError::Stale("batch"))?;
            let item = active
                .batch
                .items
                .iter()
                .find(|i| i.photo_id == photo_id)
                .ok_or(ServiceError::Fault("batch.photo"))?;
            let BatchItemState::Failed {
                retryable, attempt, ..
            } = &item.state
            else {
                return Err(ServiceError::Fault("batch.not_retryable"));
            };
            // UI03 R06：调用者给的失败尝试必须与初读到的失败尝试一致。
            if !retryable || expected_attempt.is_some_and(|expected| expected != *attempt) {
                return Err(ServiceError::Fault("batch.not_retryable"));
            }
            let ticket = active
                .tickets
                .iter()
                .find(|t| t.photo_id == photo_id && t.prepare_failure.is_none())
                .ok_or(ServiceError::Fault("batch.no_ticket"))?;
            (ticket.path.clone(), ticket.source.clone(), *attempt)
        };
        // C31/T07：在办重试的锁外重验走单一句柄限读接缝（仅核验，租约随函数结束归还）。
        // 失败不改回执、不清冻结值，也不碰停止标记。
        let (_verified, _verify_lease) = self.reopen_verified(&path, source.identity)?;
        if let Some(dir) = target_dir
            && !dir.is_dir()
        {
            return Err(ServiceError::Fault("target_directory"));
        }
        let mut slot = lock(&self.batch)?;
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
            retryable,
            attempt: current,
            ..
        } = &item.state
        else {
            return Err(ServiceError::Fault("batch.not_retryable"));
        };
        if !retryable
            || *current != attempt
            || expected_attempt.is_some_and(|expected| expected != *current)
            || active.retry.is_some()
        {
            // 在办重试槽已被占用／尝试失配：拒绝且不改行。
            return Err(ServiceError::Fault("batch.not_retryable"));
        }
        if let Some(ticket) = active.tickets.iter_mut().find(|t| t.photo_id == photo_id)
            && let Some(dir) = target_dir
        {
            ticket.target = dir.join(&ticket.file_name);
        }
        item.state = BatchItemState::Pending;
        active.retry = Some(photo_id.to_string());
        active.batch.done = false;
        // 停止先提交就不被在办重试撤销：stop 与 stopped 都原样保留。
        Ok(())
    }

    /// 从已终态批次中重试指定失败项：恢复票与状态到唯一工作位。
    #[allow(clippy::too_many_lines)]
    fn retry_retired(
        &self,
        id: u64,
        photo_id: &str,
        target_dir: Option<&PathBuf>,
        expected_attempt: Option<u64>,
    ) -> Result<(), ServiceError> {
        let original = {
            let retired = lock(&self.retired_batch)?;
            let retained = retired
                .as_ref()
                .filter(|r| r.batch.id == id)
                .ok_or(ServiceError::Stale("batch"))?;
            let item = retained
                .batch
                .items
                .iter()
                .find(|i| i.photo_id == photo_id)
                .ok_or(ServiceError::Fault("batch.photo"))?;
            let BatchItemState::Failed {
                retryable, attempt, ..
            } = &item.state
            else {
                return Err(ServiceError::Fault("batch.not_retryable"));
            };
            if !retryable || expected_attempt.is_some_and(|expected| expected != *attempt) {
                return Err(ServiceError::Fault("batch.not_retryable"));
            }
            let ticket = retained
                .tickets
                .iter()
                .find(|t| t.photo_id == photo_id)
                .ok_or(ServiceError::Fault("batch.no_ticket"))?
                .clone();
            (ticket, *attempt)
        };
        // C31/T07：终态重试的锁外重验走单一句柄限读接缝（仅核验，租约随函数结束归还）。
        // 再按原引用核对候选并重新租额度；任一步失败都不改回执。
        let (_verified, _verify_lease) =
            self.reopen_verified(&original.0.path, original.0.source.identity)?;
        let inputs = self.prepare_external(&original.0.snapshot.external_refs)?;
        // C30 D5：改变原回执或派工前，用重取的等价绑定重建同身份计划并核对。
        // 内容不等价 ⇒ 计划身份改变 ⇒ 保留原回执与可重试资格，不发布替代成片。
        let retry_target = original.0.size.render_target();
        // 终态票不持有租约：按原快照引用重新准备，再用原计划身份核验等价输入。
        let retry_lut = self.prepare_local_lut(&original.0.snapshot)?;
        let retry_person = crate::person::resolve_person_attachment(self, &original.0.snapshot)?;
        let retry_skin = if original.0.skin.is_some() {
            crate::skin::resolve_skin_attachment(
                self,
                &original.0.snapshot,
                original.0.skin_slot.as_ref(),
                retry_person.as_ref(),
            )?
        } else {
            None
        };
        let retry_warp = crate::warp::resolve_warp_attachment(
            self,
            &original.0.snapshot,
            original.0.warp_slot.as_ref(),
            retry_person.as_ref(),
        )?;
        let retry_makeup = if original.0.makeup_slot.is_some() {
            crate::makeup::resolve_makeup_attachment(
                self,
                &original.0.snapshot,
                original.0.makeup_slot.as_ref(),
                retry_person.as_ref(),
            )?
        } else {
            None
        };
        let retry_plan = crate::person::compile_plan_with_deps(
            &original.0.snapshot,
            retry_target,
            &inputs,
            retry_lut.as_ref(),
            retry_person.as_ref(),
            retry_skin.as_ref().map(|attachment| &attachment.binding),
            retry_warp.as_ref().map(|attachment| &attachment.binding),
            retry_makeup.as_ref().map(|attachment| &attachment.binding),
        )?;
        if retry_plan.plan_id != original.0.plan_id {
            return Err(ServiceError::Stale("plan"));
        }
        if let Some(dir) = target_dir
            && !dir.is_dir()
        {
            return Err(ServiceError::Fault("target_directory"));
        }
        let mut retired = lock(&self.retired_batch)?;
        let retained = retired
            .as_ref()
            .filter(|r| r.batch.id == id)
            .ok_or(ServiceError::Stale("batch"))?;
        let item = retained
            .batch
            .items
            .iter()
            .find(|i| i.photo_id == photo_id)
            .ok_or(ServiceError::Fault("batch.photo"))?;
        let BatchItemState::Failed {
            retryable,
            attempt: current,
            ..
        } = &item.state
        else {
            return Err(ServiceError::Fault("batch.not_retryable"));
        };
        if !retryable
            || *current != original.1
            || expected_attempt.is_some_and(|expected| expected != *current)
        {
            return Err(ServiceError::Fault("batch.not_retryable"));
        }
        let mut batch = retained.batch.clone();
        // UI03 R07：保留整批权威行与同行其他仍有效的原票，只让所点行改目录和尝试。
        let retained_tickets: Vec<RetiredTicket> = retained
            .tickets
            .iter()
            .filter(|t| t.photo_id != photo_id)
            .cloned()
            .collect();
        let (constraint, attempt) = original;
        let target = match target_dir {
            Some(dir) => dir.join(&constraint.file_name),
            None => constraint.target,
        };
        let ticket = ExportTicket {
            photo_id: constraint.photo_id,
            path: constraint.path,
            source: constraint.source,
            binding: constraint.binding,
            variant_id: constraint.variant_id,
            revision_token: constraint.revision_token,
            snapshot: constraint.snapshot,
            inputs,
            local_lut: retry_lut,
            person: retry_person,
            skin: retry_skin,
            warp: retry_warp,
            makeup: retry_makeup,
            warp_slot: constraint.warp_slot,
            makeup_slot: constraint.makeup_slot,
            format: constraint.format,
            size: constraint.size,
            plan_id: constraint.plan_id,
            file_name: constraint.file_name,
            target,
            prepare_failure: None,
        };
        // 不再 retain：整批行都留下，只把所点行恢复到 Pending。
        if let Some(item) = batch.items.iter_mut().find(|i| i.photo_id == photo_id) {
            item.state = BatchItemState::Pending;
        }
        batch.done = false;
        batch.stopped = false;
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("batch"));
        }
        let mut attempts = std::collections::HashMap::new();
        attempts.insert(photo_id.to_owned(), attempt);
        *slot = Some(ActiveBatch {
            id,
            batch,
            tickets: vec![ticket],
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts,
            retry: None,
            retained_tickets,
        });
        *retired = None;
        Ok(())
    }

    /// 只给当前尝试号的结果落状态；旧尝试迟到时不覆盖新结果。
    fn export_mark_attempt(&self, id: u64, photo_id: &str, attempt: u64, state: BatchItemState) {
        if let Ok(mut slot) = lock(&self.batch)
            && let Some(active) = slot.as_mut().filter(|a| a.id == id)
            && active.attempts.get(photo_id).copied() == Some(attempt)
            && let Some(item) = active
                .batch
                .items
                .iter_mut()
                .find(|i| i.photo_id == photo_id)
        {
            item.state = state;
        }
    }

    /// 单项用完即归还独占的外部输入对象，不等整批终态。
    fn release_ticket_inputs(&self, id: u64, photo_id: &str) {
        if let Ok(mut slot) = lock(&self.batch)
            && let Some(active) = slot.as_mut().filter(|a| a.id == id)
            && let Some(ticket) = active.tickets.iter_mut().find(|t| t.photo_id == photo_id)
        {
            ticket.inputs.clear();
        }
    }

    fn export_finish(&self, id: u64) -> Result<ExportBatch, ServiceError> {
        let mut slot = lock(&self.batch)?;
        if slot.as_ref().is_none_or(|a| a.id != id) {
            return Err(ServiceError::Stale("batch"));
        }
        let mut active = slot.take().ok_or(ServiceError::Stale("batch"))?;
        active.batch.done = true;
        let mut tickets: Vec<RetiredTicket> = active
            .tickets
            .iter()
            .filter(|ticket| ticket.prepare_failure.is_none())
            .map(|ticket| RetiredTicket {
                photo_id: ticket.photo_id.clone(),
                path: ticket.path.clone(),
                source: ticket.source.clone(),
                binding: ticket.binding.clone(),
                variant_id: ticket.variant_id.clone(),
                revision_token: ticket.revision_token.clone(),
                snapshot: ticket.snapshot.clone(),
                skin: ticket.skin.clone(),
                skin_slot: None,
                warp_slot: ticket.warp_slot.clone(),
                makeup_slot: ticket.makeup_slot.clone(),
                format: ticket.format,
                size: ticket.size,
                plan_id: ticket.plan_id.clone(),
                file_name: ticket.file_name.clone(),
                target: ticket.target.clone(),
                attempt: active.attempts.get(&ticket.photo_id).copied().unwrap_or(0),
            })
            .collect();
        // UI03 R07：退役重试只重派所点项；同批其他项的有效原票一并带回终态，
        // 其结果与重试资格都不被这次单点重试抹掉。
        for retained in active.retained_tickets.drain(..) {
            if !tickets.iter().any(|t| t.photo_id == retained.photo_id) {
                tickets.push(retained);
            }
        }
        // 票内资源随 ActiveBatch 一起释放；终态只留轻量原票约束。
        active.tickets.clear();
        if let Ok(mut retired) = lock(&self.retired_batch) {
            *retired = Some(RetiredBatch {
                batch: active.batch.clone(),
                tickets,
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
                inputs: ticket.inputs.clone(),
                local_lut: ticket.local_lut.clone(),
                person: ticket.person.clone(),
                skin: ticket.skin.clone(),
                warp: ticket.warp.clone(),
                makeup: ticket.makeup.clone(),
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

#[allow(clippy::needless_pass_by_value)]
fn failed_ticket(
    entry: &WorkspaceEntry,
    req: &BatchExportRequest,
    file_name: String,
    reason: String,
) -> ExportTicket {
    let _ = req;
    ExportTicket {
        photo_id: entry.photo_id.clone(),
        path: entry.path.clone(),
        source: crate::placeholder_export_source(),
        binding: SourceBinding::new(entry.path.clone(), "0".repeat(64)),
        variant_id: None,
        revision_token: None,
        snapshot: crate::placeholder_export_snapshot(),
        inputs: Vec::new(),
        local_lut: None,
        person: None,
        skin: None,
        warp: None,
        makeup: None,
        warp_slot: None,
        makeup_slot: None,
        format: req.format,
        size: req.size,
        plan_id: String::new(),
        file_name,
        target: PathBuf::new(),
        prepare_failure: Some(reason),
    }
}

/// 原槽以及在办绑定各有一份笔迹。按有界规范记录计入票元数据。
fn warp_metadata_len(slot: Option<&lumicraft_core::WarpSlot>) -> usize {
    slot.map_or(0, |slot| {
        2048 + slot.object_id.len()
            + slot.person_object_id.len()
            + slot
                .strokes
                .iter()
                .map(|stroke| 128 + stroke.points.len() * 64)
                .sum::<usize>()
    })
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

impl EditorService {
    /// 仅测试取证：读回在办批次的冻结票 LUT 引用与计划身份。
    #[doc(hidden)]
    pub fn export_ticket_frozen_for_test(
        &self,
        photo_id: &str,
    ) -> Option<(Option<lumicraft_core::LocalLutRef>, String)> {
        lock(&self.batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .map(|ticket| (ticket.snapshot.local_lut.clone(), ticket.plan_id.clone()))
    }

    /// 仅测试取证：读回终态票的冻结 LUT 引用与计划身份。
    #[doc(hidden)]
    pub fn retired_ticket_frozen_for_test(
        &self,
        photo_id: &str,
    ) -> Option<(Option<lumicraft_core::LocalLutRef>, String)> {
        lock(&self.retired_batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .map(|ticket| (ticket.snapshot.local_lut.clone(), ticket.plan_id.clone()))
    }

    /// C15 仅测试取证：在办票冻结的皮肤绑定身份；含保护、参数、笔迹与点。
    #[doc(hidden)]
    pub fn export_ticket_skin_identity_for_test(&self, photo_id: &str) -> Option<String> {
        lock(&self.batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .and_then(|ticket| ticket.skin.as_ref())
            .map(|skin| skin.binding.identity())
    }

    /// C15 仅测试取证：终态票冻结的皮肤绑定身份。
    #[doc(hidden)]
    pub fn retired_ticket_skin_identity_for_test(&self, photo_id: &str) -> Option<String> {
        lock(&self.retired_batch)
            .ok()?
            .as_ref()?
            .tickets
            .iter()
            .find(|ticket| ticket.photo_id == photo_id)
            .and_then(|ticket| ticket.skin.as_ref())
            .map(|skin| skin.binding.identity())
    }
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
