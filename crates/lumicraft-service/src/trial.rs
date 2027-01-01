//! C10 预设试用（D5）。
//!
//! 试用候选只在预览侧可见：它不改确认文档、不产生修订、不排队保存、不进导出快照。
//! 开始／换项／取消／应用共用前端单调递增的意图号；服务先核对激活、上下位和意图水位，
//! 再改候选。迟到命令只会撞上水位，无法复活已取消的试用或撤掉更新的候选。

// 试套接纳边界要把七个契约令牌与四类选择分支一次性核对，函数天然较长。
#![allow(
    clippy::too_many_lines,
    reason = "project 覆盖标量/LUT/胶片/光色四类选择；试套接纳在两临界区内核对全部令牌"
)]

use lumicraft_core::EditDocument;
use std::sync::atomic::Ordering;

use crate::archive::PresetRecord;
use crate::error::ServiceError;
use crate::patch::{self, AdjustmentPatch};
use crate::{CommitOutcome, EditorService};

/// 当前试用候选。只在确认基线之上叠加所选参数，不持有会话身份之外的东西。
#[derive(Debug, Clone)]
pub struct TrialState {
    pub token: u64,
    pub intent: u64,
    pub preset_id: String,
    pub patch: AdjustmentPatch,
    /// 确认基线：候选与最终确认都从它合并，保证预览／应用逐字节一致。
    pub base: EditDocument,
    pub document: EditDocument,
    /// 按项预检摘要；确认时随候选一起消费，不重算、不重放补丁。
    pub effects: Vec<crate::style_preflight::EffectRow>,
    /// V4-13：有序 LUT 候选（追加/换表）标记；存在时 apply 提交候选文档而非重放单槽补丁。
    pub style_lut: Option<crate::lut_stack::LutStackCandidate>,
}

/// 给前端的一条按项预检结论（serde 友好，不含非静态引用）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrialEffectWire {
    pub key: String,
    /// `changed` / `reset` / `skipped_paused` / `inactive_by_mono`。
    pub kind: String,
    /// 跳过的成因组；其余为 `null`。
    pub group: Option<String>,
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
    /// V3-09：按项预检摘要；取消时为空。
    pub effects: Vec<TrialEffectWire>,
}

fn lock<T>(mutex: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("trial.lock"))
}

fn effect_kind_code(kind: crate::style_preflight::EffectKind) -> String {
    use crate::style_preflight::EffectKind as E;
    match kind {
        E::Changed => "changed",
        E::Reset => "reset",
        E::SkippedPaused => "skippedPaused",
        E::InactiveByMono => "inactiveByMono",
    }
    .to_string()
}

/// 桌面「试全部」的默认预设投影：导入预设只采用默认选中项，旧／手工预设沿用全部。
///
/// # Errors
///
/// 默认项集合与保存补丁不兼容时返回 [`ServiceError::Patch`]。
pub fn project_default_preset(preset: &PresetRecord) -> Result<AdjustmentPatch, ServiceError> {
    project(preset, &[], true)
}

/// 取预设中被勾选的项。
///
/// 审阅意见 1：`all=true`（"试全部"）才展开预设保存的全部项；`all=false` 时即使
/// `keys` 为空也是**显式空集合**，返回空补丁，由调用方撤销候选并禁用应用。
/// 标量、LUT、胶片与光色按项共用一份选择表，可混选；空标量子集合法（全类型项）。
pub(crate) fn project(
    preset: &PresetRecord,
    keys: &[String],
    all: bool,
) -> Result<AdjustmentPatch, ServiceError> {
    if all {
        // V4-13：新导入预设带默认选择集合时只展开默认项（直接兼容项）；旧预设与手工保存
        // 未记录默认选择，沿用旧约定展开全部已保存项。
        return match preset.default_keys.as_deref() {
            Some(default_keys) => project_selected(preset, default_keys),
            None => Ok(preset.patch.clone()),
        };
    }
    project_selected(preset, keys)
}

fn project_selected(
    preset: &PresetRecord,
    keys: &[String],
) -> Result<AdjustmentPatch, ServiceError> {
    let mut scalar_keys = Vec::new();
    let mut light_keys = Vec::new();
    let mut want_lut = false;
    let mut film_keys: Vec<&str> = Vec::new();
    for key in keys {
        if key == crate::patch::LUT_PATCH_KEY {
            want_lut = true;
        } else if lumicraft_core::FILM_SELECT_KEYS.contains(&key.as_str()) {
            if film_keys.contains(&key.as_str()) {
                return Err(ServiceError::Patch(patch::PatchError::DuplicateKey));
            }
            film_keys.push(key.as_str());
        } else if lumicraft_core::light_color_keys::ALL.contains(&key.as_str()) {
            if light_keys.contains(key) {
                return Err(ServiceError::Patch(patch::PatchError::DuplicateKey));
            }
            light_keys.push(key.clone());
        } else {
            scalar_keys.push(key.clone());
        }
    }
    let selected = if scalar_keys.is_empty() {
        Vec::new()
    } else {
        patch::select_keys(&scalar_keys)?
    };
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
    let local_lut = if want_lut {
        preset
            .patch
            .local_lut
            .clone()
            .or(Some(crate::patch::LutPatch::Reset))
    } else {
        None
    };
    // 逐分量投影：只写被选中的键，未选项保留目标原值。
    let film = if film_keys.is_empty() {
        None
    } else {
        let initial = lumicraft_core::FilmStyle::initial();
        let selected = preset.patch.film.as_ref();
        let mut parts = lumicraft_core::FilmPatchParts::default();
        for key in &film_keys {
            let source_component =
                selected
                    .and_then(|item| item.selected(key))
                    .unwrap_or_else(|| {
                        initial
                            .component(key)
                            .unwrap_or(lumicraft_core::FilmComponent {
                                enabled: false,
                                strength_percent: 0,
                            })
                    });
            parts = match *key {
                lumicraft_core::FILM_TEXTURE_KEY => lumicraft_core::FilmPatchParts {
                    texture: Some(source_component),
                    ..parts
                },
                lumicraft_core::FILM_GRAIN_KEY => lumicraft_core::FilmPatchParts {
                    grain: Some(source_component),
                    ..parts
                },
                _ => lumicraft_core::FilmPatchParts {
                    glow: Some(source_component),
                    ..parts
                },
            };
        }
        Some(parts)
    };
    // 光色按项投影：只保留被选中的子结构，未选保留目标原值。
    let light = if light_keys.is_empty() {
        None
    } else {
        preset
            .patch
            .light_color
            .as_ref()
            .map(|parts| parts.select(&light_keys))
            .filter(|parts| !parts.is_empty())
    };
    // 有光色时进 v4 信封（可与其它分支共存）；否则沿用旧信封避免误标版本。
    if let Some(light) = light {
        let mut patch = AdjustmentPatch::v4(light);
        patch.entries = entries;
        patch.local_lut = local_lut;
        patch.film = film;
        crate::patch::set_capture_version(&mut patch);
        return Ok(patch);
    }
    // 无类型化分支时保持旧信封，避免把纯标量选择误标成 v3；
    // V4-13：全图 LUT 序列需升到 v7 信封。
    if film.is_none() {
        let mut patch = match local_lut {
            Some(lut) => AdjustmentPatch::v2(entries, Some(lut)),
            None => AdjustmentPatch::v1(entries),
        };
        crate::patch::set_capture_version(&mut patch);
        return Ok(patch);
    }
    let mut patch = AdjustmentPatch::v3(entries, local_lut, film);
    crate::patch::set_capture_version(&mut patch);
    Ok(patch)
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
        self.trial_begin_selected(
            intent,
            preset_id,
            keys,
            true,
            activation,
            edit_context,
            base_revision,
        )
    }

    /// V3-09：显式区分「全部」与「勾选」。
    /// `all=true` 展开预设保存的全部项；`all=false` 时 `keys` 空即显式空集合，
    /// 投影为空补丁，调用方据此撤销候选并禁用应用（审阅意见 1）。
    ///
    /// # Errors
    ///
    /// 同 [`Self::trial_begin`]；空集合不是错误，而是返回没有有效项的 ack。
    #[allow(
        clippy::too_many_arguments,
        reason = "同一接纳边界的七个契约令牌与选择模式必须同时到达"
    )]
    pub fn trial_begin_selected(
        &self,
        intent: u64,
        preset_id: &str,
        keys: &[String],
        all: bool,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
    ) -> Result<TrialAck, ServiceError> {
        let preset = self.load_preset(preset_id)?;
        let projected = project(&preset, keys, all)?;
        // 第一临界区：只读校验并在确认基线上算出候选，不写任何试用状态。
        let (document, effects, base, activation_id, edit_context_value, revision) = {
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
            let base = ledger.confirmed().clone();
            // 预检与确认共用同一合并入口：显式空补丁产出"无有效项"的确认文档，
            // 由调用方撤销候选、禁用应用（审阅意见 1）。
            let preflight = crate::style_preflight::merge_effective(
                &base,
                &projected,
                &base,
                session.source.source_kind(),
                session.source.effective_size,
            )?;
            let activation_id = state.activation_id;
            (
                preflight.document,
                preflight.effects,
                base,
                activation_id,
                context,
                ledger.revision(),
            )
        };
        // 调试构建可在此停住，让「旧开始已校验、尚未安装」与取消／换图交错。
        #[cfg(debug_assertions)]
        if let Some(barrier) = self.trial_barrier.lock().ok().and_then(|slot| slot.clone()) {
            barrier.wait();
        }
        #[cfg(debug_assertions)]
        if let Some(resume) = self
            .trial_resume_barrier
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
        {
            resume.wait();
        }
        // 第二临界区：安装前复核同一组身份与水位，不用先前通过的校验接纳。
        let token = self.trial_seq.fetch_add(1, Ordering::SeqCst);
        let generation = {
            let mut state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id)
                || state.activation_id != activation_id
            {
                return Err(ServiceError::Stale("activation"));
            }
            let high = state.trial_intent_high;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let context = ledger.edit_context();
            if ledger.is_frozen() || context != edit_context_value {
                return Err(ServiceError::Stale("edit_context"));
            }
            if ledger.revision() != revision || intent <= high {
                return Err(ServiceError::Stale("trial.intent"));
            }
            let generation = ledger.bump_render_generation();
            state.trial_intent_high = intent;
            state.trial = Some(TrialState {
                token,
                intent,
                preset_id: preset_id.to_string(),
                patch: projected.clone(),
                base,
                document,
                effects: effects.clone(),
                style_lut: None,
            });
            generation
        };
        self.sync_preview_generations();
        // 回执的 keys 覆盖所有选中单位：标量、LUT、胶片与光色子结构。
        let mut keys: Vec<String> = projected.entries.keys().cloned().collect();
        if projected.local_lut.is_some() {
            keys.push(crate::patch::LUT_PATCH_KEY.to_string());
        }
        if let Some(film) = &projected.film {
            for key in lumicraft_core::FILM_SELECT_KEYS {
                if film.selected(key).is_some() {
                    keys.push(key.to_string());
                }
            }
        }
        if let Some(light) = &projected.light_color {
            keys.extend(light.selected_keys().into_iter().map(str::to_string));
        }
        let effects = effects
            .iter()
            .map(|row| TrialEffectWire {
                key: row.key.clone(),
                kind: effect_kind_code(row.kind),
                group: row.group.map(str::to_string),
            })
            .collect();
        Ok(TrialAck {
            token,
            intent,
            activation_id,
            edit_context: edit_context_value,
            base_revision: revision,
            render_generation: generation,
            keys,
            effects,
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
            effects: Vec::new(),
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
        let activation_id = activation.unwrap_or_else(|| self.activation_id());
        let result = self.trial_apply_inner(intent, token, activation, edit_context, base_revision);
        match &result {
            Ok(outcome) => self.record_style_settlement(crate::StyleCandidateSettlement {
                activation_id,
                token,
                intent,
                candidate: 0,
                outcome: crate::StyleCandidateOutcome::Applied {
                    revision: outcome.revision(),
                },
            }),
            Err(ServiceError::Stale(what))
                if self
                    .style_candidate_settlement(activation_id, token, intent, 0)
                    .is_none() =>
            {
                self.record_style_settlement(crate::StyleCandidateSettlement {
                    activation_id,
                    token,
                    intent,
                    candidate: 0,
                    outcome: crate::StyleCandidateOutcome::Rejected {
                        reason: (*what).to_string(),
                    },
                });
            }
            Err(_) => {}
        }
        result
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "应用边界必须同时核对六个契约令牌"
    )]
    fn trial_apply_inner(
        &self,
        intent: u64,
        token: u64,
        activation: Option<u64>,
        edit_context: Option<u64>,
        base_revision: Option<u64>,
    ) -> Result<CommitOutcome, ServiceError> {
        #[cfg(debug_assertions)]
        if let Some(barrier) = self
            .trial_apply_barrier
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
        {
            barrier.wait();
        }
        #[cfg(debug_assertions)]
        if let Some(resume) = self
            .trial_apply_resume_barrier
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
        {
            resume.wait();
        }
        let (outcome, ticket) = {
            let mut state = lock(&self.state)?;
            if activation.is_some_and(|value| value != state.activation_id) {
                return Err(ServiceError::Stale("activation"));
            }
            // 消费预览阶段已合并好的候选文档，不再重放补丁（审阅意见 1）：
            // 预检跳过的停用值与预览画面逐字节对应，确认不会偷偷写回。
            let (candidate, candidate_base_key) = {
                let trial = state
                    .trial
                    .as_ref()
                    .ok_or(ServiceError::Stale("trial.token"))?;
                if trial.token != token || trial.intent != intent {
                    return Err(ServiceError::Stale("trial.token"));
                }
                (trial.document.clone(), trial.base.content_key())
            };
            // 票据在消费令牌的同一临界区冻结：后续发布与保存只用这份绑定与文档。
            let source = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source
                .clone();
            let binding = state.binding.clone().ok_or(ServiceError::NoSession)?;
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
            // 基线变化（确认文档内容身份与候选基线不符）时拒绝陈旧确认，要求重新预览。
            if ledger.confirmed().content_key() != candidate_base_key {
                return Err(ServiceError::Stale("revision"));
            }
            let outcome = ledger.commit_exact_document(candidate)?;
            let revision = ledger.revision();
            let document = ledger.confirmed().clone();
            let snapshot = lumicraft_io::snapshot_with_document(&source, &document, revision);
            snapshot.validate_params()?;
            state.committed = Some(snapshot.clone());
            state.draft = document.global.clone();
            state.revision = revision;
            self.analysis_invalidate_locked(&mut state);
            // 令牌一次性消费：重复应用与迟到应用都拿不到候选。
            state.trial = None;
            (
                outcome,
                (
                    binding,
                    state
                        .variant
                        .as_ref()
                        .map_or_else(String::new, |v| v.variant_id.clone()),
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
        if changed.0
            && let Some(library) = self.lut_library()
        {
            library.release_prepared();
        }
    }

    /// 新激活：意图水位归零，绑定新会话。
    pub(crate) fn reset_trial_on_activation(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.trial = None;
            state.trial_intent_high = 0;
        }
        let _ = self.cancel_background_candidate();
        if let Some(library) = self.lut_library() {
            library.release_prepared();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_core::{BandAdjust, LightColorPatchParts};

    fn preset(light: Option<LightColorPatchParts>) -> PresetRecord {
        let patch = match light {
            Some(parts) => AdjustmentPatch::v4(parts),
            None => AdjustmentPatch {
                creative_style: None,
                format_version: patch::PATCH_FORMAT_VERSION,
                entries: [(
                    "tone.contrast".to_string(),
                    patch::PatchValue::Set(lumicraft_core::ParamValue::F32(0.4)),
                )]
                .into(),
                ..AdjustmentPatch::default_for_v4()
            },
        };
        PresetRecord {
            id: "1".to_string(),
            name: "p".to_string(),
            patch,
            default_keys: None,
        }
    }

    #[test]
    fn empty_keys_mean_all_only_when_all_flag_set() {
        let record = preset(Some(LightColorPatchParts {
            band_red: Some(BandAdjust {
                hue_shift: 1,
                saturation: 2,
                lightness: 3,
            }),
            ..LightColorPatchParts::default()
        }));
        // 旧约定（全部）：空键展开预设的所有项。
        let all = project(&record, &[], true).unwrap();
        assert!(all.light_color.is_some());
        // 显式空（勾选模式且无勾选项）：空补丁，不展开成全部。
        let none = project(&record, &[], false).unwrap();
        assert!(none.light_color.is_none());
        assert!(none.entries.is_empty());
        assert!(none.film.is_none());
    }

    #[test]
    fn explicit_selection_projects_only_chosen_substructure() {
        let record = preset(Some(LightColorPatchParts {
            band_red: Some(BandAdjust {
                hue_shift: 1,
                saturation: 2,
                lightness: 3,
            }),
            band_blue: Some(BandAdjust {
                hue_shift: 4,
                saturation: 5,
                lightness: 6,
            }),
            ..LightColorPatchParts::default()
        }));
        let projected = project(
            &record,
            &[lumicraft_core::light_color_keys::BAND_RED.to_string()],
            false,
        )
        .unwrap();
        let light = projected.light_color.unwrap();
        assert!(light.band_red.is_some());
        assert!(light.band_blue.is_none());
    }

    #[test]
    fn imported_default_keys_limit_all_trial_and_approximate_needs_explicit_selection() {
        let mut entries = std::collections::BTreeMap::new();
        entries.insert(
            "exposure.ev".to_string(),
            patch::PatchValue::Set(lumicraft_core::ParamValue::F32(0.5)),
        );
        entries.insert(
            "tone.contrast".to_string(),
            patch::PatchValue::Set(lumicraft_core::ParamValue::F32(0.25)),
        );
        let record = PresetRecord {
            id: "9".to_string(),
            name: "mixed".to_string(),
            patch: AdjustmentPatch::v1(entries),
            default_keys: Some(vec!["exposure.ev".to_string()]),
        };
        let all = project(&record, &[], true).unwrap();
        assert_eq!(all.entries.len(), 1, "试全部只展开默认选中的直接项");
        assert!(all.entries.contains_key("exposure.ev"));
        let selected = project(&record, &["tone.contrast".to_string()], false).unwrap();
        assert_eq!(selected.entries.len(), 1, "近似项显式选用后带实际值");
        assert!(selected.entries.contains_key("tone.contrast"));
        let empty = project(&record, &[], false).unwrap();
        assert!(empty.entries.is_empty(), "空选不会隐式试全部");
    }

    #[test]
    fn explicit_empty_patch_produces_no_effects() {
        let base = lumicraft_core::EditDocument::baseline();
        let empty = AdjustmentPatch::v1(std::collections::BTreeMap::new());
        // 空 v1 信封在 validate 处被拒（不是一次有效操作），服务据此禁用应用。
        assert!(patch::validate(&empty).is_err());
        // 预检对含有效项的补丁给出摘要。
        let record = preset(None);
        let projected = project(&record, &[], true).unwrap();
        let outcome = crate::style_preflight::merge_effective(
            &base,
            &projected,
            &base,
            lumicraft_core::SourceKind::Ordinary,
            (100, 100),
        )
        .unwrap();
        assert_eq!(outcome.effects.len(), 1);
    }
}
