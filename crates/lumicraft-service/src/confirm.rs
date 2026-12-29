//! FIX10 · 服务确认点：固定工作区、照片、版本、激活、基线与对象，原子确认并签发回执和保存票。
//!
//! 结构动作优先以完整意图（含基线修订）提交；确认失败不改确认头，重复确认按原意图回放，
//! 切图、换版或基线变化一律拒绝。保存票与提交回执从本次提交生成，供回执丢失后的核对。

use lumicraft_core::{LayerComposition, LayerNode};
use serde::{Deserialize, Serialize};

use crate::archive::SourceBinding;
use crate::error::ServiceError;
use crate::gesture::EditPatch;
use crate::{EditLedger, EditorService, ServiceState};

const CONFIRM_LOG_LIMIT: usize = 64;

/// 确认请求固定的身份与基线。所有字段由前端在发令前捕获；服务在实际写入锁内复查。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmContext {
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub photo_id: Option<String>,
    #[serde(default)]
    pub source_id: Option<String>,
    #[serde(default)]
    pub source_sha256: Option<String>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default, alias = "expectedRevision")]
    pub revision: Option<u64>,
    #[serde(default)]
    pub revision_token: Option<String>,
    #[serde(default)]
    pub intent: Option<u64>,
}

impl ConfirmContext {
    #[must_use]
    pub fn at(activation: u64, revision: u64) -> Self {
        Self {
            activation: Some(activation),
            revision: Some(revision),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_workspace(mut self, workspace_id: &str, photo_id: &str) -> Self {
        self.workspace_id = Some(workspace_id.to_string());
        self.photo_id = Some(photo_id.to_string());
        self
    }

    #[must_use]
    pub fn with_source(mut self, source_id: &str, source_sha256: &str) -> Self {
        self.source_id = Some(source_id.to_string());
        self.source_sha256 = Some(source_sha256.to_string());
        self
    }

    #[must_use]
    pub fn with_variant(mut self, variant_id: &str, revision_token: &str) -> Self {
        self.variant_id = Some(variant_id.to_string());
        self.revision_token = Some(revision_token.to_string());
        self
    }

    #[must_use]
    pub fn with_intent(mut self, intent: u64) -> Self {
        self.intent = Some(intent);
        self
    }

    /// 激活是硬性前置；缺失按过期激活拒绝。
    ///
    /// # Errors
    ///
    /// 未携带激活代次。
    pub fn require_activation(&self) -> Result<u64, ServiceError> {
        self.activation.ok_or(ServiceError::Stale("activation"))
    }

    /// 结构确认必须携带基线修订；缺失按基线过期拒绝。
    ///
    /// # Errors
    ///
    /// 未携带基线修订。
    pub fn require_revision(&self) -> Result<u64, ServiceError> {
        self.revision.ok_or(ServiceError::Stale("revision"))
    }
}

/// 一次确认签发的保存票。`id` 为本次入队编号；入队合并后旧票不再代表待写项。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTicket {
    pub id: u64,
    pub activation: u64,
    pub workspace_id: String,
    pub photo_id: String,
    pub source_id: String,
    pub source_sha256: String,
    pub variant_id: String,
    pub revision: u64,
    pub intent: Option<u64>,
    pub queued: bool,
}

/// 确认点捕获并核对通过的身份与基线。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfirmBaseline {
    pub activation: u64,
    pub workspace_id: String,
    pub photo_id: String,
    pub source_id: String,
    pub source_sha256: String,
    pub variant_id: String,
    pub revision: u64,
    pub revision_token: String,
    pub render_generation: u64,
}

/// 一次结构确认的完整回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfirmReceipt {
    /// `confirmed` | `unchanged`
    pub status: String,
    pub activation: u64,
    pub workspace_id: String,
    pub photo_id: String,
    pub source_id: String,
    pub source_sha256: String,
    pub variant_id: String,
    pub revision: u64,
    pub revision_token: String,
    pub render_generation: u64,
    pub intent: Option<u64>,
    pub save_ticket: Option<SaveTicket>,
    /// 同一意图重复抵达时回放原回执，不再次写入历史。
    pub replayed: bool,
    /// 操作特定的回执附加信息（如新增节点 ID）；不参与确认身份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<serde_json::Value>,
}

#[derive(Debug, Clone)]
pub(crate) struct ConfirmSettlement {
    pub activation: u64,
    pub intent: u64,
    pub request_key: String,
    pub receipt: ConfirmReceipt,
}

impl EditorService {
    /// 当前会话在给定基线修订上可核对的权威修订令牌（优先已落盘回执）。
    pub(crate) fn confirm_token_for(
        &self,
        state: &ServiceState,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
    ) -> String {
        let effective_variant = if variant_id.is_empty() {
            self.queue.current_variant_for(binding).unwrap_or_default()
        } else {
            variant_id.to_string()
        };
        if let Some(token) = self
            .queue
            .saved_token_for(binding, &effective_variant, revision)
        {
            return token;
        }
        state
            .variant
            .as_ref()
            .map_or_else(String::new, |truth| truth.revision_token.clone())
    }

    /// 在调用方持有会话锁时原子核对档库、照片、版本、激活、基线与令牌。
    ///
    /// # Errors
    ///
    /// 任一身份、基线、档库状态或令牌不符返回 `service.stale.*`。
    #[allow(
        clippy::too_many_lines,
        reason = "确认身份逐项复核集中在同一临界区，拆分反而增加锁边界遗漏风险"
    )]
    pub(crate) fn validate_confirm_locked(
        &self,
        state: &ServiceState,
        ctx: &ConfirmContext,
    ) -> Result<ConfirmBaseline, ServiceError> {
        let activation = ctx.require_activation()?;
        if state.activation_id != activation {
            return Err(ServiceError::Stale("activation"));
        }
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if ledger.is_frozen() {
            return Err(ServiceError::Stale("frozen"));
        }
        if matches!(
            state.archive_note,
            Some(crate::ArchiveNote::Incompatible(_))
        ) {
            return Err(ServiceError::Stale("archive_sealed"));
        }
        let binding = state
            .binding
            .as_ref()
            .ok_or(ServiceError::Stale("archive_detached"))?;
        let variant_id = state
            .variant
            .as_ref()
            .map_or("", |identity| identity.variant_id.as_str());
        let archive = self.archive_handle();
        if !variant_id.is_empty() && archive.is_none() {
            return Err(ServiceError::Stale("archive"));
        }
        if archive.as_ref().is_some_and(|handle| handle.is_sealed()) {
            return Err(ServiceError::Stale("archive_sealed"));
        }
        if let Some(expected) = ctx.workspace_id.as_deref() {
            let actual = state.workspace.as_ref().map_or("", |ws| ws.id.as_str());
            if expected != actual {
                return Err(ServiceError::Stale("workspace"));
            }
        }
        if let Some(expected) = ctx.photo_id.as_deref() {
            let actual = state
                .workspace
                .as_ref()
                .and_then(|ws| ws.current.as_deref())
                .unwrap_or("");
            if expected != actual {
                return Err(ServiceError::Stale("photo"));
            }
        }
        let source_id = session.source.log_label();
        if let Some(expected) = ctx.source_id.as_deref()
            && expected != source_id
        {
            return Err(ServiceError::Stale("source"));
        }
        if let Some(expected) = ctx.source_sha256.as_deref().filter(|s| !s.is_empty())
            && !expected.eq_ignore_ascii_case(&binding.sha256)
        {
            return Err(ServiceError::Stale("source"));
        }
        if let Some(expected) = ctx.variant_id.as_deref()
            && expected != variant_id
        {
            return Err(ServiceError::Stale("variant"));
        }
        let revision = ledger.revision();
        if ctx.require_revision()? != revision {
            return Err(ServiceError::Stale("revision"));
        }
        let revision_token = self.confirm_token_for(state, binding, variant_id, revision);
        if let Some(expected) = ctx.revision_token.as_deref().filter(|t| !t.is_empty())
            && expected != revision_token
            && !state
                .variant_token_aliases
                .iter()
                .any(|(alias_revision, alias_token)| {
                    *alias_revision == revision && alias_token == expected
                })
        {
            return Err(ServiceError::Stale("revision_token"));
        }
        // 基线已落盘时核对档库头与权威令牌一致；在途/未写修订按会话令牌继续。
        if let Some(handle) = archive.as_ref()
            && !variant_id.is_empty()
            && (revision == 0
                || self
                    .queue
                    .saved_revision()
                    .is_some_and(|saved| saved >= revision))
        {
            let header = handle
                .variant_revision_token(binding, Some(variant_id))
                .map_err(|_| ServiceError::Stale("archive"))?;
            match header {
                Some(head) if head == revision_token => {}
                Some(_) | None => return Err(ServiceError::Stale("archive_revision")),
            }
        }
        Ok(ConfirmBaseline {
            activation,
            workspace_id: state
                .workspace
                .as_ref()
                .map_or_else(String::new, |ws| ws.id.clone()),
            photo_id: state
                .workspace
                .as_ref()
                .and_then(|ws| ws.current.clone())
                .unwrap_or_default(),
            source_id,
            source_sha256: binding.sha256.clone(),
            variant_id: variant_id.to_string(),
            revision,
            revision_token,
            render_generation: ledger.render_generation(),
        })
    }

    fn find_confirm_settlement(&self, activation: u64, intent: u64) -> Option<ConfirmSettlement> {
        let log = self.confirm_log.lock().ok()?;
        log.iter()
            .rev()
            .find(|entry| entry.activation == activation && entry.intent == intent)
            .cloned()
    }

    fn record_confirm_settlement(&self, settlement: ConfirmSettlement) {
        if let Ok(mut log) = self.confirm_log.lock() {
            if log.len() >= CONFIRM_LOG_LIMIT {
                log.pop_front();
            }
            log.push_back(settlement);
        }
    }

    fn replay_confirm(
        &self,
        activation: u64,
        ctx: &ConfirmContext,
        request_key: &str,
    ) -> Result<Option<ConfirmReceipt>, ServiceError> {
        let Some(intent) = ctx.intent else {
            return Ok(None);
        };
        let Some(previous) = self.find_confirm_settlement(activation, intent) else {
            return Ok(None);
        };
        if previous.request_key != request_key {
            return Err(ServiceError::Stale("confirm_intent"));
        }
        let mut receipt = previous.receipt;
        receipt.replayed = true;
        Ok(Some(receipt))
    }

    /// 供需要先做慢准备（导入、候选、树计算）的结构入口在原意图抵达时直接回放。
    pub(crate) fn find_confirm_replay(
        &self,
        ctx: &ConfirmContext,
        op: &str,
        payload: &str,
    ) -> Result<Option<ConfirmReceipt>, ServiceError> {
        let request_key = format!("{op}:{}", lumicraft_core::digest_bytes(payload.as_bytes()));
        let activation = ctx.require_activation()?;
        if self.activation_id() != activation {
            return Err(ServiceError::Stale("activation"));
        }
        self.replay_confirm(activation, ctx, &request_key)
    }

    /// 把当前确认文档包成快照并排队保存，同时签发保存票。
    pub(crate) fn publish_candidate_ticket(
        &self,
        state: &mut ServiceState,
        intent: Option<u64>,
    ) -> Result<(crate::ImagingSnapshot, Option<SaveTicket>), ServiceError> {
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let snapshot = lumicraft_io::snapshot_with_document(
            &session.source,
            ledger.confirmed(),
            ledger.revision(),
        );
        snapshot.validate_params()?;
        let Some(binding) = state.binding.as_ref() else {
            return Ok((snapshot, None));
        };
        let variant_id = state
            .variant
            .as_ref()
            .map_or_else(String::new, |v| v.variant_id.clone());
        let variant_id = if variant_id.is_empty() {
            self.queue.current_variant_for(binding).unwrap_or_default()
        } else {
            variant_id
        };
        let ticket = SaveTicket {
            id: 0,
            activation: state.activation_id,
            workspace_id: state
                .workspace
                .as_ref()
                .map_or_else(String::new, |ws| ws.id.clone()),
            photo_id: state
                .workspace
                .as_ref()
                .and_then(|ws| ws.current.clone())
                .unwrap_or_default(),
            source_id: session.source.log_label(),
            source_sha256: binding.sha256.clone(),
            variant_id: variant_id.clone(),
            revision: ledger.revision(),
            intent,
            queued: false,
        };
        let exported = ledger.history_export();
        let history = crate::save::TaskHistory {
            steps: ledger.history_all_steps(),
            position: crate::archive::HistoryPosition {
                current_step_id: exported.current_step_id,
                undo: exported
                    .undo
                    .iter()
                    .map(|record| record.step_id.clone())
                    .collect(),
                redo: exported
                    .redo
                    .iter()
                    .map(|record| record.step_id.clone())
                    .collect(),
                next_step: exported.next_step,
            },
        };
        let ticket = self.queue.enqueue_with_history_ticket(
            binding,
            &variant_id,
            ledger.revision(),
            ledger.confirmed(),
            &snapshot.versions,
            Some(history),
            Some(ticket),
        );
        // 新修订在保存落盘前对前端仍是当前会话令牌；落盘后档库另签令牌，
        // 同一修订应同时接受两者的切换，避免刚确认完就刷新到的旧令牌被判过期。
        let revision = ledger.revision();
        let alias_token = state
            .variant
            .as_ref()
            .map(|identity| identity.revision_token.clone())
            .unwrap_or_default();
        state.remember_variant_token_alias(revision, &alias_token);
        Ok((snapshot, ticket))
    }

    /// 对一个结构补丁做确认点原子校验、提交、发布与保存票签发。
    ///
    /// # Errors
    ///
    /// 身份/基线过期、存在未结算草稿或手势、文档非法或存档封档时拒绝且不改确认头。
    pub(crate) fn confirm_patches(
        &self,
        ctx: &ConfirmContext,
        op: &str,
        payload: &str,
        patches: &[EditPatch],
        result: Option<serde_json::Value>,
    ) -> Result<ConfirmReceipt, ServiceError> {
        self.confirm_patches_checked(ctx, op, payload, patches, result, |_, _, _| Ok(()))
    }

    /// 同 [`Self::confirm_patches`]，但在状态锁内、实际应用补丁前执行候选核验。
    ///
    /// # Errors
    ///
    /// 同 [`Self::confirm_patches`]；核验回调拒绝时保留原确认文档与候选。
    #[allow(
        clippy::too_many_lines,
        reason = "确认在同一锁内完成身份核对、候选核验、提交、发布与保存票签发，集中便于审计"
    )]
    pub(crate) fn confirm_patches_checked<F>(
        &self,
        ctx: &ConfirmContext,
        op: &str,
        payload: &str,
        patches: &[EditPatch],
        result: Option<serde_json::Value>,
        verify: F,
    ) -> Result<ConfirmReceipt, ServiceError>
    where
        F: FnOnce(&EditorService, &ServiceState, &ConfirmBaseline) -> Result<(), ServiceError>,
    {
        let request_key = format!("{op}:{}", lumicraft_core::digest_bytes(payload.as_bytes()));
        let activation = ctx.require_activation()?;
        if self.activation_id() != activation {
            return Err(ServiceError::Stale("activation"));
        }
        if let Some(replayed) = self.replay_confirm(activation, ctx, &request_key)? {
            return Ok(replayed);
        }
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            crate::backup::BackupError::Unsettled("maintenance"),
        ))?;
        let mut advanced = false;
        let outcome = (|| -> Result<ConfirmReceipt, ServiceError> {
            let (receipt, baseline, changed) = {
                let mut state = crate::lock(&self.state)?;
                let baseline = self.validate_confirm_locked(&state, ctx)?;
                // 同意图的并发请求在状态锁内再查一次，先到者已提交时直接回放。
                if let Some(replayed) = self.replay_confirm(activation, ctx, &request_key)? {
                    return Ok(replayed);
                }
                verify(self, &state, &baseline)?;
                let outcome = {
                    let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
                    if ledger.gesture_owned() || ledger.has_draft() {
                        return Err(ServiceError::Busy("confirm.draft"));
                    }
                    let draft = ledger.apply_implicit(patches)?;
                    let _ = draft;
                    ledger.commit_current()?
                };
                let changed = matches!(outcome, crate::CommitOutcome::Committed { .. });
                let revision = state
                    .ledger
                    .as_ref()
                    .map_or(baseline.revision, EditLedger::revision);
                state.revision = revision;
                state.draft = state
                    .ledger
                    .as_ref()
                    .map_or_else(Default::default, |ledger| ledger.confirmed().global.clone());
                self.analysis_invalidate_locked(&mut state);
                let (save_ticket, render_generation, revision_token) = if changed {
                    advanced = true;
                    let (snapshot, ticket) =
                        self.publish_candidate_ticket(&mut state, ctx.intent)?;
                    state.committed = Some(snapshot);
                    let generation = state
                        .ledger
                        .as_ref()
                        .map_or(baseline.render_generation, EditLedger::render_generation);
                    (ticket, generation, baseline.revision_token.clone())
                } else {
                    (
                        None,
                        baseline.render_generation,
                        baseline.revision_token.clone(),
                    )
                };
                let receipt = ConfirmReceipt {
                    status: if changed { "confirmed" } else { "unchanged" }.to_string(),
                    activation: baseline.activation,
                    workspace_id: baseline.workspace_id.clone(),
                    photo_id: baseline.photo_id.clone(),
                    source_id: baseline.source_id.clone(),
                    source_sha256: baseline.source_sha256.clone(),
                    variant_id: baseline.variant_id.clone(),
                    revision,
                    revision_token,
                    render_generation,
                    intent: ctx.intent,
                    save_ticket,
                    replayed: false,
                    result,
                };
                (receipt, baseline, changed)
            };
            let _ = baseline;
            let _ = changed;
            Ok(receipt)
        })();
        match outcome {
            Ok(receipt) => {
                if !receipt.replayed && receipt.status == "confirmed" {
                    permit.settle(true);
                } else {
                    drop(permit);
                }
                self.sync_preview_generations();
                if receipt.status == "confirmed" {
                    let _ = self.cancel_background_candidate();
                }
                if !receipt.replayed
                    && let Some(intent) = ctx.intent
                {
                    self.record_confirm_settlement(ConfirmSettlement {
                        activation,
                        intent,
                        request_key,
                        receipt: receipt.clone(),
                    });
                }
                Ok(receipt)
            }
            Err(error) => {
                if advanced {
                    permit.settle(false);
                } else {
                    drop(permit);
                }
                Err(error)
            }
        }
    }

    /// 校验树里引用的外部范围对象在档库内存在且内容身份匹配（无档诊断路径跳过）。
    ///
    /// # Errors
    ///
    /// 已接档但对象缺失或内容身份不符时返回 `service.stale.layer_object`。
    pub(crate) fn validate_tree_objects(
        &self,
        tree: &LayerComposition,
    ) -> Result<(), ServiceError> {
        let Some(archive) = self.archive_handle() else {
            return Ok(());
        };
        walk_mask_objects(&tree.root, true, &archive)
    }

    /// 普通图层树写入的确认入口：校验树与其对象引用后，在同一锁内提交并签发回执。
    ///
    /// # Errors
    ///
    /// 树非法、对象引用失配或确认身份/基线过期时拒绝且不改确认文档。
    pub fn confirm_layer_tree(
        &self,
        tree: Option<LayerComposition>,
        ctx: &ConfirmContext,
    ) -> Result<ConfirmReceipt, ServiceError> {
        if let Some(tree) = tree.as_ref() {
            tree.validate()
                .map_err(|_| ServiceError::Document(lumicraft_core::DocumentError::Malformed))?;
            self.validate_tree_objects(tree)?;
        }
        let payload = serde_json::to_string(&tree).unwrap_or_default();
        self.confirm_patches(
            ctx,
            "layer_tree_set",
            &payload,
            &[EditPatch::LayerComposition(tree)],
            None,
        )
    }
}

fn walk_mask_objects(
    node: &LayerNode,
    active: bool,
    archive: &crate::archive::Archive,
) -> Result<(), ServiceError> {
    let node_active = active && node.visible && node.opacity > 0;
    let mask_active = if node.kind == lumicraft_core::LayerKind::Root {
        true
    } else {
        node_active
    };
    if node.id != lumicraft_core::ROOT_NODE_ID
        && mask_active
        && let Some(mask) = node.mask.as_ref()
        && mask.enabled
        && !mask.object_id.is_empty()
        && !mask.object_id.starts_with("builtin:")
    {
        let stored = archive
            .load_range_object(&mask.object_id)
            .map_err(|_| ServiceError::Stale("layer_object"))?
            .ok_or(ServiceError::Stale("layer_object"))?;
        if stored.reference.content_id != mask.content_id {
            return Err(ServiceError::Stale("layer_object"));
        }
    }
    for child in &node.children {
        walk_mask_objects(child, node_active, archive)?;
    }
    Ok(())
}
