//! V4-13 · 有序 LUT 栈的服务层编辑、手势与候选。
//!
//! 新应用一律写有序栈段（schema 29 / engine 0.33.0）；旧单槽文档只读投影为一条，
//! 首次写栈时把创意序列里的 LUT 键恢复到旧执行实际位置（创意调色之前）以保留旧观感。

use serde::Serialize;

use lumicraft_core::document::DocumentError;
use lumicraft_core::manual_mask::ManualMaskSegment;
use lumicraft_core::{
    EditDocument, LUT_STACK_SEGMENT_VERSION, LocalLutRef, LutStackEntry, LutStackSegment,
};

use crate::error::ServiceError;
use crate::gesture::EditPatch;
use crate::lut_trial::LutTrialAck;
use crate::trial::TrialState;
use crate::{CommitOutcome, EditorService, GestureToken, lock};
use lumicraft_core::creative_style::COLOR_LUT_KEY;

/// 候选动作：加入末尾 / 换表（替换指定条目）。
pub const ACTION_APPEND: &str = "append";
pub const ACTION_REPLACE: &str = "replace";

/// 一条当前 LUT 栈的界面视图。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LutStackEntryView {
    pub id: u32,
    pub content_sha256: String,
    pub short_digest: String,
    pub display_name: String,
    pub interpretation: String,
    pub strength_percent: u8,
    pub enabled: bool,
    pub mask_id: Option<u32>,
    /// 启用且非零强度且范围有效；只有生效条目会要求资源可用。
    pub effective: bool,
    /// 生效条目的资源现状；`None` 表示该条不参与成像（无需核验）。
    pub available: Option<bool>,
}

/// 当前版本的 LUT 栈视图。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LutStackView {
    pub entries: Vec<LutStackEntryView>,
    /// 是否来自旧单槽投影（尚未写成新段）。
    pub legacy: bool,
    /// 预览是否处于缺件旁路恢复态。
    pub recovery: bool,
    /// 整组在当前创意调色 `color_order` 里的锚点（LUT 键索引；无创意段为 0）。
    pub color_anchor: usize,
    /// 创意调色中的可换序键（供整组移动选择）。
    pub color_order: Vec<String>,
}

/// 候选记录：标记这次试用走的是有序栈追加/换表。
#[derive(Debug, Clone, PartialEq)]
pub struct LutStackCandidate {
    pub candidate: u64,
    pub action: String,
    pub entry_id: Option<u32>,
}

/// 旧单槽只读投影为一条；返回 `(段, 是否来自旧单槽)`。
#[must_use]
pub fn working_stack(document: &EditDocument) -> (LutStackSegment, bool) {
    if let Some(stack) = document.lut_stack.as_ref() {
        return (stack.clone(), false);
    }
    if let Some(legacy) = document.local_lut.as_ref()
        && let Ok(stack) = LutStackSegment::from_legacy(legacy)
    {
        return (stack, true);
    }
    (
        LutStackSegment {
            version: LUT_STACK_SEGMENT_VERSION,
            entries: Vec::new(),
        },
        false,
    )
}

/// 首次写栈时把创意序列里的 LUT 键恢复到旧执行实际位置（创意调色之前）。
fn reset_lut_anchor_first(style: &mut lumicraft_core::CreativeStyleSegment) {
    if style.color_order.first().map(String::as_str) == Some(COLOR_LUT_KEY) {
        return;
    }
    let mut order = Vec::with_capacity(style.color_order.len());
    order.push(COLOR_LUT_KEY.to_string());
    order.extend(
        style
            .color_order
            .iter()
            .filter(|key| key.as_str() != COLOR_LUT_KEY)
            .cloned(),
    );
    style.color_order = order;
}

/// 迁移补丁：旧单槽首次写栈且创意键不在首位时，同时把 LUT 键移到旧执行锚点。
fn migration_patches(base: &EditDocument) -> Vec<EditPatch> {
    if base.lut_stack.is_some() || base.local_lut.is_none() {
        return Vec::new();
    }
    let Some(style) = base.creative_style.as_ref() else {
        return Vec::new();
    };
    if style.color_order.first().map(String::as_str) == Some(COLOR_LUT_KEY) {
        return Vec::new();
    }
    let mut fixed = style.clone();
    reset_lut_anchor_first(&mut fixed);
    vec![EditPatch::CreativeStyle(Some(Box::new(fixed)))]
}

/// 把栈编辑转换为账本补丁（含迁移锚点）；不合法段直接拒绝。
fn stack_patches(
    base: &EditDocument,
    segment: Option<LutStackSegment>,
) -> Result<Vec<EditPatch>, ServiceError> {
    match segment {
        None => {
            if base.lut_stack.is_some() {
                Ok(vec![EditPatch::LutStack(None)])
            } else if base.local_lut.is_some() {
                Ok(vec![EditPatch::LocalLut(None)])
            } else {
                Ok(vec![EditPatch::LutStack(None)])
            }
        }
        Some(segment) if segment.entries.is_empty() => stack_patches(base, None),
        Some(segment) => {
            segment
                .validate()
                .map_err(|error| ServiceError::Document(DocumentError::LocalLut(error)))?;
            let mut patches = migration_patches(base);
            patches.push(EditPatch::LutStack(Some(segment)));
            Ok(patches)
        }
    }
}

/// 把一张表按动作写入文档的工作栈（候选与小图共用）：
/// `append` 加入末尾，`replace` 替换指定条目并保留位置与范围；旧单槽先迁移锚点。
pub(crate) fn apply_lut_edit(
    base: &EditDocument,
    digest: &str,
    interpretation: &str,
    strength_percent: u8,
    action: &str,
    entry_id: Option<u32>,
) -> Result<EditDocument, ServiceError> {
    let (mut stack, migrated) = working_stack(base);
    match action {
        ACTION_APPEND => {
            let id = stack.next_entry_id().max(1);
            let mut entry = LutStackEntry::new(id, digest, interpretation, strength_percent)
                .map_err(|_| ServiceError::Fault("lut.trial.reference"))?;
            entry.enabled = true;
            stack.entries.push(entry);
        }
        ACTION_REPLACE => {
            let target = entry_id.ok_or(ServiceError::Fault("lut.trial.entry"))?;
            let Some(entry) = stack.entries.iter_mut().find(|entry| entry.id == target) else {
                return Err(ServiceError::Fault("lut.trial.entry"));
            };
            entry.content_sha256 = digest.to_string();
            entry.interpretation = interpretation.to_string();
            entry.strength_percent = strength_percent;
        }
        _ => return Err(ServiceError::Fault("lut.trial.action")),
    }
    let mut document = base.clone();
    if migrated && let Some(style) = document.creative_style.as_mut() {
        reset_lut_anchor_first(style);
    }
    Ok(document.with_lut_stack(Some(stack)))
}

/// 条目当前是否生效：启用、非零强度且范围蒙版有效（无蒙版或蒙版启用且有来源）。
fn entry_effective(entry: &LutStackEntry, masks: Option<&ManualMaskSegment>) -> bool {
    if !entry.is_effective() {
        return false;
    }
    match entry.mask_id {
        None => true,
        Some(id) => masks.is_some_and(|segment| {
            segment
                .masks
                .iter()
                .any(|mask| mask.id == id && mask.enabled && mask.has_source())
        }),
    }
}

impl EditorService {
    /// 当前确认版本的 LUT 栈视图；旧单槽按一条投影。
    ///
    /// # Errors
    ///
    /// 没有会话。
    pub fn lut_stack_view(&self) -> Result<LutStackView, ServiceError> {
        let (document, recovery) = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (ledger.confirmed().clone(), state.lut_recovery)
        };
        let (stack, legacy) = working_stack(&document);
        let masks = document.manual_masks.as_ref();
        let library = self.lut_library();
        let archive = self.archive_handle();
        let entries = stack
            .entries
            .iter()
            .map(|entry| {
                let effective = entry_effective(entry, masks);
                let available = if effective {
                    Some(
                        library
                            .as_ref()
                            .is_some_and(|library| library.verify(&entry.reference()).is_ok()),
                    )
                } else {
                    None
                };
                let (display_name, short_digest) = archive
                    .as_ref()
                    .and_then(|archive| {
                        archive
                            .lut_asset_by_content(
                                &entry.content_sha256,
                                lumicraft_core::LOCAL_LUT_INTERPRETATION,
                            )
                            .ok()
                            .flatten()
                    })
                    .map_or_else(
                        || {
                            (
                                format!("LUT {}", crate::lut::short_digest(&entry.content_sha256)),
                                crate::lut::short_digest(&entry.content_sha256),
                            )
                        },
                        |asset| (asset.name, crate::lut::short_digest(&asset.content_sha256)),
                    );
                LutStackEntryView {
                    id: entry.id,
                    content_sha256: entry.content_sha256.clone(),
                    short_digest,
                    display_name,
                    interpretation: entry.interpretation.clone(),
                    strength_percent: entry.strength_percent,
                    enabled: entry.enabled,
                    mask_id: entry.mask_id,
                    effective,
                    available,
                }
            })
            .collect();
        let (color_anchor, color_order) =
            document
                .creative_style
                .as_ref()
                .map_or((0, Vec::new()), |style| {
                    let anchor = style
                        .color_order
                        .iter()
                        .position(|key| key == COLOR_LUT_KEY)
                        .unwrap_or(0);
                    (anchor, style.color_order.clone())
                });
        Ok(LutStackView {
            entries,
            legacy,
            recovery,
            color_anchor,
            color_order,
        })
    }

    /// 核验生效条目依赖（停用、零强度与失效范围不要求资源）。
    fn verify_stack_dependencies(
        &self,
        segment: &LutStackSegment,
        masks: Option<&ManualMaskSegment>,
    ) -> Result<(), ServiceError> {
        let references: Vec<LocalLutRef> = segment
            .entries
            .iter()
            .filter(|entry| entry_effective(entry, masks))
            .map(LutStackEntry::reference)
            .collect();
        if references.is_empty() {
            return Ok(());
        }
        let Some(library) = self.lut_library() else {
            return Err(ServiceError::External("lut_library_unavailable".into()));
        };
        for reference in references {
            library
                .verify(&reference)
                .map_err(crate::archive::ArchiveError::Lut)?;
        }
        Ok(())
    }

    /// 一次性确认整段有序 LUT 栈（启用、强度、解释、换序、范围、移除与换表）。
    /// 生效条目先核验资源；空段等于移除全部，走同一确认与撤销链。
    ///
    /// # Errors
    ///
    /// 没有会话、段不合法、生效资源失联或确认失败。
    pub fn set_lut_stack(
        &self,
        segment: Option<LutStackSegment>,
    ) -> Result<CommitOutcome, ServiceError> {
        let base = self.document().ok_or(ServiceError::NoSession)?;
        if let Some(segment) = segment.as_ref() {
            segment
                .validate()
                .map_err(|error| ServiceError::Document(DocumentError::LocalLut(error)))?;
            self.verify_stack_dependencies(segment, base.manual_masks.as_ref())?;
        }
        let patches = stack_patches(&base, segment)?;
        let token = self.begin_gesture()?;
        self.draft_apply(token, &patches)?;
        self.draft_commit(token)
    }

    /// V4-13：删除蒙版时一次性把受影响的 LUT 条目移除并更新蒙版段（同一草稿批，
    /// 提交后一步撤销可同时恢复蒙版与 LUT 引用）。
    ///
    /// # Errors
    ///
    /// 无会话、段或栈非法或账本拒绝。
    pub fn set_manual_masks_and_unbind_luts(
        &self,
        segment: Option<ManualMaskSegment>,
        mask_id: u32,
    ) -> Result<(), ServiceError> {
        self.invalidate_trial();
        let mut state = lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let base = ledger.confirmed().clone();
        let mut patches = vec![EditPatch::ManualMasks(segment)];
        if let Some(stack) = base.lut_stack.clone() {
            let mut next = stack;
            next.entries.retain(|entry| entry.mask_id != Some(mask_id));
            let segment = if next.entries.is_empty() {
                None
            } else {
                Some(next)
            };
            patches.push(EditPatch::LutStack(segment));
        } else if base
            .local_lut
            .as_ref()
            .is_some_and(|reference| reference.mask_id == Some(mask_id))
        {
            patches.push(EditPatch::LocalLut(None));
        }
        let draft = ledger.apply_implicit(&patches)?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// 开始一次 LUT 栈滑杆手势：拖动中只写草稿，松手确认末值一次。
    ///
    /// # Errors
    ///
    /// 无会话或冻结。
    pub fn begin_lut_stack_gesture(&self) -> Result<GestureToken, ServiceError> {
        self.begin_gesture()
    }

    /// 把整段有序栈写进当前手势草稿（不推进确认修订）。
    ///
    /// # Errors
    ///
    /// 令牌失效、段不合法或冻结。
    pub fn draft_lut_stack(
        &self,
        token: GestureToken,
        segment: Option<LutStackSegment>,
    ) -> Result<(), ServiceError> {
        let base = self.document().ok_or(ServiceError::NoSession)?;
        if let Some(segment) = segment.as_ref() {
            segment
                .validate()
                .map_err(|error| ServiceError::Document(DocumentError::LocalLut(error)))?;
        }
        let patches = stack_patches(&base, segment)?;
        let _ = self.draft_apply(token, &patches)?;
        Ok(())
    }

    /// 松手提交当前 LUT 栈手势；同值不改变修订。
    ///
    /// # Errors
    ///
    /// 令牌失效或保存失败。
    pub fn commit_lut_stack_gesture(
        &self,
        token: GestureToken,
    ) -> Result<CommitOutcome, ServiceError> {
        self.draft_commit(token)
    }

    /// 取消未提交的 LUT 栈手势。
    ///
    /// # Errors
    ///
    /// 令牌失效或冻结。
    pub fn cancel_lut_stack_gesture(&self, token: GestureToken) -> Result<(), ServiceError> {
        let _ = self.draft_cancel(token)?;
        Ok(())
    }

    /// 有序栈的 LUT 候选：追加到末尾，或替换指定条目（保留位置与范围）。
    /// 与预设/LUT 试用共用同一意图水位、候选槽与取消路径。
    ///
    /// # Errors
    ///
    /// 没有会话、令牌／归属不符、资源不可用或动作非法。
    #[allow(
        clippy::too_many_arguments,
        reason = "同一接纳边界的归属凭据与候选选项必须同时到达"
    )]
    pub fn lut_stack_trial_begin(
        &self,
        intent: u64,
        candidate: u64,
        token: u64,
        digest: &str,
        interpretation: &str,
        strength_percent: u8,
        action: &str,
        entry_id: Option<u32>,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
        continue_token: bool,
    ) -> Result<LutTrialAck, ServiceError> {
        let reference = LocalLutRef::new(digest, interpretation, strength_percent)
            .map_err(|_| ServiceError::Fault("lut.trial.reference"))?;
        let resource = if continue_token {
            self.prepare_local_lut_ref(&reference)
        } else {
            self.prepare_local_lut_ref_verified(&reference)
        };
        if reference.is_effective() && resource.is_err() {
            return Err(ServiceError::Fault("lut.trial.resource"));
        }
        let (activation_id, context, revision, generation, issued_token) = {
            let mut state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            {
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.is_frozen() || edit_context.is_some_and(|v| v != ledger.edit_context()) {
                    return Err(ServiceError::Stale("edit_context"));
                }
                if base_revision.is_some_and(|v| v != ledger.revision()) {
                    return Err(ServiceError::Stale("revision"));
                }
            }
            if intent <= state.trial_intent_high {
                return Err(ServiceError::Stale("trial.intent"));
            }
            if let Some(trial) = state.trial.as_ref() {
                if continue_token {
                    if trial.token != token {
                        return Err(ServiceError::Stale("trial.token"));
                    }
                } else if trial.token == token {
                    return Err(ServiceError::Stale("trial.token"));
                }
            } else if continue_token {
                return Err(ServiceError::Stale("trial.token"));
            }
            let issued = if continue_token {
                token
            } else {
                self.trial_seq
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            };
            let activation_id = state.activation_id;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let context = ledger.edit_context();
            let revision = ledger.revision();
            let base = ledger.confirmed().clone();
            let document = apply_lut_edit(
                &base,
                digest,
                interpretation,
                strength_percent,
                action,
                entry_id,
            )?;
            let generation = ledger.bump_render_generation();
            state.trial_intent_high = intent;
            state.trial = Some(TrialState {
                token: issued,
                intent,
                preset_id: format!("lut-stack-candidate-{candidate}"),
                patch: crate::patch::AdjustmentPatch::v1(std::collections::BTreeMap::new()),
                base,
                document,
                effects: Vec::new(),
                style_lut: Some(LutStackCandidate {
                    candidate,
                    action: action.to_string(),
                    entry_id,
                }),
            });
            (activation_id, context, revision, generation, issued)
        };
        self.sync_preview_generations();
        Ok(LutTrialAck {
            token: issued_token,
            intent,
            candidate,
            activation_id,
            edit_context: context,
            base_revision: revision,
            render_generation: generation,
        })
    }

    /// 应用有序栈 LUT 候选：消费令牌并原子落一步；重复或迟到请求按原身份拒绝。
    ///
    /// # Errors
    ///
    /// 令牌／候选／归属不符、草稿未收束或确认失败。
    pub fn lut_stack_trial_apply(
        &self,
        intent: u64,
        token: u64,
        candidate: u64,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
    ) -> Result<CommitOutcome, ServiceError> {
        let activation_id = activation.unwrap_or_else(|| self.activation_id());
        let result = self.lut_stack_trial_apply_inner(
            intent,
            token,
            candidate,
            activation,
            edit_context,
            base_revision,
        );
        match &result {
            Ok(outcome) => self.record_style_settlement(crate::StyleCandidateSettlement {
                activation_id,
                token,
                intent,
                candidate,
                outcome: crate::StyleCandidateOutcome::Applied {
                    revision: outcome.revision(),
                },
            }),
            Err(ServiceError::Stale(what))
                if self
                    .style_candidate_settlement(activation_id, token, intent, candidate)
                    .is_none() =>
            {
                self.record_style_settlement(crate::StyleCandidateSettlement {
                    activation_id,
                    token,
                    intent,
                    candidate,
                    outcome: crate::StyleCandidateOutcome::Rejected {
                        reason: (*what).to_string(),
                    },
                });
            }
            Err(_) => {}
        }
        result
    }

    fn lut_stack_trial_apply_inner(
        &self,
        intent: u64,
        token: u64,
        candidate: u64,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
    ) -> Result<CommitOutcome, ServiceError> {
        let (outcome, ticket) = {
            let mut state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            let trial = state
                .trial
                .as_ref()
                .ok_or(ServiceError::Stale("trial.token"))?
                .clone();
            let matches_stack_candidate = trial
                .style_lut
                .as_ref()
                .is_some_and(|info| info.candidate == candidate);
            if trial.token != token
                || trial.intent != intent
                || trial.preset_id != format!("lut-stack-candidate-{candidate}")
                || !matches_stack_candidate
            {
                return Err(ServiceError::Stale("trial.candidate"));
            }
            let binding = state.binding.clone().ok_or(ServiceError::NoSession)?;
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let context = ledger.edit_context();
            if ledger.is_frozen() || edit_context.is_some_and(|v| v != context) {
                return Err(ServiceError::Stale("edit_context"));
            }
            if base_revision.is_some_and(|v| v != ledger.revision()) {
                return Err(ServiceError::Stale("revision"));
            }
            if ledger.draft().is_some() {
                return Err(ServiceError::Fault("trial.draft_pending"));
            }
            if ledger.confirmed().content_key() != trial.base.content_key() {
                return Err(ServiceError::Stale("revision"));
            }
            let outcome = ledger.commit_exact_document(trial.document.clone())?;
            let revision = ledger.revision();
            let document = ledger.confirmed().clone();
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                &document,
                revision,
            );
            snapshot.validate_params()?;
            state.committed = Some(snapshot.clone());
            state.draft = document.global.clone();
            state.revision = revision;
            state.trial = None;
            self.analysis_invalidate_locked(&mut state);
            (
                outcome,
                (
                    binding,
                    variant_id,
                    revision,
                    document,
                    snapshot.versions.clone(),
                ),
            )
        };
        self.sync_preview_generations();
        if matches!(outcome, CommitOutcome::Committed { .. }) {
            let (binding, variant_id, revision, document, versions) = ticket;
            self.enqueue_save_ticket(&binding, &variant_id, revision, &document, &versions);
        }
        Ok(outcome)
    }
}
