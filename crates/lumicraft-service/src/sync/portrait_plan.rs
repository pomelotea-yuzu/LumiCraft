//! V4-10/7 · 同步人像强度：目标条目确认、换位合照点选与首次应用的范围暂存（只读候选）。
//!
//! 补丁只携带强度；目标已有条目按现有冲突规则跳过、明确替换或另建版本。
//! 首次应用的皮肤范围对象保存在候选里，随同行事务落档；取消或未确认时不写入档库。

#![allow(
    clippy::cast_precision_loss,
    reason = "点选坐标按源像素换算，与覆盖求值精度一致"
)]

use lumicraft_core::{
    AUTO_REGION_RULE_VERSION, AutoSelectKind, CoverageMap, EditDocument, MAX_PORTRAIT_ENTRIES,
    PortraitEntry, PortraitPatch, PortraitSegment, RANGE_GEOMETRY_VERSION,
    RANGE_OBJECT_SCHEMA_VERSION, RangeKind, RangeObjectRef,
};
use serde::{Deserialize, Serialize};

use super::{EditorService, PreparedSyncTarget, SyncTarget};
use crate::archive::StoredRangeObject;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;

/// 逐目标确认的人物条目去向或首次应用的人物点选。
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitTargetChoice {
    pub photo_id: String,
    #[serde(default)]
    pub variant_id: Option<String>,
    pub source_entry_id: String,
    #[serde(flatten)]
    pub action: PortraitAction,
}

/// 目标去向：默认不自动匹配；可显式跳过、用已有条目、替换强度、另建版本或在目标图上点选人物新建条目。
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, Default)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum PortraitAction {
    #[default]
    Default,
    Skip,
    Existing {
        target_entry_id: String,
    },
    Replace {
        target_entry_id: String,
    },
    NewVersion {
        target_entry_id: String,
    },
    New {
        #[serde(default)]
        point: Option<[f32; 2]>,
    },
}

impl PortraitTargetChoice {
    pub(super) fn matches(&self, target: &SyncTarget, source_entry_id: &str) -> bool {
        self.photo_id == target.photo_id
            && self.source_entry_id == source_entry_id
            && self.variant_id == target.variant_id
    }
}

/// 来源人物条目与选中强度组的冻结计划。
#[derive(Debug, Clone)]
pub(super) struct PortraitSourcePlan {
    pub(super) source_entry_id: String,
    pub(super) name: String,
    pub(super) strengths: Vec<&'static str>,
    pub(super) patch: PortraitPatch,
    pub(super) blocked: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitTargetEntry {
    pub entry_id: String,
    pub person_object_id: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitPreview {
    pub source_entry_id: String,
    pub name: String,
    pub strengths: Vec<String>,
    pub action: &'static str,
    pub reason: Option<String>,
    pub target_entries: Vec<PortraitTargetEntry>,
    pub target_entry_id: Option<String>,
    pub new_entry: bool,
    pub needs_person: bool,
}

pub(super) struct PortraitPlanOutcome {
    pub(super) previews: Vec<PortraitPreview>,
    pub(super) objects: Vec<StoredRangeObject>,
    pub(super) leases: Vec<BudgetLease>,
    pub(super) new_version: bool,
}

/// 从来源确认文档解析选中的 `portrait.<entry_id>.<strength>` 键并捕获强度补丁。
pub(super) fn source_plans(
    document: &EditDocument,
    keys: &[String],
) -> Result<Vec<PortraitSourcePlan>, ServiceError> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    let segment = document
        .portrait
        .as_ref()
        .ok_or(ServiceError::Fault("sync.portrait_selection"))?;
    let mut picked: Vec<(usize, bool, bool, bool)> = Vec::new();
    for key in keys {
        let rest = key
            .strip_prefix("portrait.")
            .ok_or(ServiceError::Fault("sync.portrait_selection"))?;
        let (entry_id, strength) = rest
            .rsplit_once('.')
            .ok_or(ServiceError::Fault("sync.portrait_selection"))?;
        if entry_id.is_empty() || !matches!(strength, "texture" | "tone" | "light") {
            return Err(ServiceError::Fault("sync.portrait_selection"));
        }
        let index = segment
            .entries
            .iter()
            .position(|entry| entry.entry_id == entry_id)
            .ok_or(ServiceError::Fault("sync.portrait_selection"))?;
        let slot = if let Some(slot) = picked.iter_mut().find(|slot| slot.0 == index) {
            slot
        } else {
            picked.push((index, false, false, false));
            picked
                .last_mut()
                .ok_or(ServiceError::Fault("sync.portrait_selection"))?
        };
        match strength {
            "texture" => slot.1 = true,
            "tone" => slot.2 = true,
            _ => slot.3 = true,
        }
    }
    let mut plans = Vec::with_capacity(picked.len());
    for (index, texture, tone, light) in picked {
        let entry = &segment.entries[index];
        let patch = PortraitPatch::capture(entry, texture, tone, light);
        let mut strengths = Vec::new();
        if texture {
            strengths.push("texture");
        }
        if tone {
            strengths.push("tone");
        }
        if light {
            strengths.push("light");
        }
        let blocked = if !entry.enabled {
            Some("portrait.entry_disabled")
        } else if (texture && !entry.texture_enabled)
            || (tone && !entry.tone_enabled)
            || (light && !entry.light_enabled)
        {
            Some("portrait.group_disabled")
        } else {
            None
        };
        plans.push(PortraitSourcePlan {
            source_entry_id: entry.entry_id.clone(),
            name: format!("人物 {}", index + 1),
            strengths,
            patch,
            blocked,
        });
    }
    Ok(plans)
}

fn portrait_conflict(entry: &PortraitEntry, strengths: &[&str]) -> bool {
    strengths.iter().any(|strength| match *strength {
        "texture" => !entry.texture_enabled || !entry.texture.is_neutral(),
        "tone" => !entry.tone_enabled || !entry.tone.is_neutral(),
        "light" => !entry.light_enabled || !entry.light.is_neutral(),
        _ => false,
    })
}

fn target_entries(segment: &PortraitSegment) -> Vec<PortraitTargetEntry> {
    segment
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| PortraitTargetEntry {
            entry_id: entry.entry_id.clone(),
            person_object_id: entry.person_object_id.clone(),
            label: format!("人物 {}", index + 1),
        })
        .collect()
}

struct PortraitAccumulator {
    segment: PortraitSegment,
    objects: Vec<StoredRangeObject>,
    leases: Vec<BudgetLease>,
    changed: bool,
    new_version: bool,
}

impl EditorService {
    /// 为一行目标准备人像候选：已有条目的强度应用，或首次应用时在目标上点选人物并暂存皮肤范围。
    pub(super) fn plan_sync_portraits(
        &self,
        prepared: &PreparedSyncTarget,
        document: &mut EditDocument,
        choices: &[PortraitTargetChoice],
    ) -> PortraitPlanOutcome {
        let mut acc = PortraitAccumulator {
            segment: document.portrait.clone().unwrap_or_default(),
            objects: Vec::new(),
            leases: Vec::new(),
            changed: false,
            new_version: false,
        };
        let mut previews = Vec::new();
        for plan in &prepared.job.portrait_plans {
            let choice = choices
                .iter()
                .find(|choice| choice.matches(&prepared.target, &plan.source_entry_id));
            let action =
                choice.map_or_else(PortraitAction::default, |choice| choice.action.clone());
            let mut report = PortraitPreview {
                source_entry_id: plan.source_entry_id.clone(),
                name: plan.name.clone(),
                strengths: plan.strengths.iter().map(|s| (*s).to_string()).collect(),
                action: "skipped",
                reason: None,
                target_entries: target_entries(&acc.segment),
                target_entry_id: None,
                new_entry: false,
                needs_person: false,
            };
            if let Some(reason) = plan.blocked {
                report.reason = Some(reason.to_string());
                previews.push(report);
                continue;
            }
            match action {
                PortraitAction::Skip => {
                    report.reason = Some("portrait.excluded".to_string());
                }
                PortraitAction::Default => {
                    report.action = "needs";
                    if acc.segment.entries.is_empty() {
                        report.reason = Some("portrait.needs_person_selection".to_string());
                        report.needs_person = true;
                    } else {
                        report.reason = Some("portrait.needs_target_entry".to_string());
                    }
                }
                PortraitAction::Existing { .. }
                | PortraitAction::Replace { .. }
                | PortraitAction::NewVersion { .. } => {
                    self.apply_existing_portrait(&mut acc, plan, &action, &mut report);
                }
                PortraitAction::New { point } => {
                    self.stage_new_portrait(prepared, plan, point, &mut acc, &mut report);
                }
            }
            previews.push(report);
        }
        if acc.changed {
            *document = document.clone().with_portrait(Some(acc.segment));
        }
        PortraitPlanOutcome {
            previews,
            objects: acc.objects,
            leases: acc.leases,
            new_version: acc.new_version,
        }
    }

    fn apply_existing_portrait(
        &self,
        acc: &mut PortraitAccumulator,
        plan: &PortraitSourcePlan,
        action: &PortraitAction,
        report: &mut PortraitPreview,
    ) {
        let (PortraitAction::Existing { target_entry_id }
        | PortraitAction::Replace { target_entry_id }
        | PortraitAction::NewVersion { target_entry_id }) = action
        else {
            return;
        };
        let explicit_replace = matches!(action, PortraitAction::Replace { .. });
        let make_version = matches!(action, PortraitAction::NewVersion { .. });
        let Some(entry) = acc.segment.find(target_entry_id) else {
            report.action = "failed";
            report.reason = Some("portrait.entry_missing".to_string());
            return;
        };
        if !entry.enabled {
            report.reason = Some("portrait.entry_disabled".to_string());
            return;
        }
        let conflict = portrait_conflict(entry, &plan.strengths);
        if conflict && !explicit_replace && !make_version {
            report.reason = Some("portrait.conflict".to_string());
            return;
        }
        match self.apply_portrait_patch_to(&acc.segment, target_entry_id, &plan.patch) {
            Ok(next) => {
                acc.segment = next;
                acc.changed = true;
                acc.new_version |= make_version;
                report.action = if make_version {
                    "newVersion"
                } else if conflict {
                    "replace"
                } else {
                    "add"
                };
                report.target_entry_id = Some(target_entry_id.clone());
            }
            Err(error) => {
                report.action = "failed";
                report.reason = Some(error.stable_code());
            }
        }
    }

    fn stage_new_portrait(
        &self,
        prepared: &PreparedSyncTarget,
        plan: &PortraitSourcePlan,
        point: Option<[f32; 2]>,
        acc: &mut PortraitAccumulator,
        report: &mut PortraitPreview,
    ) {
        if acc.segment.entries.len() >= MAX_PORTRAIT_ENTRIES {
            report.action = "failed";
            report.reason = Some("portrait.capacity".to_string());
            return;
        }
        let Some(point) = point else {
            report.action = "needs";
            report.reason = Some("portrait.needs_person_selection".to_string());
            report.needs_person = true;
            return;
        };
        if point.iter().any(|value| !(0.0..1.0).contains(value)) {
            report.action = "failed";
            report.reason = Some("portrait.pick_invalid".to_string());
            return;
        }
        match self.stage_portrait_entry(prepared, &plan.patch, point) {
            Ok((entry, object, lease)) => {
                let entry_id = entry.entry_id.clone();
                acc.segment.entries.push(entry);
                acc.objects.push(object);
                acc.leases.push(lease);
                acc.changed = true;
                report.action = "add";
                report.target_entry_id = Some(entry_id);
                report.new_entry = true;
            }
            Err(error) => {
                report.action = "failed";
                report.reason = Some(error.stable_code());
            }
        }
    }

    fn stage_portrait_entry(
        &self,
        prepared: &PreparedSyncTarget,
        patch: &PortraitPatch,
        point: [f32; 2],
    ) -> Result<(PortraitEntry, StoredRangeObject, BudgetLease), ServiceError> {
        let source = &prepared.session.source;
        let snapshot =
            lumicraft_io::snapshot_with_document(source, &prepared.document, prepared.revision);
        let key = crate::analysis::canonical_request(
            &source.identity.as_hex(),
            &snapshot.develop_key(),
            source.effective_size,
            "sync-selection",
        );
        let (proxy, proxy_lease) = self.sync_target_proxy(prepared)?;
        let (sw, sh) = key.source_size;
        let (px, py) = (point[0] * sw as f32, point[1] * sh as f32);
        let mut selected: Option<CoverageMap> = None;
        for candidate in crate::person::segment(self, &proxy)? {
            let rect = crate::person::map_rect(
                candidate.rect,
                (candidate.width, candidate.height),
                key.source_size,
            );
            let Ok(map) = CoverageMap::new(
                key.clone(),
                candidate.width,
                candidate.height,
                rect,
                candidate.samples.into(),
            ) else {
                continue;
            };
            if map.weight_at(px, py) >= 0.5 {
                if selected.is_some() {
                    return Err(ServiceError::Fault("sync.mask_pick_ambiguous"));
                }
                selected = Some(map);
            }
        }
        let person = selected.ok_or(ServiceError::Fault("sync.mask_pick_background"))?;
        let raw = self.analyze_skin_proxy(&proxy, &person)?;
        drop(proxy_lease);
        let rect = crate::person::map_rect(raw.rect, (proxy.width, proxy.height), key.source_size);
        if rect.x0 >= rect.x1 || rect.y0 >= rect.y1 {
            return Err(ServiceError::Fault("portrait.range_empty"));
        }
        let samples: std::sync::Arc<[f32]> = raw.samples.into();
        let lease = self.budget.try_acquire(
            BudgetKind::External,
            (samples.len() as u64).saturating_mul(4),
        )?;
        let mut reference = RangeObjectRef {
            object_id: crate::archive::new_id("auto-skin-sync-"),
            kind: RangeKind::Auto(AutoSelectKind::Skin),
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: key.source_hex.clone(),
            source_size: key.source_size,
            rect,
            width: raw.width,
            height: raw.height,
            content_id: String::new(),
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: AUTO_REGION_RULE_VERSION,
        };
        let coverage = lumicraft_core::build_range_coverage(
            &reference,
            raw.width,
            raw.height,
            samples.clone(),
        )
        .map_err(|_| ServiceError::Fault("portrait.coverage"))?;
        coverage.content_id().clone_into(&mut reference.content_id);
        let mut entry = PortraitEntry::new(
            crate::archive::new_id("portrait-"),
            format!("person-sync-{}", person.content_id()),
        );
        entry.skin_object_id = Some(reference.object_id.clone());
        patch.apply_to(&mut entry);
        Ok((entry, StoredRangeObject { reference, samples }, lease))
    }
}
