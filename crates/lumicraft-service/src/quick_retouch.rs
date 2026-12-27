//! V4-17/8 · 快速精修：一次手势写入实际逐项值与勾选的逐人祛瑕。
//!
//! 总强度、逐项纳入、固定候选与保留原值由界面草稿计算；服务按条目复核范围、
//! 停用组与全尺寸祛瑕足迹，参数与修复归属在同一手势事务提交，无有效变更不记历史。
//! 同一激活下按请求身份幂等，丢回执重试或切人迟到不会重复确认。

use std::collections::VecDeque;
use std::sync::Mutex;

use lumicraft_core::{RepairEntry, SampledRepairSegment};
use serde::{Deserialize, Serialize};

use crate::blemish_repair::BlemishRepairRequest;
use crate::{CommitOutcome, EditPatch, EditorService, ServiceError};

pub(crate) const MAX_QUICK_SETTLEMENTS: usize = 16;

/// 快速精修采用请求：实际逐项值与勾选的祛瑕候选。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuickRetouchRequest {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub entry_id: String,
    pub smooth: f32,
    pub reduce_red: f32,
    pub under_eye: f32,
    pub shine: f32,
    #[serde(default)]
    pub blemishes: Vec<BlemishRepairRequest>,
}

/// 快速精修采用回执：落成修订、变更标记与采用的修复 ID。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QuickRetouchWire {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub entry_id: String,
    pub changed: bool,
    pub repair_ids: Vec<u32>,
    pub donor_cover_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickRetouchSettlement {
    pub wire: QuickRetouchWire,
    pub activation: u64,
}

#[derive(Debug, Default)]
pub(crate) struct QuickRetouchLog {
    entries: VecDeque<QuickRetouchSettlement>,
}

impl QuickRetouchLog {
    fn find(&self, request_id: &str, activation: u64) -> Option<QuickRetouchWire> {
        self.entries
            .iter()
            .rev()
            .find(|entry| entry.activation == activation && entry.wire.request_id == request_id)
            .map(|entry| entry.wire.clone())
    }

    fn push(&mut self, wire: QuickRetouchWire, activation: u64) {
        self.entries.retain(|entry| {
            !(entry.activation == activation && entry.wire.request_id == wire.request_id)
        });
        self.entries
            .push_back(QuickRetouchSettlement { wire, activation });
        while self.entries.len() > MAX_QUICK_SETTLEMENTS {
            self.entries.pop_front();
        }
    }
}

fn outcome_parts(outcome: &CommitOutcome) -> (u64, bool) {
    (outcome.revision(), outcome.changed())
}

impl EditorService {
    /// V4-17/8：按原请求身份查回已接纳的快速精修结算。
    #[must_use]
    pub fn query_quick_retouch(
        &self,
        request_id: &str,
        activation: Option<u64>,
    ) -> Option<QuickRetouchWire> {
        let active = self.activation_id();
        if activation.unwrap_or(active) != active {
            return None;
        }
        let log = self.quick_retouch_log.lock().ok()?;
        log.find(request_id, active)
    }

    /// V4-17/8：一次手势采用快速精修：实际逐项值 + 勾选的逐人祛瑕。
    ///
    /// 停用组保持原值；缺范围或足迹越界拒绝；无有效变更不记历史；同一请求幂等。
    ///
    /// # Errors
    ///
    /// 激活/基线不符、参数越界、条目/范围缺失、祛瑕足迹无效、归属冲突或提交失败。
    #[allow(
        clippy::too_many_lines,
        reason = "快速精修需在同一处复核停用组、逐人祛瑕足迹与一次手势提交"
    )]
    pub fn apply_quick_retouch(
        &self,
        req: &QuickRetouchRequest,
    ) -> Result<QuickRetouchWire, ServiceError> {
        if req.request_id.is_empty() {
            return Err(ServiceError::Fault("quick.request_id"));
        }
        let active = self.activation_id();
        if active != req.activation {
            return Err(ServiceError::Stale("quick.activation"));
        }
        if let Ok(log) = self.quick_retouch_log.lock()
            && let Some(wire) = log.find(&req.request_id, req.activation)
        {
            return Ok(wire);
        }
        for value in [req.smooth, req.reduce_red, req.under_eye, req.shine] {
            if !value.is_finite() || !(0.0..=1.0).contains(&value) {
                return Err(ServiceError::Fault("quick.range"));
            }
        }
        let (session, doc, revision) = {
            let state = crate::lock(&self.state)?;
            let session =
                std::sync::Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.revision() != req.revision
                || ledger.is_frozen()
                || ledger.gesture_owned()
                || ledger.has_draft()
            {
                return Err(ServiceError::Stale("quick.revision"));
            }
            (session, ledger.confirmed().clone(), ledger.revision())
        };
        let source_hex = session.source.identity.as_hex();
        let source_size = session.source.effective_size;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let entry = doc
            .portrait
            .as_ref()
            .and_then(|segment| segment.find(&req.entry_id))
            .cloned()
            .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
        if entry.skin_object_id.is_none() {
            return Err(ServiceError::Fault("portrait.range_missing"));
        }
        let covers = Self::load_effective_covers(
            &doc,
            &req.entry_id,
            "skin",
            &archive,
            &source_hex,
            source_size,
        )?;
        let mut portrait = doc.portrait.clone().unwrap_or_default();
        let mut repair_ids = Vec::new();
        let mut donor_cover_ids = Vec::new();
        let mut segment = doc
            .sampled_repairs
            .clone()
            .unwrap_or_else(SampledRepairSegment::default);
        if !req.blemishes.is_empty() {
            for blemish in &req.blemishes {
                let preview = self.preview_blemish_repair(&req.entry_id, blemish)?;
                if !preview.valid {
                    return Err(ServiceError::Fault(match preview.reason.as_str() {
                        "target_outside" => "blemish.target_outside",
                        "donor_outside" => "blemish.donor_outside",
                        _ => "blemish.source_outside",
                    }));
                }
                for other in &portrait.entries {
                    if other.entry_id != req.entry_id
                        && other.blemish_repair_ids.contains(&preview.repair_id)
                    {
                        return Err(ServiceError::Fault("blemish.owner_conflict"));
                    }
                }
                let donor_cover_id =
                    self.build_donor_cover(&doc, &source_hex, source_size, revision, &covers)?;
                let mode = if blemish.source_anchor.is_some() {
                    lumicraft_core::SourceMode::Manual
                } else {
                    lumicraft_core::SourceMode::Auto
                };
                let item = Self::build_blemish_item(
                    &preview,
                    &donor_cover_id,
                    &entry.person_object_id,
                    mode,
                    blemish.strength,
                );
                if let Some(existing) = segment.items.iter_mut().find(|entry| entry.id() == item.id)
                {
                    *existing = RepairEntry::Sampled(item);
                } else {
                    segment.items.push(RepairEntry::Sampled(item));
                }
                repair_ids.push(preview.repair_id);
                donor_cover_ids.push(donor_cover_id);
            }
        }
        let target = portrait
            .find_mut(&req.entry_id)
            .ok_or(ServiceError::Fault("portrait.entry_missing"))?;
        if entry.texture_enabled {
            target.texture.smooth = req.smooth;
        }
        if entry.tone_enabled {
            target.tone.reduce_red = req.reduce_red;
        }
        if entry.light_enabled {
            target.light.under_eye = req.under_eye;
            target.light.shine = req.shine;
        }
        for id in &repair_ids {
            if !target.blemish_repair_ids.contains(id) {
                target.blemish_repair_ids.push(*id);
            }
        }
        let patches: Vec<EditPatch> = if repair_ids.is_empty() {
            vec![EditPatch::Portrait(Some(portrait))]
        } else {
            vec![
                EditPatch::SampledRepairs(Some(segment)),
                EditPatch::Portrait(Some(portrait)),
            ]
        };
        let token = self.begin_gesture()?;
        self.draft_apply(token, &patches)?;
        let outcome = self.draft_commit(token)?;
        let (revision_now, changed) = outcome_parts(&outcome);
        let wire = QuickRetouchWire {
            request_id: req.request_id.clone(),
            activation: req.activation,
            revision: revision_now,
            entry_id: req.entry_id.clone(),
            changed,
            repair_ids,
            donor_cover_ids,
        };
        if let Ok(mut log) = self.quick_retouch_log.lock() {
            log.push(wire.clone(), req.activation);
        }
        Ok(wire)
    }
}

/// 供桌面壳状态字段使用（有界结算日志）。
pub(crate) fn new_quick_retouch_log() -> Mutex<QuickRetouchLog> {
    Mutex::new(QuickRetouchLog::default())
}
