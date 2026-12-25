//! Read-only per-version sync previews and their confirmed write plans.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::Ordering;

use lumicraft_core::{
    AutoRegionKind, AutoSelectKind, ComponentGeometry, EditDocument, MaskComponent, RenderTarget,
    sync_masks::{AutomaticIntent, ComponentIntent, MaskIntent},
};
use serde::{Deserialize, Serialize};

use super::target_pick::{PickedCoverage, SelectionNeed, TargetPick};
use super::{
    EditorService, PreparedSyncTarget, SyncJob, SyncOutcome, SyncPrepareOutcome, SyncRequest,
    SyncSourceConfirmation, lock,
};
use crate::archive::StoredRangeObject;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncMaskChoice {
    photo_id: String,
    #[serde(default)]
    row_id: Option<usize>,
    #[serde(default)]
    picks: Vec<TargetPick>,
    source_mask_id: u32,
    #[serde(flatten)]
    action: MaskAction,
}

impl SyncMaskChoice {
    fn matches(&self, target: &super::SyncTarget) -> bool {
        self.photo_id == target.photo_id && self.row_id.is_none_or(|id| id == target.row_id)
    }

    fn same_mask(&self, other: &Self) -> bool {
        self.photo_id == other.photo_id
            && self.row_id == other.row_id
            && self.source_mask_id == other.source_mask_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum MaskAction {
    Default,
    Skip,
    Replace { target_mask_id: u32 },
    NewVersion,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncPreview {
    pub token: u64,
    pub rows: Vec<PreviewRow>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRow {
    row_id: usize,
    photo_id: String,
    variant_id: Option<String>,
    masks: Vec<MaskPreview>,
    /// V4-10/6：真实合并前后差异生成的逐项影响（新增/替换/复位/保留/不适用）。
    impact: Vec<super::impact::SyncImpactItem>,
    /// V4-10/7：目标人像条目的匹配、替换或首次应用范围暂存。
    portraits: Vec<super::portrait_plan::PortraitPreview>,
    new_version: bool,
    changed: bool,
    reason: Option<String>,
    before_png: Option<String>,
    after_png: Option<String>,
    selection_png: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct MaskPreview {
    source_mask_id: u32,
    name: String,
    action: &'static str,
    reason: Option<String>,
    replacements: Vec<Replacement>,
    can_create_version: bool,
    target_mask_id: Option<u32>,
    needs: Vec<SelectionNeed>,
    coverage_png: Option<String>,
    #[serde(skip)]
    adopted_mask_id: Option<u32>,
}

#[derive(Debug, Serialize)]
struct Replacement {
    id: u32,
    name: String,
}

#[derive(Debug)]
pub(crate) struct PendingSyncPreview {
    job: SyncJob,
    source: Option<SyncSourceConfirmation>,
    generation: Option<u64>,
    retry_of: Option<u64>,
}

#[derive(Debug)]
pub(super) enum FrozenSyncRow {
    Candidate(Box<SyncMaskCandidate>),
    Unavailable(SyncOutcome),
}

#[derive(Debug)]
pub(super) struct SyncMaskCandidate {
    pub(super) document: EditDocument,
    pub(super) objects: Vec<StoredRangeObject>,
    pub(super) new_version: bool,
    _leases: Vec<BudgetLease>,
    masks: Vec<MaskPreview>,
    pub(super) portraits: Vec<super::portrait_plan::PortraitPreview>,
}

impl SyncMaskCandidate {
    pub(super) fn no_changes(&self, target: &PreparedSyncTarget) -> Option<SyncOutcome> {
        let extent = target.session.source.effective_size;
        let before = target
            .before_document
            .clone()
            .normalized(extent)
            .content_key();
        if self.document.content_key() != before {
            return None;
        }
        if self.masks.iter().any(|mask| mask.action == "failed") {
            Some(SyncOutcome::Failed {
                reason: "sync.mask_recognition".into(),
            })
        } else if let Some(portrait) = self.portraits.iter().find(|item| item.action == "failed") {
            Some(SyncOutcome::Failed {
                reason: portrait
                    .reason
                    .clone()
                    .unwrap_or_else(|| "portrait.sync_failed".to_string()),
            })
        } else if self.masks.iter().any(|mask| mask.action == "skipped") {
            Some(SyncOutcome::Skipped {
                reason: "sync.mask_skipped",
            })
        } else if self
            .portraits
            .iter()
            .any(|item| item.action == "skipped" || item.action == "needs")
        {
            Some(SyncOutcome::Skipped {
                reason: "portrait.skipped",
            })
        } else {
            Some(SyncOutcome::Unchanged)
        }
    }
}

fn automatic_components(intent: &MaskIntent) -> Option<Vec<&AutomaticIntent>> {
    if intent.needs_refine || !intent.applicable() {
        return None;
    }
    intent
        .components
        .iter()
        .map(|component| match component {
            ComponentIntent::Automatic(auto) => Some(auto),
            ComponentIntent::Incompatible { .. } => None,
        })
        .collect()
}

fn target_components(
    mask: &lumicraft_core::ManualMask,
) -> impl Iterator<Item = &ComponentGeometry> {
    mask.components
        .iter()
        .filter(|component| component.enabled)
        .map(|component| &component.geometry)
}

fn compatible(mask: &lumicraft_core::ManualMask, components: &[&AutomaticIntent]) -> bool {
    mask.enabled
        && target_components(mask).count() == components.len()
        && target_components(mask)
            .zip(components)
            .all(|(geometry, intent)| {
                matches!(geometry, ComponentGeometry::Automatic { selection, rule_version, .. }
                if *selection == intent.selection && *rule_version == intent.rule_version)
            })
}

fn same_kind(mask: &lumicraft_core::ManualMask, components: &[&AutomaticIntent]) -> bool {
    mask.enabled
        && target_components(mask).any(|geometry| {
            matches!(geometry, ComponentGeometry::Automatic { selection, .. }
            if components.iter().any(|intent| intent.selection == *selection))
        })
}

fn auto_region(selection: AutoSelectKind) -> Option<AutoRegionKind> {
    match selection {
        AutoSelectKind::Subject | AutoSelectKind::Background => Some(AutoRegionKind::Subject),
        AutoSelectKind::Sky => Some(AutoRegionKind::Sky),
        _ => None,
    }
}

impl EditorService {
    /// Prepare a read-only preview using the exact target baselines from the confirmation dialog.
    ///
    /// # Errors
    /// The source changed, the selection is invalid, or another preview superseded this request.
    pub fn sync_preview(
        &self,
        request: &SyncRequest,
        choices: &[SyncMaskChoice],
    ) -> Result<SyncPreview, ServiceError> {
        let job = self.sync_job(request, false)?;
        self.check_sync_reference(&job, request.source_confirmation.as_ref())?;
        self.collect_sync_preview(job, request.source_confirmation.as_ref(), choices, None)
    }

    /// Preview only eligible unfinished rows against their current target versions.
    ///
    /// # Errors
    /// The batch is no longer retryable or a more recent preview replaced this one.
    pub fn sync_retry_preview(
        &self,
        id: u64,
        choices: &[SyncMaskChoice],
    ) -> Result<SyncPreview, ServiceError> {
        let (mut job, _, targets) = self.retry_baseline(id)?;
        let request = super::SyncPrecheckRequest {
            workspace_id: job.workspace_id.clone(),
            target_ids: targets
                .iter()
                .map(|target| target.photo_id.clone())
                .collect(),
        };
        let headers = self.sync_precheck(&request)?;
        let old_choices = std::mem::take(&mut job.mask_choices);
        let mut retained = Vec::new();
        job.targets = targets
            .into_iter()
            .zip(headers.rows)
            .map(|(mut target, header)| {
                if target.expected_sha256 != header.binding_sha256 {
                    return target;
                }
                let actual = if header.status == "noRecord" {
                    Some(super::SyncTargetExpectation::NoRecord)
                } else {
                    let id = target
                        .variant_id
                        .as_ref()
                        .or(header.current_variant_id.as_ref());
                    header
                        .variants
                        .iter()
                        .find(|entry| Some(&entry.variant_id) == id)
                        .map(|entry| super::SyncTargetExpectation::Exact {
                            variant_id: entry.variant_id.clone(),
                            revision: entry.revision,
                            revision_token: entry.revision_token.clone(),
                        })
                };
                if actual.is_none() || actual == target.expectation {
                    retained.extend(
                        old_choices
                            .iter()
                            .filter(|choice| choice.matches(&target))
                            .cloned(),
                    );
                } else if let Some(expectation) = actual {
                    target.variant_id = match &expectation {
                        super::SyncTargetExpectation::Exact { variant_id, .. } => {
                            Some(variant_id.clone())
                        }
                        super::SyncTargetExpectation::NoRecord => None,
                    };
                    target.expectation = Some(expectation);
                }
                target
            })
            .collect();
        // A previously excluded mask remains excluded after a new target revision.
        for choice in old_choices {
            if choice.action == MaskAction::Skip
                && job.targets.iter().any(|target| choice.matches(target))
                && !retained.iter().any(|item| item.same_mask(&choice))
            {
                retained.push(choice);
            }
        }
        for choice in choices {
            retained.retain(|item| !item.same_mask(choice));
            retained.push(choice.clone());
        }
        job.id = self.sync_seq.fetch_add(1, Ordering::SeqCst);
        job.frozen_rows = None;
        self.collect_sync_preview(job, None, &retained, Some(id))
    }

    fn collect_sync_preview(
        &self,
        mut job: SyncJob,
        source: Option<&SyncSourceConfirmation>,
        choices: &[SyncMaskChoice],
        retry_of: Option<u64>,
    ) -> Result<SyncPreview, ServiceError> {
        let mut slot = lock(&self.sync_preview)?;
        *slot = None;
        let intent = self.sync_preview_intent.fetch_add(1, Ordering::SeqCst);
        drop(slot);
        let models = self.lock_models()?.generation();
        let mut seen = BTreeSet::new();
        let mut choices = choices.to_vec();
        for choice in &mut choices {
            let mut matched = job.targets.iter().filter(|target| choice.matches(target));
            let target = matched
                .next()
                .ok_or(ServiceError::Fault("sync.mask_choice"))?;
            if !job.mask_intents.contains_key(&choice.source_mask_id)
                || matched.next().is_some()
                || !seen.insert((target.row_id, choice.source_mask_id))
            {
                return Err(ServiceError::Fault("sync.mask_choice"));
            }
            choice.row_id = Some(target.row_id);
        }
        let mut rows = Vec::with_capacity(job.targets.len());
        let mut frozen = BTreeMap::new();
        for target in &job.targets {
            if self.sync_preview_intent.load(Ordering::SeqCst) != intent + 1 {
                return Err(ServiceError::Stale("sync.preview"));
            }
            let (row, candidate) = self.preview_sync_row(&job, target, &choices);
            rows.push(row);
            frozen.insert(target.row_id, candidate);
        }
        if let Some(id) = retry_of {
            self.retry_baseline(id)?;
        } else {
            self.check_sync_reference(&job, source)?;
        }
        let generation = (!job.mask_intents.is_empty()).then_some(models);
        let mut slot = lock(&self.sync_preview)?;
        if self.sync_preview_intent.load(Ordering::SeqCst) != intent + 1
            || generation.is_some_and(|expected| {
                self.lock_models()
                    .map_or(true, |m| m.generation() != expected)
            })
        {
            return Err(ServiceError::Stale("sync.preview"));
        }
        job.frozen_rows = Some(std::sync::Arc::new(frozen));
        job.mask_choices = choices;
        let token = job.id;
        *slot = Some(PendingSyncPreview {
            job,
            source: source.cloned(),
            generation,
            retry_of,
        });
        Ok(SyncPreview { token, rows })
    }

    /// Admit the plan shown in the dialog after rechecking the source and model.
    ///
    /// # Errors
    /// The preview expired, ordinary writes could not settle, or another batch is running.
    pub fn sync_begin_preview(&self, token: u64) -> Result<SyncJob, ServiceError> {
        self.begin_switch()?;
        let result = (|| {
            let mut slot = lock(&self.sync_preview)?;
            if slot.as_ref().is_none_or(|preview| preview.job.id != token) {
                return Err(ServiceError::Stale("sync.preview"));
            }
            let pending = slot.take().ok_or(ServiceError::Stale("sync.preview"))?;
            drop(slot);
            self.drain_ordinary_writes()?;
            if let Some(generation) = pending.generation
                && self.lock_models()?.generation() != generation
            {
                return Err(ServiceError::Stale("sync.model_changed"));
            }
            if let Some(previous) = pending.retry_of {
                let (mut job, mut batch, _) = self.retry_baseline(previous)?;
                let retry_targets = pending.job.targets;
                for target in &mut job.targets {
                    if let Some(updated) =
                        retry_targets.iter().find(|row| row.row_id == target.row_id)
                    {
                        *target = updated.clone();
                        batch.items[target.row_id]
                            .variant_id
                            .clone_from(&updated.variant_id);
                    }
                }
                job.id = pending.job.id;
                job.frozen_rows = pending.job.frozen_rows;
                job.mask_choices
                    .retain(|choice| !retry_targets.iter().any(|target| choice.matches(target)));
                job.mask_choices.extend(pending.job.mask_choices);
                self.install_reviewed_retry(job.clone(), batch, retry_targets)?;
                Ok(job)
            } else {
                self.install_sync(pending.job, pending.source.as_ref())
            }
        })();
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    /// Release a cancelled confirmation's frozen coverage.
    pub fn sync_discard_preview(&self, token: u64) {
        if let Ok(mut slot) = self.sync_preview.lock()
            && slot.as_ref().is_some_and(|preview| preview.job.id == token)
        {
            *slot = None;
        }
    }

    fn preview_sync_row(
        &self,
        job: &SyncJob,
        target: &super::SyncTarget,
        choices: &[SyncMaskChoice],
    ) -> (PreviewRow, FrozenSyncRow) {
        let mut row = PreviewRow {
            row_id: target.row_id,
            photo_id: target.photo_id.clone(),
            variant_id: target.variant_id.clone(),
            masks: Vec::new(),
            impact: Vec::new(),
            portraits: Vec::new(),
            new_version: false,
            changed: false,
            reason: None,
            before_png: None,
            after_png: None,
            selection_png: None,
        };
        let result = (|| -> Result<_, ServiceError> {
            let prepared = match self.prepare_sync_target(job, target)? {
                SyncPrepareOutcome::Ready(prepared) => prepared,
                SyncPrepareOutcome::Unchanged => {
                    return Ok(FrozenSyncRow::Unavailable(SyncOutcome::Unchanged));
                }
                SyncPrepareOutcome::Skipped { reason } => {
                    row.reason = Some(reason.into());
                    return Ok(FrozenSyncRow::Unavailable(SyncOutcome::Skipped { reason }));
                }
            };
            row.impact.clone_from(&prepared.impact);
            let mut candidate = self.plan_sync_masks(&prepared, choices)?;
            let outcome = candidate.no_changes(&prepared);
            row.masks = std::mem::take(&mut candidate.masks);
            row.portraits = std::mem::take(&mut candidate.portraits);
            if row.masks.iter().any(|mask| !mask.needs.is_empty())
                || row.portraits.iter().any(|portrait| portrait.needs_person)
            {
                let (proxy, _lease) = self.sync_target_proxy(&prepared)?;
                row.selection_png = Some(encode_png(&lumicraft_io::Srgb8 {
                    width: proxy.width,
                    height: proxy.height,
                    rgba: proxy.rgba,
                    opaque: true,
                })?);
            }
            for report in &mut row.masks {
                if let Some(id) = report.adopted_mask_id {
                    report.coverage_png = Some(self.sync_mask_coverage(&prepared, &candidate, id)?);
                }
            }
            if choices.iter().any(|choice| {
                choice.matches(target)
                    && choice.action == MaskAction::NewVersion
                    && row.masks.iter().any(|mask| {
                        mask.source_mask_id == choice.source_mask_id && mask.action != "newVersion"
                    })
            }) {
                return Err(ServiceError::Fault("sync.copy_mask_unavailable"));
            }
            if let Some(outcome) = outcome {
                return Ok(FrozenSyncRow::Unavailable(outcome));
            }
            let target = RenderTarget::Fit {
                width: 240,
                height: 180,
            };
            let before = self.render_document_preview(
                &prepared.session,
                &prepared.before_document,
                prepared.expected.unwrap_or(1),
                target,
                &[],
                None,
                None,
            )?;
            let after = self.render_document_preview(
                &prepared.session,
                &candidate.document,
                prepared.revision,
                target,
                &candidate.objects,
                None,
                None,
            )?;
            row.before_png = Some(encode_png(&before)?);
            row.after_png = Some(encode_png(&after)?);
            row.changed = true;
            row.new_version = candidate.new_version && prepared.expected.is_some();
            Ok(FrozenSyncRow::Candidate(Box::new(candidate)))
        })();
        let frozen = result.unwrap_or_else(|error| {
            let reason = error.stable_code();
            row.reason = Some(reason.clone());
            FrozenSyncRow::Unavailable(SyncOutcome::Failed { reason })
        });
        (row, frozen)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "逐蒙版在同一处核对冲突、选择、容量并生成预览说明"
    )]
    pub(super) fn plan_sync_masks(
        &self,
        prepared: &PreparedSyncTarget,
        choices: &[SyncMaskChoice],
    ) -> Result<SyncMaskCandidate, ServiceError> {
        let mut document = prepared.document.clone();
        let baseline = document.manual_masks.clone().unwrap_or_default();
        let mut segment = baseline.clone();
        let mut masks = Vec::new();
        let mut objects = Vec::new();
        let mut leases = Vec::new();
        let mut new_version = false;
        let mut replaced = BTreeSet::new();
        for (&id, intent) in &prepared.job.mask_intents {
            let choice = choices
                .iter()
                .find(|choice| choice.matches(&prepared.target) && choice.source_mask_id == id);
            let action = choice
                .map(|item| item.action)
                .filter(|action| *action != MaskAction::Default);
            let picks = choice.map_or(&[][..], |item| item.picks.as_slice());
            let mut report = MaskPreview {
                source_mask_id: id,
                name: intent.name.clone(),
                action: "skipped",
                reason: None,
                replacements: Vec::new(),
                can_create_version: false,
                target_mask_id: None,
                needs: Vec::new(),
                coverage_png: None,
                adopted_mask_id: None,
            };
            if let Some(components) = automatic_components(intent) {
                report.replacements = baseline
                    .masks
                    .iter()
                    .filter(|mask| compatible(mask, &components))
                    .map(|mask| Replacement {
                        id: mask.id,
                        name: mask.name.clone(),
                    })
                    .collect();
                let conflict = baseline
                    .masks
                    .iter()
                    .any(|mask| same_kind(mask, &components));
                let can_rematch = components.iter().enumerate().all(|(index, intent)| {
                    auto_region(intent.selection).is_some()
                        || SelectionNeed::new(index, intent.selection).is_some()
                });
                if can_rematch
                    && action != Some(MaskAction::Skip)
                    && !matches!(action, Some(MaskAction::Replace { .. }))
                {
                    report.needs = components
                        .iter()
                        .enumerate()
                        .filter_map(|(index, intent)| SelectionNeed::new(index, intent.selection))
                        .collect();
                }
                let recognizable = can_rematch
                    && report
                        .needs
                        .iter()
                        .all(|need| picks.iter().any(|pick| pick.matches(need)));
                let at_capacity = segment.masks.len() >= lumicraft_core::MAX_MANUAL_MASKS;
                report.can_create_version =
                    can_rematch && !at_capacity && prepared.expected_token.is_some();
                match action {
                    Some(MaskAction::Skip) => report.reason = Some("sync.mask_excluded".into()),
                    Some(MaskAction::Replace { target_mask_id }) => {
                        let original = baseline.masks.iter().find(|mask| mask.id == target_mask_id);
                        if original.is_none_or(|mask| !compatible(mask, &components))
                            || !replaced.insert(target_mask_id)
                        {
                            return Err(ServiceError::Fault("sync.mask_replace_choice"));
                        }
                        let target = segment
                            .masks
                            .iter_mut()
                            .find(|mask| mask.id == target_mask_id)
                            .ok_or(ServiceError::Fault("sync.mask_replace_choice"))?;
                        for (component, intent) in target
                            .components
                            .iter_mut()
                            .filter(|c| c.enabled)
                            .zip(components)
                        {
                            component.blend = intent.blend;
                            component.inverted = intent.inverted;
                        }
                        target.params = intent.params.clone();
                        target.edge = intent.edge;
                        target.inverted = intent.inverted;
                        report.action = "replace";
                        report.target_mask_id = Some(target_mask_id);
                    }
                    None if conflict => report.reason = Some("sync.mask_conflict".into()),
                    _ if !recognizable => {
                        report.reason = Some("sync.mask_needs_target_selection".into());
                    }
                    _ if at_capacity => report.reason = Some("sync.mask_capacity".into()),
                    _ => {
                        let id = segment
                            .masks
                            .iter()
                            .map(|mask| mask.id)
                            .max()
                            .unwrap_or_default()
                            .checked_add(1)
                            .ok_or(ServiceError::Fault("sync.mask_capacity"))?;
                        match self.recognize_sync_mask(prepared, intent, &components, id, picks) {
                            Ok((mask, mut staged, mut reserved)) => {
                                segment.masks.push(mask);
                                if !report.needs.is_empty() {
                                    report.adopted_mask_id = Some(id);
                                }
                                objects.append(&mut staged);
                                leases.append(&mut reserved);
                                if matches!(action, Some(MaskAction::NewVersion)) {
                                    new_version = true;
                                    report.action = "newVersion";
                                } else {
                                    report.action = "add";
                                }
                            }
                            Err(error) => {
                                report.action = "failed";
                                report.reason = Some(error.stable_code());
                            }
                        }
                    }
                }
            } else {
                report.reason = Some(
                    if intent.needs_refine {
                        "sync.mask_needs_refine"
                    } else {
                        "sync.mask_mixed_components"
                    }
                    .into(),
                );
            }
            masks.push(report);
        }
        if segment != baseline {
            document.manual_masks = Some(segment);
            document.schema = document.effective_schema();
        }
        let portrait_outcome =
            self.plan_sync_portraits(prepared, &mut document, &prepared.job.portrait_choices);
        objects.extend(portrait_outcome.objects);
        leases.extend(portrait_outcome.leases);
        new_version |= portrait_outcome.new_version;
        let extent = prepared.session.source.effective_size;
        let document = document.normalized(extent);
        document.validate(extent, prepared.session.source.source_kind())?;
        Ok(SyncMaskCandidate {
            document,
            objects,
            new_version,
            _leases: leases,
            masks,
            portraits: portrait_outcome.previews,
        })
    }

    fn recognize_sync_mask(
        &self,
        prepared: &PreparedSyncTarget,
        intent: &MaskIntent,
        components: &[&AutomaticIntent],
        id: u32,
        picks: &[TargetPick],
    ) -> Result<
        (
            lumicraft_core::ManualMask,
            Vec<StoredRangeObject>,
            Vec<BudgetLease>,
        ),
        ServiceError,
    > {
        let mut geometries = Vec::new();
        let mut staged = Vec::new();
        let mut leases = Vec::new();
        for (index, intent) in components.iter().enumerate() {
            let (object, geometry, lease) =
                self.recognize_sync_component(prepared, intent, index, picks)?;
            staged.push(object);
            leases.push(lease);
            geometries.push(MaskComponent {
                id: u32::try_from(index + 1)
                    .map_err(|_| ServiceError::Fault("sync.mask_capacity"))?,
                enabled: true,
                blend: intent.blend,
                inverted: intent.inverted,
                geometry,
            });
        }
        Ok((
            lumicraft_core::ManualMask {
                id,
                name: intent.name.clone(),
                enabled: true,
                components: geometries,
                edge: intent.edge,
                inverted: intent.inverted,
                params: intent.params.clone(),
                refine: Vec::new(),
                boundary: None,
                protection: None,
            },
            staged,
            leases,
        ))
    }

    fn recognize_sync_component(
        &self,
        prepared: &PreparedSyncTarget,
        intent: &AutomaticIntent,
        index: usize,
        picks: &[TargetPick],
    ) -> Result<(StoredRangeObject, ComponentGeometry, BudgetLease), ServiceError> {
        let Some(kind) = auto_region(intent.selection) else {
            let need = SelectionNeed::new(index, intent.selection)
                .ok_or(ServiceError::Fault("sync.mask_needs_target_selection"))?;
            let pick = picks
                .iter()
                .find(|pick| pick.matches(&need))
                .ok_or(ServiceError::Fault("sync.mask_needs_target_selection"))?;
            let source = &prepared.session.source;
            let snapshot =
                lumicraft_io::snapshot_with_document(source, &prepared.document, prepared.revision);
            let key = crate::analysis::canonical_request(
                &source.identity.as_hex(),
                &snapshot.develop_key(),
                source.effective_size,
                "sync-selection",
            );
            let data = self.sync_target_pick(prepared, &key, &need, pick)?;
            return self.stage_sync_coverage(intent.selection, key, data);
        };
        let model = if kind == AutoRegionKind::Sky
            && self
                .auto_provider
                .lock()
                .map_or(true, |provider| provider.is_none())
        {
            Some(self.sky_resource()?)
        } else {
            None
        };
        let source = &prepared.session.source;
        let snapshot =
            lumicraft_io::snapshot_with_document(source, &prepared.document, prepared.revision);
        let version = model.as_ref().map_or_else(
            || crate::auto_mask::VisionAutoProvider::version(kind),
            |model| model.version.clone(),
        );
        let mut key = crate::analysis::canonical_request(
            &source.identity.as_hex(),
            &snapshot.develop_key(),
            source.effective_size,
            &version,
        );
        key.result_type = kind.result_type().to_string();
        let ticket = crate::analysis::AnalysisTicket {
            activation: 0,
            generation: 0,
            key: key.clone(),
        };
        let candidate = self.recognize_auto_work(
            &prepared.session,
            &snapshot,
            &ticket,
            &key,
            kind,
            model.as_deref(),
        )?;
        let weight = candidate.coverage.samples();
        if !weight.iter().any(|&value| value >= 0.5) {
            return Err(ServiceError::Fault("sync.mask_no_result"));
        }
        let samples: std::sync::Arc<[f32]> = if intent.selection == AutoSelectKind::Background {
            weight
                .iter()
                .map(|&value| lumicraft_core::background_weight(value, true))
                .collect()
        } else {
            weight.into()
        };
        self.stage_sync_coverage(
            intent.selection,
            key,
            PickedCoverage {
                rect: candidate.coverage.rect(),
                width: candidate.coverage.width(),
                height: candidate.coverage.height(),
                samples,
                person_id: String::new(),
            },
        )
    }

    fn stage_sync_coverage(
        &self,
        selection: AutoSelectKind,
        key: lumicraft_core::AnalysisRequestKey,
        data: PickedCoverage,
    ) -> Result<(StoredRangeObject, ComponentGeometry, BudgetLease), ServiceError> {
        let PickedCoverage {
            rect,
            width,
            height,
            samples,
            person_id,
        } = data;
        let lease = self.budget.try_acquire(
            BudgetKind::External,
            (samples.len() as u64).saturating_mul(4),
        )?;
        let mut reference = lumicraft_core::RangeObjectRef {
            object_id: crate::archive::new_id("auto-sync-"),
            kind: lumicraft_core::RangeKind::Auto(selection),
            schema: lumicraft_core::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: key.source_hex.clone(),
            source_size: key.source_size,
            rect,
            width,
            height,
            content_id: String::new(),
            geometry_interpretation: lumicraft_core::RANGE_GEOMETRY_VERSION,
            object_version: lumicraft_core::AUTO_REGION_RULE_VERSION,
        };
        let coverage = lumicraft_core::build_range_coverage(
            &reference,
            reference.width,
            reference.height,
            samples.clone(),
        )
        .map_err(|_| ServiceError::Fault("sync.mask_coverage"))?;
        coverage.content_id().clone_into(&mut reference.content_id);
        let geometry = ComponentGeometry::Automatic {
            object_id: reference.object_id.clone(),
            develop_prefix: key.develop_key,
            selection,
            person_id,
            rule: String::new(),
            rule_version: lumicraft_core::AUTO_REGION_RULE_VERSION,
        };
        Ok((StoredRangeObject { reference, samples }, geometry, lease))
    }

    fn sync_mask_coverage(
        &self,
        prepared: &PreparedSyncTarget,
        candidate: &SyncMaskCandidate,
        id: u32,
    ) -> Result<String, ServiceError> {
        let source = &prepared.session.source;
        let mut snapshot =
            lumicraft_io::snapshot_with_document(source, &candidate.document, prepared.revision);
        snapshot.sampled_repairs = None;
        if let Some(segment) = &mut snapshot.manual_masks {
            segment.masks.retain(|mask| mask.id == id);
        }
        let frame =
            self.preview_selected_coverage(&snapshot, source.effective_size, &candidate.objects)?;
        encode_png(&lumicraft_io::Srgb8 {
            width: frame.width,
            height: frame.height,
            rgba: frame.rgba,
            opaque: true,
        })
    }
}

fn encode_png(frame: &lumicraft_io::Srgb8) -> Result<String, ServiceError> {
    Ok(crate::preset::base64(&lumicraft_io::encode_png(frame)?))
}
