//! C13 · 本地 LUT 试用候选（D3）。
//!
//! 试用只是一份候选编辑：从确认基线派生、只进预览、不写账本。每次强度更新带单调
//! 候选号；应用必须在同一临界区复核 token、候选号、激活／上下文／修订与草稿门禁，
//! 迟到或旧候选一律不能确认。取消、换图、切方案与离开面板共用既有失效入口。

use std::sync::atomic::Ordering;

use lumicraft_core::LocalLutRef;

use crate::error::ServiceError;
use crate::gesture::CommitOutcome;
use crate::trial::TrialState;
use crate::{EditorService, lock};

/// 一次 LUT 试用的归属回执。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LutTrialAck {
    pub token: u64,
    pub intent: u64,
    pub candidate: u64,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    pub render_generation: u64,
}

impl EditorService {
    /// 开始或更新一次 LUT 试用。强度手势沿同一 token 递增候选号；换选也走这里。
    ///
    /// # Errors
    ///
    /// 没有会话、激活／上下文／修订不符、意图或候选不递增、资源不可用。
    #[allow(
        clippy::too_many_arguments,
        reason = "同一接纳边界的全部归属凭据必须同时到达"
    )]
    pub fn lut_trial_begin(
        &self,
        intent: u64,
        candidate: u64,
        token: u64,
        reference: &LocalLutRef,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
        continue_token: bool,
    ) -> Result<LutTrialAck, ServiceError> {
        reference
            .validate()
            .map_err(|_| ServiceError::Fault("lut.trial.reference"))?;
        // 非零强度先核验资源；零强度保留选择但不绑定。
        // 新试用是接纳边界，必须核验对象；末次强度手势沿用已核验的同一引用可复用缓存。
        let resource = if continue_token {
            self.prepare_local_lut_ref(reference)
        } else {
            self.prepare_local_lut_ref_verified(reference)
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
            if !continue_token {
                let current = state.trial.as_ref().and_then(|trial| {
                    if let Some(patch) = trial.patch.local_lut.as_ref() {
                        match patch {
                            crate::patch::LutPatch::Set(slot) if slot.is_effective() => {
                                Some(trial.token)
                            }
                            _ => None,
                        }
                    } else {
                        None
                    }
                });
                if current.is_some_and(|current| current == token) {
                    return Err(ServiceError::Stale("trial.token"));
                }
            } else if state
                .trial
                .as_ref()
                .is_none_or(|trial| trial.token != token)
            {
                return Err(ServiceError::Stale("trial.token"));
            }
            let issued = if continue_token {
                token
            } else {
                self.trial_seq.fetch_add(1, Ordering::SeqCst)
            };
            let activation_id = state.activation_id;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let context = ledger.edit_context();
            let revision = ledger.revision();
            let document = ledger
                .confirmed()
                .clone()
                .with_local_lut(Some(reference.clone()));
            let generation = ledger.bump_render_generation();
            state.trial_intent_high = intent;
            state.trial = Some(TrialState {
                token: issued,
                intent,
                preset_id: format!("lut-candidate-{candidate}"),
                patch: crate::patch::AdjustmentPatch::v2(
                    std::collections::BTreeMap::new(),
                    Some(crate::patch::LutPatch::Set(reference.clone())),
                ),
                document,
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

    /// 取消 LUT 试用：只作废候选并推进渲染代次，不写确认、不追加修订。
    /// 即使没有在途候选也登记意图水位，迟到的旧开始／应用不能复活候选。
    ///
    /// # Errors
    ///
    /// 没有会话、激活／上下文不符或意图不递增。
    pub fn lut_trial_cancel(
        &self,
        intent: u64,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<LutTrialAck, ServiceError> {
        let (activation_id, context, revision, generation) = {
            let mut state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            {
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.is_frozen() || edit_context.is_some_and(|v| v != ledger.edit_context()) {
                    return Err(ServiceError::Stale("edit_context"));
                }
                if intent <= state.trial_intent_high {
                    return Err(ServiceError::Stale("trial.intent"));
                }
            }
            let (context, revision) = {
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                (ledger.edit_context(), ledger.revision())
            };
            let generation = state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .bump_render_generation();
            state.trial_intent_high = intent;
            state.trial = None;
            (state.activation_id, context, revision, generation)
        };
        self.sync_preview_generations();
        Ok(LutTrialAck {
            token: 0,
            intent,
            candidate: 0,
            activation_id,
            edit_context: context,
            base_revision: revision,
            render_generation: generation,
        })
    }

    /// 明确移除本地 LUT：不需要资源存在，走同一确认边界产生可撤销的一次修订。
    ///
    /// # Errors
    ///
    /// 激活／上下文／修订不符、草稿未收束或确认失败。
    pub fn remove_local_lut(
        &self,
        intent: u64,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
    ) -> Result<CommitOutcome, ServiceError> {
        let (outcome, ticket) = {
            let mut state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            if intent <= state.trial_intent_high {
                return Err(ServiceError::Stale("trial.intent"));
            }
            state.trial_intent_high = intent;
            state.trial = None;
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
            let _ = ledger.apply_implicit(&[crate::gesture::EditPatch::LocalLut(None)])?;
            let outcome = ledger.commit_current()?;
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

    /// 应用 LUT 试用：只有与最新已接纳候选完全相符的令牌可以推进一次确认。
    ///
    /// # Errors
    ///
    /// 令牌／候选／归属不符、草稿未收束或确认失败。
    pub fn lut_trial_apply(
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
            if trial.token != token
                || trial.intent != intent
                || trial.preset_id != format!("lut-candidate-{candidate}")
            {
                return Err(ServiceError::Fault(Box::leak(
                    format!(
                        "trial.candidate req(intent={intent},candidate={candidate},token={token}) actual({},{},{})",
                        trial.intent, trial.preset_id, trial.token
                    )
                    .into_boxed_str(),
                )));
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
            let reference = match trial.patch.local_lut.as_ref() {
                Some(crate::patch::LutPatch::Set(reference)) => reference.clone(),
                _ => return Err(ServiceError::Stale("trial.candidate")),
            };
            // 候选只作为一个原子补丁进入账本：撤销／重做与保存都走同一条确认链。
            let _ =
                ledger.apply_implicit(&[crate::gesture::EditPatch::LocalLut(Some(reference))])?;
            let outcome = ledger.commit_current()?;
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
