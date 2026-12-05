//! C10 预设试用（D5）。
//!
//! 试用候选只在预览侧可见：它不改确认文档、不产生修订、不排队保存、不进导出快照。
//! 开始／换项／取消／应用共用前端单调递增的意图号；服务先核对激活、上下位和意图水位，
//! 再改候选。迟到命令只会撞上水位，无法复活已取消的试用或撤掉更新的候选。

use lumicraft_core::{EditDocument, ParamValue, spec_for_str};
use std::sync::atomic::Ordering;

use crate::archive::PresetRecord;
use crate::error::ServiceError;
use crate::gesture::EditPatch;
use crate::patch::{self, AdjustmentPatch, PATCH_FORMAT_VERSION, PatchValue};
use crate::{CommitOutcome, EditorService};

/// 当前试用候选。只在确认基线之上叠加所选参数，不持有会话身份之外的东西。
#[derive(Debug, Clone)]
pub struct TrialState {
    pub token: u64,
    pub intent: u64,
    pub preset_id: String,
    pub patch: AdjustmentPatch,
    pub document: EditDocument,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrialAck {
    pub token: u64,
    pub intent: u64,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    pub render_generation: u64,
    pub keys: Vec<String>,
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("trial.lock"))
}

fn patches_of(patch: &AdjustmentPatch) -> Vec<EditPatch> {
    patch
        .entries
        .iter()
        .map(|(key, value)| EditPatch::Global {
            key: key.clone(),
            value: match value {
                PatchValue::Set(raw) => raw.clone(),
                PatchValue::UseDefault => {
                    ParamValue::F32(spec_for_str(key).map_or(0.0, |spec| spec.default))
                }
            },
        })
        .collect()
}

/// 取预设中被勾选的项；空集合表示取预设保存时的全部项。
fn project(preset: &PresetRecord, keys: &[String]) -> Result<AdjustmentPatch, ServiceError> {
    if keys.is_empty() {
        return Ok(preset.patch.clone());
    }
    let selected = patch::select_keys(keys)?;
    let mut entries = std::collections::BTreeMap::new();
    for key in selected {
        let value = preset
            .patch
            .entries
            .get(key)
            .ok_or(ServiceError::Patch(patch::PatchError::UnknownKey))?
            .clone();
        entries.insert(key.to_string(), value);
    }
    Ok(AdjustmentPatch {
        format_version: PATCH_FORMAT_VERSION,
        entries,
    })
}

impl EditorService {
    /// 当前试用候选文档（只供预览），无试用时为确认／草稿候选。
    #[must_use]
    pub fn candidate_document(&self) -> Option<EditDocument> {
        let state = self.state.lock().ok()?;
        if let Some(trial) = state.trial.as_ref() {
            return Some(trial.document.clone());
        }
        state
            .ledger
            .as_ref()
            .map(|ledger| ledger.candidate().clone())
    }

    /// 开始或换项：从同一确认基线重算，旧候选帧由渲染代次栅栏挡掉。
    ///
    /// # Errors
    ///
    /// 没有会话、令牌过期、激活／上下文／修订不符、预设不可用或意图不递增。
    #[allow(
        clippy::too_many_arguments,
        reason = "同一接纳边界的六个契约令牌必须同时到达"
    )]
    pub fn trial_begin(
        &self,
        intent: u64,
        preset_id: &str,
        keys: &[String],
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
    ) -> Result<TrialAck, ServiceError> {
        let preset = self.load_preset(preset_id)?;
        let projected = project(&preset, keys)?;
        let (document, activation_id, edit_context_value, revision) = {
            let state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let context = ledger.edit_context();
            if ledger.is_frozen() || edit_context.is_some_and(|value| value != context) {
                return Err(ServiceError::Stale("edit_context"));
            }
            if base_revision.is_some_and(|value| value != ledger.revision()) {
                return Err(ServiceError::Stale("revision"));
            }
            if intent <= state.trial_intent_high {
                return Err(ServiceError::Stale("trial.intent"));
            }
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let outcome = patch::apply(
                ledger.confirmed(),
                &projected,
                session.source.source_kind(),
                session.source.effective_size,
            )?;
            let activation_id = state.activation_id;
            (outcome.document, activation_id, context, ledger.revision())
        };
        let token = self.trial_seq.fetch_add(1, Ordering::SeqCst);
        let generation = {
            let mut state = lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let generation = ledger.bump_render_generation();
            state.trial_intent_high = intent;
            state.trial = Some(TrialState {
                token,
                intent,
                preset_id: preset_id.to_string(),
                patch: projected.clone(),
                document,
            });
            generation
        };
        self.sync_preview_generations();
        Ok(TrialAck {
            token,
            intent,
            activation_id,
            edit_context: edit_context_value,
            base_revision: revision,
            render_generation: generation,
            keys: projected.entries.keys().cloned().collect(),
        })
    }

    /// 取消试用。即使尚无候选也登记水位，迟到的旧开始不能复活试用。
    ///
    /// # Errors
    ///
    /// 没有会话、激活／上下文不符或意图不递增。
    pub fn trial_cancel(
        &self,
        intent: u64,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<TrialAck, ServiceError> {
        let (activation_id, edit_context_value, revision, generation) = {
            let mut state = lock(&self.state)?;
            let activation_id = state.activation_id;
            if activation.is_some_and(|value| value != activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let context = ledger.edit_context();
            let revision = ledger.revision();
            if edit_context.is_some_and(|value| value != context) {
                return Err(ServiceError::Stale("edit_context"));
            }
            if intent <= state.trial_intent_high {
                return Err(ServiceError::Stale("trial.intent"));
            }
            state.trial_intent_high = intent;
            state.trial = None;
            let generation = state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .bump_render_generation();
            (activation_id, context, revision, generation)
        };
        self.sync_preview_generations();
        Ok(TrialAck {
            token: 0,
            intent,
            activation_id,
            edit_context: edit_context_value,
            base_revision: revision,
            render_generation: generation,
            keys: Vec::new(),
        })
    }

    /// 明确应用：在同一接纳边界消费试用令牌，走一次单图确认与自动保存。
    ///
    /// # Errors
    ///
    /// 令牌／意图不符、激活／上下文／修订不符、冻结或草稿未收束。
    #[allow(
        clippy::too_many_arguments,
        reason = "应用边界必须同时核对六个契约令牌"
    )]
    pub fn trial_apply(
        &self,
        intent: u64,
        token: u64,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
    ) -> Result<CommitOutcome, ServiceError> {
        let outcome = {
            let mut state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            let trial_patch = {
                let trial = state
                    .trial
                    .as_ref()
                    .ok_or(ServiceError::Stale("trial.token"))?;
                if trial.token != token || trial.intent != intent {
                    return Err(ServiceError::Stale("trial.token"));
                }
                trial.patch.clone()
            };
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let context = ledger.edit_context();
            if ledger.is_frozen() || edit_context.is_some_and(|value| value != context) {
                return Err(ServiceError::Stale("edit_context"));
            }
            if base_revision.is_some_and(|value| value != ledger.revision()) {
                return Err(ServiceError::Stale("revision"));
            }
            if ledger.draft().is_some() {
                return Err(ServiceError::Fault("trial.draft_pending"));
            }
            let patches = patches_of(&trial_patch);
            let _ = ledger.apply_implicit(&patches)?;
            let outcome = ledger.commit_current()?;
            let revision = ledger.revision();
            let confirmed = ledger.confirmed().global.clone();
            state.draft = confirmed;
            state.revision = revision;
            // 令牌一次性消费：重复应用与迟到应用都拿不到候选。
            state.trial = None;
            outcome
        };
        self.sync_preview_generations();
        if matches!(outcome, CommitOutcome::Committed { .. }) {
            self.publish_committed()?;
        }
        Ok(outcome)
    }

    /// 内部失效：离开面板、切工具、前后对比、普通编辑或切图前作废候选。
    /// 意图水位不清零，旧命令仍无法在本次上下文中复活。
    pub fn invalidate_trial(&self) {
        let changed = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            let had = state.trial.take().is_some();
            let generation = if had {
                state
                    .ledger
                    .as_mut()
                    .map(crate::gesture::EditLedger::bump_render_generation)
            } else {
                None
            };
            (had, generation)
        };
        if changed.0 && changed.1.is_some() {
            self.sync_preview_generations();
        }
    }

    /// 新激活：意图水位归零，绑定新会话。
    pub(crate) fn reset_trial_on_activation(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.trial = None;
            state.trial_intent_high = 0;
        }
    }
}
