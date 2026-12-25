//! Read-only per-version sync previews and their confirmed write plans.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use lumicraft_core::{
    AutoRegionKind, AutoSelectKind, ComponentGeometry, EditDocument, MaskComponent, RenderTarget,
    sync_masks::{AutomaticIntent, ComponentIntent, MaskIntent},
};
use serde::{Deserialize, Serialize};

use super::target_pick::{PickedCoverage, SelectionNeed, TargetPick};
use super::{
    EditorService, PreparedSyncTarget, SyncAdmissionPhase, SyncConfirmReceipt, SyncJob,
    SyncOutcome, SyncPrepareOutcome, SyncRequest, SyncSourceConfirmation, SyncTarget, lock,
};
use crate::archive::StoredRangeObject;
use crate::budget::{BudgetKind, BudgetLease};
use crate::error::ServiceError;

/// 前后帧只在当前行及其邻近窗口内短期保留；候选与匹配范围另由逐行状态持有。
const SYNC_FRAME_CACHE_ROWS: usize = 3;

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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRow {
    pub row_id: usize,
    pub photo_id: String,
    pub variant_id: Option<String>,
    masks: Vec<MaskPreview>,
    /// V4-10/6：真实合并前后差异生成的逐项影响（新增/替换/复位/保留/不适用）。
    impact: Vec<super::impact::SyncImpactItem>,
    /// V4-10/7：目标人像条目的匹配、替换或首次应用范围暂存。
    portraits: Vec<super::portrait_plan::PortraitPreview>,
    /// V4-10/8：`pending` 仅表示元数据行已列出、逐行候选尚未准备；`ready` 表示候选已核对。
    state: &'static str,
    new_version: bool,
    changed: bool,
    reason: Option<String>,
    before_png: Option<String>,
    after_png: Option<String>,
    selection_png: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFrameRow {
    pub row_id: usize,
    pub before_png: Option<String>,
    pub after_png: Option<String>,
    pub reason: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncFrames {
    pub token: u64,
    pub rows: Vec<SyncFrameRow>,
    pub cached_rows: Vec<usize>,
}

#[derive(Debug, Clone, Serialize)]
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

#[derive(Debug, Clone, Serialize)]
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
    incremental: Option<IncrementalPreview>,
}

impl PendingSyncPreview {
    pub(crate) fn token(&self) -> u64 {
        self.job.id
    }
}

#[derive(Debug)]
struct IncrementalPreview {
    intent: u64,
    rows: BTreeMap<usize, IncrementalRow>,
    frames: BTreeMap<usize, CachedFrames>,
    frame_order: Vec<usize>,
}

#[derive(Debug)]
enum IncrementalRow {
    Ready {
        row: PreviewRow,
        candidate: Box<SyncMaskCandidate>,
        frames: Box<RowFrameSource>,
    },
    Unavailable {
        row: PreviewRow,
        outcome: SyncOutcome,
    },
}

#[derive(Debug)]
struct RowFrameSource {
    session: Arc<crate::Session>,
    before_document: EditDocument,
    expected: Option<u64>,
    revision: u64,
}

#[derive(Debug)]
struct CachedFrames {
    before_png: String,
    after_png: String,
    _lease: BudgetLease,
}

enum PreparedRowOutcome {
    Ready {
        row: PreviewRow,
        candidate: Box<SyncMaskCandidate>,
        frames: Box<RowFrameSource>,
    },
    Unavailable {
        row: PreviewRow,
        outcome: SyncOutcome,
    },
}

enum PreparedRowData {
    Ready {
        candidate: Box<SyncMaskCandidate>,
        frames: Box<RowFrameSource>,
    },
    Unavailable {
        outcome: SyncOutcome,
    },
}

enum ConfirmStart {
    Pending(Box<PendingSyncPreview>),
    Repeat(SyncConfirmReceipt),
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

fn validate_sync_choices(
    job: &SyncJob,
    choices: &[SyncMaskChoice],
) -> Result<Vec<SyncMaskChoice>, ServiceError> {
    let mut seen = BTreeSet::new();
    let mut validated = choices.to_vec();
    for choice in &mut validated {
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
    Ok(validated)
}

fn pending_preview_row(target: &SyncTarget) -> PreviewRow {
    PreviewRow {
        row_id: target.row_id,
        photo_id: target.photo_id.clone(),
        variant_id: target.variant_id.clone(),
        masks: Vec::new(),
        impact: Vec::new(),
        portraits: Vec::new(),
        state: "pending",
        new_version: false,
        changed: false,
        reason: None,
        before_png: None,
        after_png: None,
        selection_png: None,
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

    /// V4-10/8：先只列出逐目标元数据行，再按需准备单行候选与前后帧。
    ///
    /// # Errors
    /// 来源已变化、选择无效或另一预览取代了本会话。
    pub fn sync_preview_open(
        &self,
        request: &SyncRequest,
        choices: &[SyncMaskChoice],
    ) -> Result<SyncPreview, ServiceError> {
        let mut job = self.sync_job(request, false)?;
        self.check_sync_reference(&job, request.source_confirmation.as_ref())?;
        job.mask_choices = validate_sync_choices(&job, choices)?;
        let token = job.id;
        let rows = job.targets.iter().map(pending_preview_row).collect();
        self.open_incremental_preview(job, request.source_confirmation.as_ref())?;
        Ok(SyncPreview { token, rows })
    }

    fn open_incremental_preview(
        &self,
        mut job: SyncJob,
        source: Option<&SyncSourceConfirmation>,
    ) -> Result<(), ServiceError> {
        let mut slot = lock(&self.sync_preview)?;
        *slot = None;
        let intent = self.sync_preview_intent.fetch_add(1, Ordering::SeqCst);
        drop(slot);
        self.supersede_sync_previews();
        let models = self.lock_models()?.generation();
        let generation = (!job.mask_intents.is_empty()).then_some(models);
        let token = job.id;
        job.frozen_rows = None;
        let mut slot = lock(&self.sync_preview)?;
        if self.sync_preview_intent.load(Ordering::SeqCst) != intent + 1
            || generation.is_some_and(|expected| {
                self.lock_models()
                    .map_or(true, |m| m.generation() != expected)
            })
        {
            return Err(ServiceError::Stale("sync.preview"));
        }
        *slot = Some(PendingSyncPreview {
            job,
            source: source.cloned(),
            generation,
            retry_of: None,
            incremental: Some(IncrementalPreview {
                intent,
                rows: BTreeMap::new(),
                frames: BTreeMap::new(),
                frame_order: Vec::new(),
            }),
        });
        drop(slot);
        self.register_sync_preview_admission(token);
        Ok(())
    }

    /// 准备单行候选：保留候选编辑文档、匹配对象与预算租约，不生成前后帧。
    /// 上次准备失败的行可再次调用以重试；已就绪的行直接返回旧结果。
    ///
    /// # Errors
    /// 预览会话已过期或行标识不属于本批次。
    pub fn sync_preview_row(&self, token: u64, row_id: usize) -> Result<PreviewRow, ServiceError> {
        let models = self.lock_models()?.generation();
        let (job, target, choices) = {
            let mut slot = lock(&self.sync_preview)?;
            let pending = slot
                .as_mut()
                .filter(|preview| preview.job.id == token)
                .ok_or(ServiceError::Stale("sync.preview"))?;
            let generation = pending.generation;
            let incremental = pending
                .incremental
                .as_mut()
                .ok_or(ServiceError::Fault("sync.preview_mode"))?;
            if self.sync_preview_intent.load(Ordering::SeqCst) != incremental.intent + 1
                || generation.is_some_and(|expected| expected != models)
            {
                return Err(ServiceError::Stale("sync.preview"));
            }
            let target = pending
                .job
                .targets
                .iter()
                .find(|target| target.row_id == row_id)
                .cloned()
                .ok_or(ServiceError::Fault("sync.preview_row"))?;
            if let Some(existing) = incremental.rows.get(&row_id) {
                match existing {
                    IncrementalRow::Ready { row, .. } => return Ok(row.clone()),
                    IncrementalRow::Unavailable { row, outcome }
                        if !matches!(outcome, SyncOutcome::Failed { .. }) =>
                    {
                        return Ok(row.clone());
                    }
                    IncrementalRow::Unavailable { .. } => {
                        incremental.rows.remove(&row_id);
                    }
                }
            }
            (
                pending.job.clone(),
                target,
                pending.job.mask_choices.clone(),
            )
        };
        let outcome = self.prepare_preview_row(&job, &target, &choices);
        let row = match &outcome {
            PreparedRowOutcome::Ready { row, .. } | PreparedRowOutcome::Unavailable { row, .. } => {
                row.clone()
            }
        };
        let mut slot = lock(&self.sync_preview)?;
        let pending = slot
            .as_mut()
            .filter(|preview| preview.job.id == token)
            .ok_or(ServiceError::Stale("sync.preview"))?;
        let generation = pending.generation;
        let incremental = pending
            .incremental
            .as_mut()
            .ok_or(ServiceError::Stale("sync.preview"))?;
        if self.sync_preview_intent.load(Ordering::SeqCst) != incremental.intent + 1
            || generation.is_some_and(|expected| expected != models)
        {
            return Err(ServiceError::Stale("sync.preview"));
        }
        let stored = match outcome {
            PreparedRowOutcome::Ready {
                row,
                candidate,
                frames,
            } => IncrementalRow::Ready {
                row,
                candidate,
                frames,
            },
            PreparedRowOutcome::Unavailable { row, outcome } => {
                IncrementalRow::Unavailable { row, outcome }
            }
        };
        incremental.rows.insert(row_id, stored);
        Ok(row)
    }

    /// 为当前及邻近行按需生成前后帧；旧帧按最近使用窗口回收，候选租约不随之释放。
    ///
    /// # Errors
    /// 预览会话已过期、行尚未准备或行标识不存在。
    #[allow(
        clippy::too_many_lines,
        reason = "按需备图集中处理锁外渲染与锁内租约回收，分开会拆散租约边界"
    )]
    pub fn sync_preview_frames(
        &self,
        token: u64,
        row_ids: &[usize],
    ) -> Result<SyncFrames, ServiceError> {
        struct RenderJob {
            row_id: usize,
            frames: RowFrameSource,
            document: EditDocument,
            objects: Vec<StoredRangeObject>,
        }
        enum Requested {
            Immediate(SyncFrameRow),
            Render(Box<RenderJob>),
        }
        let models = self.lock_models()?.generation();
        let mut requested = Vec::new();
        {
            let mut slot = lock(&self.sync_preview)?;
            let pending = slot
                .as_mut()
                .filter(|preview| preview.job.id == token)
                .ok_or(ServiceError::Stale("sync.preview"))?;
            let generation = pending.generation;
            let incremental = pending
                .incremental
                .as_mut()
                .ok_or(ServiceError::Fault("sync.preview_mode"))?;
            if self.sync_preview_intent.load(Ordering::SeqCst) != incremental.intent + 1
                || generation.is_some_and(|expected| expected != models)
            {
                return Err(ServiceError::Stale("sync.preview"));
            }
            let mut seen = BTreeSet::new();
            for &row_id in row_ids {
                if !seen.insert(row_id) {
                    continue;
                }
                if let Some(cached) = incremental.frames.get(&row_id) {
                    incremental.frame_order.retain(|id| *id != row_id);
                    incremental.frame_order.push(row_id);
                    requested.push(Requested::Immediate(SyncFrameRow {
                        row_id,
                        before_png: Some(cached.before_png.clone()),
                        after_png: Some(cached.after_png.clone()),
                        reason: None,
                    }));
                    continue;
                }
                match incremental.rows.get(&row_id) {
                    Some(IncrementalRow::Ready {
                        candidate, frames, ..
                    }) => requested.push(Requested::Render(Box::new(RenderJob {
                        row_id,
                        frames: RowFrameSource {
                            session: Arc::clone(&frames.session),
                            before_document: frames.before_document.clone(),
                            expected: frames.expected,
                            revision: frames.revision,
                        },
                        document: candidate.document.clone(),
                        objects: candidate.objects.clone(),
                    }))),
                    Some(IncrementalRow::Unavailable { row, .. }) => {
                        requested.push(Requested::Immediate(SyncFrameRow {
                            row_id,
                            before_png: None,
                            after_png: None,
                            reason: row.reason.clone(),
                        }));
                    }
                    None => return Err(ServiceError::Fault("sync.preview_row")),
                }
            }
        }
        let rendered: Vec<SyncFrameRow> = requested
            .into_iter()
            .map(|item| match item {
                Requested::Immediate(row) => row,
                Requested::Render(job) => {
                    match self.render_sync_row_frames(&job.frames, &job.document, &job.objects) {
                        Ok((before, after)) => SyncFrameRow {
                            row_id: job.row_id,
                            before_png: Some(before),
                            after_png: Some(after),
                            reason: None,
                        },
                        Err(error) => SyncFrameRow {
                            row_id: job.row_id,
                            before_png: None,
                            after_png: None,
                            reason: Some(error.stable_code()),
                        },
                    }
                }
            })
            .collect();
        let mut slot = lock(&self.sync_preview)?;
        let pending = slot
            .as_mut()
            .filter(|preview| preview.job.id == token)
            .ok_or(ServiceError::Stale("sync.preview"))?;
        let generation = pending.generation;
        let incremental = pending
            .incremental
            .as_mut()
            .ok_or(ServiceError::Stale("sync.preview"))?;
        if self.sync_preview_intent.load(Ordering::SeqCst) != incremental.intent + 1
            || generation.is_some_and(|expected| expected != models)
        {
            return Err(ServiceError::Stale("sync.preview"));
        }
        let mut rows = Vec::with_capacity(rendered.len());
        for mut row in rendered {
            if let (Some(before), Some(after)) = (row.before_png.take(), row.after_png.take()) {
                let bytes =
                    u64::try_from(before.len().saturating_add(after.len())).unwrap_or(u64::MAX);
                match self.budget.try_acquire(BudgetKind::Encode, bytes) {
                    Ok(lease) => {
                        incremental.frames.insert(
                            row.row_id,
                            CachedFrames {
                                before_png: before,
                                after_png: after,
                                _lease: lease,
                            },
                        );
                        incremental.frame_order.retain(|id| *id != row.row_id);
                        incremental.frame_order.push(row.row_id);
                        while incremental.frames.len() > SYNC_FRAME_CACHE_ROWS {
                            let Some(oldest) = incremental.frame_order.first().copied() else {
                                break;
                            };
                            incremental.frame_order.remove(0);
                            incremental.frames.remove(&oldest);
                        }
                        if let Some(cached) = incremental.frames.get(&row.row_id) {
                            row.before_png = Some(cached.before_png.clone());
                            row.after_png = Some(cached.after_png.clone());
                        }
                    }
                    Err(error) => row.reason = Some(error.stable_code()),
                }
            }
            rows.push(row);
        }
        let cached_rows = incremental.frame_order.clone();
        Ok(SyncFrames {
            token,
            rows,
            cached_rows,
        })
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
        self.supersede_sync_previews();
        let models = self.lock_models()?.generation();
        let choices = validate_sync_choices(&job, choices)?;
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
            incremental: None,
        });
        drop(slot);
        self.register_sync_preview_admission(token);
        Ok(SyncPreview { token, rows })
    }

    /// Admit the plan shown in the dialog after rechecking the source and model.
    ///
    /// # Errors
    /// The preview expired, ordinary writes could not settle, or another batch is running.
    pub fn sync_begin_preview(&self, token: u64) -> Result<SyncJob, ServiceError> {
        self.sync_begin_preview_subset(token, None)
    }

    /// 接纳已核对候选：`rows` 为 `None` 时提交整批已准备行，否则只提交明确选中的子集。
    ///
    /// # Errors
    /// 预览过期、子集为空或包含未准备行、普通写入未排空、模型变化或另一批次在跑。
    pub fn sync_begin_preview_subset(
        &self,
        token: u64,
        rows: Option<&[usize]>,
    ) -> Result<SyncJob, ServiceError> {
        let receipt = self.sync_confirm(token, rows.map(<[usize]>::to_vec))?;
        if !receipt.started {
            return Err(if receipt.state == "notAccepted" {
                ServiceError::Stale("sync.preview")
            } else {
                ServiceError::Busy("sync.confirm")
            });
        }
        let id = receipt.job_id.ok_or(ServiceError::Stale("sync_job"))?;
        lock(&self.sync)?
            .as_ref()
            .filter(|active| active.job.id == id)
            .map(|active| active.job.clone())
            .ok_or(ServiceError::Stale("sync_job"))
    }

    /// V4-10/10：按确认前已知标识接纳预览计划。重复确认、取消与查询共用同一状态机；
    /// 取消与安装为互斥转移，接纳前取消释放计划，接纳后停止未执行行。
    ///
    /// # Errors
    /// 来源/模型/组/档库变化、模型或工作位忙碌、子集无效或已被取消。
    pub fn sync_confirm(
        &self,
        token: u64,
        rows: Option<Vec<usize>>,
    ) -> Result<SyncConfirmReceipt, ServiceError> {
        let pending = match self.begin_confirm_phase(token, rows.as_deref())? {
            ConfirmStart::Repeat(receipt) => return Ok(receipt),
            ConfirmStart::Pending(pending) => *pending,
        };
        let result = self.confirm_accept(token, pending, rows.as_deref());
        self.switching.store(false, Ordering::SeqCst);
        match result {
            Ok(job_id) => Ok(SyncConfirmReceipt {
                token,
                state: "accepted",
                job_id: Some(job_id),
                batch: None,
                reason: None,
                started: true,
                rows,
                cancel_requested: false,
            }),
            Err(error) => {
                let reason = if matches!(error, ServiceError::Cancelled(_)) {
                    "sync.cancelled".to_string()
                } else {
                    error.stable_code()
                };
                self.mark_sync_accept_error(token, &reason);
                Err(error)
            }
        }
    }

    fn begin_confirm_phase(
        &self,
        token: u64,
        rows: Option<&[usize]>,
    ) -> Result<ConfirmStart, ServiceError> {
        let mut admissions = lock(&self.sync_admission)?;
        let Some(phase) = admissions
            .records
            .get(&token)
            .map(|record| record.phase.clone())
        else {
            return Err(ServiceError::Stale("sync.preview"));
        };
        if !matches!(phase, SyncAdmissionPhase::Preview) {
            drop(admissions);
            return Ok(ConfirmStart::Repeat(
                self.sync_receipt_for_phase(token, phase),
            ));
        }
        self.begin_switch()?;
        let claimed = (|| -> Result<PendingSyncPreview, ServiceError> {
            let mut slot = lock(&self.sync_preview)?;
            let pending = slot
                .as_ref()
                .filter(|preview| preview.job.id == token)
                .ok_or(ServiceError::Stale("sync.preview"))?;
            validate_incremental_selection(pending, rows)?;
            slot.take().ok_or(ServiceError::Stale("sync.preview"))
        })();
        let claimed = match claimed {
            Ok(pending) => pending,
            Err(error) => {
                self.switching.store(false, Ordering::SeqCst);
                return Err(error);
            }
        };
        if let Some(record) = admissions.records.get_mut(&token) {
            record.phase = SyncAdmissionPhase::Accepting {
                cancel: false,
                rows: rows.map(<[usize]>::to_vec),
            };
        }
        Ok(ConfirmStart::Pending(Box::new(claimed)))
    }

    fn confirm_accept(
        &self,
        token: u64,
        mut pending: PendingSyncPreview,
        rows: Option<&[usize]>,
    ) -> Result<u64, ServiceError> {
        self.drain_ordinary_writes()?;
        self.pause_sync_accept();
        if self.sync_accept_cancelled(token) {
            return Err(ServiceError::Cancelled("sync.confirm"));
        }
        if let Some(generation) = pending.generation
            && self.lock_models()?.generation() != generation
        {
            return Err(ServiceError::Stale("sync.model_changed"));
        }
        if let Some(incremental) = pending.incremental.take() {
            if pending.retry_of.is_some() {
                return Err(ServiceError::Fault("sync.preview_mode"));
            }
            if self.sync_preview_intent.load(Ordering::SeqCst) != incremental.intent + 1 {
                return Err(ServiceError::Stale("sync.preview"));
            }
            pending.job = materialize_incremental_job(pending.job, incremental, rows)?;
        } else if rows.is_some() {
            return Err(ServiceError::Fault("sync.preview_subset"));
        }
        let mut admissions = lock(&self.sync_admission)?;
        let installable = admissions.records.get(&token).is_some_and(|record| {
            matches!(
                &record.phase,
                SyncAdmissionPhase::Accepting { cancel: false, .. }
            )
        });
        if !installable {
            return Err(ServiceError::Cancelled("sync.confirm"));
        }
        let pending_job = pending.job;
        let installed = if let Some(previous) = pending.retry_of {
            let (mut job, mut batch, _) = self.retry_baseline(previous)?;
            let retry_targets = pending_job.targets;
            for target in &mut job.targets {
                if let Some(updated) = retry_targets.iter().find(|row| row.row_id == target.row_id)
                {
                    *target = updated.clone();
                    batch.items[target.row_id]
                        .variant_id
                        .clone_from(&updated.variant_id);
                }
            }
            job.id = pending_job.id;
            job.frozen_rows = pending_job.frozen_rows;
            job.mask_choices
                .retain(|choice| !retry_targets.iter().any(|target| choice.matches(target)));
            job.mask_choices.extend(pending_job.mask_choices);
            self.install_reviewed_retry(job, batch, retry_targets)?
        } else {
            self.install_sync(pending_job, pending.source.as_ref())?.id
        };
        if let Some(record) = admissions.records.get_mut(&token) {
            record.phase = SyncAdmissionPhase::Accepted { job_id: installed };
        }
        Ok(installed)
    }

    /// Release a cancelled confirmation's frozen coverage.
    pub fn sync_discard_preview(&self, token: u64) {
        let _ = self.sync_cancel_confirmation(token);
    }

    fn preview_sync_row(
        &self,
        job: &SyncJob,
        target: &SyncTarget,
        choices: &[SyncMaskChoice],
    ) -> (PreviewRow, FrozenSyncRow) {
        match self.prepare_preview_row(job, target, choices) {
            PreparedRowOutcome::Unavailable { row, outcome } => {
                (row, FrozenSyncRow::Unavailable(outcome))
            }
            PreparedRowOutcome::Ready {
                mut row,
                candidate,
                frames,
            } => {
                match self.render_sync_row_frames(&frames, &candidate.document, &candidate.objects)
                {
                    Ok((before, after)) => {
                        row.before_png = Some(before);
                        row.after_png = Some(after);
                        (row, FrozenSyncRow::Candidate(candidate))
                    }
                    Err(error) => {
                        let reason = error.stable_code();
                        row.reason = Some(reason.clone());
                        row.changed = false;
                        row.new_version = false;
                        (
                            row,
                            FrozenSyncRow::Unavailable(SyncOutcome::Failed { reason }),
                        )
                    }
                }
            }
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "逐行候选在同一处核对目标基线、蒙版、人像与影响，但不生成前后帧"
    )]
    fn prepare_preview_row(
        &self,
        job: &SyncJob,
        target: &SyncTarget,
        choices: &[SyncMaskChoice],
    ) -> PreparedRowOutcome {
        let mut row = PreviewRow {
            row_id: target.row_id,
            photo_id: target.photo_id.clone(),
            variant_id: target.variant_id.clone(),
            masks: Vec::new(),
            impact: Vec::new(),
            portraits: Vec::new(),
            state: "ready",
            new_version: false,
            changed: false,
            reason: None,
            before_png: None,
            after_png: None,
            selection_png: None,
        };
        let result = (|| -> Result<PreparedRowData, ServiceError> {
            let prepared = match self.prepare_sync_target(job, target)? {
                SyncPrepareOutcome::Ready(prepared) => prepared,
                SyncPrepareOutcome::Unchanged => {
                    return Ok(PreparedRowData::Unavailable {
                        outcome: SyncOutcome::Unchanged,
                    });
                }
                SyncPrepareOutcome::Skipped { reason } => {
                    row.reason = Some(reason.into());
                    return Ok(PreparedRowData::Unavailable {
                        outcome: SyncOutcome::Skipped { reason },
                    });
                }
                SyncPrepareOutcome::Conflict { reason, impact } => {
                    row.reason = Some(reason.into());
                    row.impact = impact;
                    return Ok(PreparedRowData::Unavailable {
                        outcome: SyncOutcome::Skipped { reason },
                    });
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
                return Ok(PreparedRowData::Unavailable { outcome });
            }
            row.changed = true;
            row.new_version = candidate.new_version && prepared.expected.is_some();
            let frames = RowFrameSource {
                session: Arc::clone(&prepared.session),
                before_document: prepared.before_document,
                expected: prepared.expected,
                revision: prepared.revision,
            };
            Ok(PreparedRowData::Ready {
                candidate: Box::new(candidate),
                frames: Box::new(frames),
            })
        })();
        match result {
            Ok(PreparedRowData::Ready { candidate, frames }) => PreparedRowOutcome::Ready {
                row,
                candidate,
                frames,
            },
            Ok(PreparedRowData::Unavailable { outcome }) => {
                PreparedRowOutcome::Unavailable { row, outcome }
            }
            Err(error) => {
                let reason = error.stable_code();
                row.reason = Some(reason.clone());
                row.changed = false;
                row.new_version = false;
                PreparedRowOutcome::Unavailable {
                    row,
                    outcome: SyncOutcome::Failed { reason },
                }
            }
        }
    }

    fn render_sync_row_frames(
        &self,
        frames: &RowFrameSource,
        document: &EditDocument,
        objects: &[StoredRangeObject],
    ) -> Result<(String, String), ServiceError> {
        let target = RenderTarget::Fit {
            width: 240,
            height: 180,
        };
        let before = self.render_document_preview(
            &frames.session,
            &frames.before_document,
            frames.expected.unwrap_or(1),
            target,
            &[],
            None,
            None,
        )?;
        let after = self.render_document_preview(
            &frames.session,
            document,
            frames.revision,
            target,
            objects,
            None,
            None,
        )?;
        Ok((encode_png(&before)?, encode_png(&after)?))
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
        let mut new_version = prepared.row_new_version;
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

fn validate_incremental_selection(
    pending: &PendingSyncPreview,
    rows: Option<&[usize]>,
) -> Result<(), ServiceError> {
    let Some(incremental) = pending.incremental.as_ref() else {
        return if rows.is_some() {
            Err(ServiceError::Fault("sync.preview_subset"))
        } else {
            Ok(())
        };
    };
    if pending.retry_of.is_some() {
        return Err(ServiceError::Fault("sync.preview_mode"));
    }
    let selected: Option<BTreeSet<usize>> = rows.map(|subset| subset.iter().copied().collect());
    if let Some(subset) = rows {
        if subset.is_empty() {
            return Err(ServiceError::Fault("sync.preview_subset_empty"));
        }
        let unique = selected
            .as_ref()
            .ok_or(ServiceError::Fault("sync.preview_subset"))?;
        if unique.len() != subset.len() {
            return Err(ServiceError::Fault("sync.preview_subset"));
        }
        for row_id in unique {
            if !pending
                .job
                .targets
                .iter()
                .any(|target| target.row_id == *row_id)
            {
                return Err(ServiceError::Fault("sync.preview_subset"));
            }
        }
    }
    for target in &pending.job.targets {
        if selected
            .as_ref()
            .is_some_and(|set| !set.contains(&target.row_id))
        {
            continue;
        }
        if !incremental.rows.contains_key(&target.row_id) {
            return Err(ServiceError::Fault("sync.preview_row_unprepared"));
        }
    }
    Ok(())
}

fn materialize_incremental_job(
    mut job: SyncJob,
    mut incremental: IncrementalPreview,
    rows: Option<&[usize]>,
) -> Result<SyncJob, ServiceError> {
    let selected: Option<BTreeSet<usize>> = rows.map(|subset| subset.iter().copied().collect());
    let mut remap = BTreeMap::new();
    let mut targets = Vec::new();
    for mut target in job.targets.drain(..) {
        if selected
            .as_ref()
            .is_some_and(|set| !set.contains(&target.row_id))
        {
            continue;
        }
        let new_id = targets.len();
        remap.insert(target.row_id, new_id);
        target.row_id = new_id;
        targets.push(target);
    }
    let mut frozen = BTreeMap::new();
    for (old_id, new_id) in &remap {
        let state = incremental
            .rows
            .remove(old_id)
            .ok_or(ServiceError::Fault("sync.preview_row_unprepared"))?;
        match state {
            IncrementalRow::Ready { candidate, .. } => {
                frozen.insert(*new_id, FrozenSyncRow::Candidate(candidate));
            }
            IncrementalRow::Unavailable { outcome, .. } => {
                frozen.insert(*new_id, FrozenSyncRow::Unavailable(outcome));
            }
        }
    }
    let mut choices = Vec::new();
    for mut choice in job.mask_choices.drain(..) {
        let Some(old_id) = choice.row_id else {
            continue;
        };
        if let Some(new_id) = remap.get(&old_id) {
            choice.row_id = Some(*new_id);
            choices.push(choice);
        }
    }
    job.mask_choices = choices;
    job.targets = targets;
    job.frozen_rows = Some(Arc::new(frozen));
    Ok(job)
}

fn encode_png(frame: &lumicraft_io::Srgb8) -> Result<String, ServiceError> {
    Ok(crate::preset::base64(&lumicraft_io::encode_png(frame)?))
}
