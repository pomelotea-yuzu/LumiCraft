//! FIX10 · 换底草稿：绑定主体、背景、范围与确认头；预览只消费最新候选，
//! 采用必须携带实际呈现的正常候选帧凭据；主动光色匹配按需估计。
#![allow(
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "候选构造、校验与采样按固定顺序展开，便于审计锁定范围与预算"
)]

use std::sync::atomic::Ordering;

use lumicraft_core::{
    AdjustmentParams, EditDocument, Extent, LayerBlendMode, LayerComposition, LayerKind,
    LayerMaskRef, LayerNode, MatchSamples, NodeTransform, RenderTarget, SolidColor, estimate_match,
};
use serde::{Deserialize, Serialize};

use crate::confirm::{ConfirmBaseline, ConfirmContext, ConfirmReceipt};
use crate::error::ServiceError;
use crate::gesture::EditPatch;
use crate::preview::Observation;
use crate::{EditorService, ServiceState, lock};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackgroundCheckBase {
    None,
    Dark,
    Light,
}

impl BackgroundCheckBase {
    fn parse(value: &str) -> Result<Self, ServiceError> {
        match value {
            "" | "none" => Ok(Self::None),
            "dark" => Ok(Self::Dark),
            "light" => Ok(Self::Light),
            _ => Err(ServiceError::Fault("background.check_base")),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }
}

/// 换底草稿的光色匹配选择：分项开关与强度由调用方决定后再送入候选。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundMatchPatch {
    pub exposure_ev: f32,
    pub temperature: f32,
    pub tint: f32,
    #[serde(default)]
    pub use_exposure: bool,
    #[serde(default)]
    pub use_color: bool,
    #[serde(default)]
    pub source_mark: String,
}

/// 更新换底草稿：固定确认身份/基线、主体、背景与范围，生成新的候选代次。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundCandidateUpdateReq {
    #[serde(flatten)]
    pub confirm: ConfirmContext,
    pub subject_node_id: u64,
    pub background: serde_json::Value,
    #[serde(default)]
    pub match_patch: Option<BackgroundMatchPatch>,
    #[serde(default)]
    pub check_base: String,
}

/// 候选更新回执：前端后续预览与采用必须携带此代次。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundCandidateAck {
    pub generation: u64,
    pub subject_node_id: u64,
    pub background_node_id: u64,
    pub mask_content_id: String,
    pub match_applied: bool,
    pub check_base: String,
    pub revision: u64,
    pub revision_token: String,
    pub variant_id: String,
}

/// 采用换底草稿：必须给出更新代次与最新正常候选帧的实际呈现凭据。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundAdoptRequest {
    #[serde(flatten)]
    pub confirm: ConfirmContext,
    pub subject_node_id: u64,
    pub candidate_generation: u64,
    pub frame_plan_id: String,
    pub frame_seq: u64,
    pub frame_revision: u64,
    #[serde(default)]
    pub frame_edit_generation: Option<u64>,
}

/// 主动光色匹配估计请求：使用当前换底候选（若给出代次）或已关联背景的确认树。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundMatchEstimateReq {
    #[serde(flatten)]
    pub confirm: ConfirmContext,
    pub subject_node_id: u64,
    #[serde(default)]
    pub candidate_generation: Option<u64>,
}

/// 匹配建议与分项可用性；不可靠时保留原值并给稳定原因。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundMatchEstimate {
    pub exposure_ev: f32,
    pub temperature: f32,
    pub tint: f32,
    pub reliable: bool,
    pub reason: String,
    pub exposure_available: bool,
    pub color_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BackgroundPreviewFrame {
    pub(crate) plan_id: String,
    pub(crate) seq: u64,
    pub(crate) revision: u64,
    pub(crate) edit_generation: u64,
    pub(crate) activation: u64,
    pub(crate) generation: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct BackgroundCandidateState {
    pub(crate) activation: u64,
    pub(crate) workspace_id: String,
    pub(crate) photo_id: String,
    pub(crate) source_id: String,
    pub(crate) source_sha256: String,
    pub(crate) variant_id: String,
    pub(crate) base_revision: u64,
    pub(crate) intent: u64,
    pub(crate) generation: u64,
    pub(crate) subject_node_id: u64,
    pub(crate) subject_mask: LayerMaskRef,
    pub(crate) background_node_id: u64,
    pub(crate) match_applied: bool,
    pub(crate) check_base: BackgroundCheckBase,
    pub(crate) candidate_tree: LayerComposition,
    pub(crate) base_document: EditDocument,
    pub(crate) document: EditDocument,
    pub(crate) last_preview: Option<BackgroundPreviewFrame>,
}

#[derive(Debug, Clone)]
pub(crate) struct BackgroundPreviewInfo {
    pub(crate) generation: u64,
    pub(crate) recordable: bool,
}

struct BuiltCandidate {
    subject_mask: LayerMaskRef,
    background_node_id: u64,
    match_applied: bool,
    candidate_tree: LayerComposition,
    base_document: EditDocument,
    document: EditDocument,
}

fn find_path(node: &LayerNode, id: u64, path: &mut Vec<usize>) -> bool {
    for (index, child) in node.children.iter().enumerate() {
        path.push(index);
        if child.id == id {
            return true;
        }
        if find_path(child, id, path) {
            return true;
        }
        path.pop();
    }
    false
}

fn node_path(root: &LayerNode, id: u64) -> Option<Vec<usize>> {
    if root.id == id {
        return Some(Vec::new());
    }
    let mut path = Vec::new();
    find_path(root, id, &mut path).then_some(path)
}

fn node_at<'a>(root: &'a LayerNode, path: &[usize]) -> Option<&'a LayerNode> {
    let mut node = root;
    for &index in path {
        node = node.children.get(index)?;
    }
    Some(node)
}

fn node_at_mut<'a>(root: &'a mut LayerNode, path: &[usize]) -> Option<&'a mut LayerNode> {
    let mut node = root;
    for &index in path {
        node = node.children.get_mut(index)?;
    }
    Some(node)
}

fn find_node(root: &LayerNode, id: u64) -> Option<&LayerNode> {
    node_path(root, id).and_then(|path| node_at(root, &path))
}

fn path_locked(root: &LayerNode, path: &[usize]) -> bool {
    if root.locked {
        return true;
    }
    let mut node = root;
    for &index in path {
        let Some(child) = node.children.get(index) else {
            return true;
        };
        if child.locked {
            return true;
        }
        node = child;
    }
    false
}

fn max_node_id(node: &LayerNode) -> u64 {
    node.children
        .iter()
        .map(max_node_id)
        .fold(node.id, u64::max)
}

fn normalize_match(
    patch: Option<&BackgroundMatchPatch>,
    background_name: &str,
) -> Result<Option<AdjustmentParams>, ServiceError> {
    let Some(patch) = patch else {
        return Ok(None);
    };
    if !patch.use_exposure && !patch.use_color {
        return Ok(None);
    }
    if !patch.exposure_ev.is_finite() || !patch.temperature.is_finite() || !patch.tint.is_finite() {
        return Err(ServiceError::Fault("background.match_params"));
    }
    let exposure_ev = if patch.use_exposure {
        patch.exposure_ev
    } else {
        0.0
    };
    let temperature = if patch.use_color {
        patch.temperature
    } else {
        0.0
    };
    let tint = if patch.use_color { patch.tint } else { 0.0 };
    let source = if patch.source_mark.trim().is_empty() {
        background_name.to_string()
    } else {
        patch.source_mark.trim().to_string()
    };
    Ok(Some(AdjustmentParams {
        exposure_ev,
        highlights: 0.0,
        shadows: 0.0,
        temperature,
        tint,
        saturation: 0.0,
        soften_permille: 0,
        match_source: source,
    }))
}

fn match_row(id: u64, name: String, params: AdjustmentParams) -> LayerNode {
    LayerNode {
        id,
        name,
        kind: LayerKind::Adjustment(params),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform::default(),
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: None,
        children: Vec::new(),
    }
}

fn build_candidate(
    document: &EditDocument,
    subject_id: u64,
    background_wire: &LayerNode,
    match_patch: Option<&BackgroundMatchPatch>,
) -> Result<BuiltCandidate, ServiceError> {
    let tree = document
        .layer_composition
        .clone()
        .filter(LayerComposition::is_effective)
        .ok_or(ServiceError::Fault("background.no_tree"))?;
    let mut tree = tree;
    let path =
        node_path(&tree.root, subject_id).ok_or(ServiceError::Fault("background.subject"))?;
    if path.is_empty() {
        return Err(ServiceError::Fault("background.subject"));
    }
    if path_locked(&tree.root, &path) {
        return Err(ServiceError::Fault("background.locked"));
    }
    let subject = node_at(&tree.root, &path).ok_or(ServiceError::Fault("background.subject"))?;
    if !subject.kind.is_content() {
        return Err(ServiceError::Fault("background.subject"));
    }
    let mask = subject
        .mask
        .clone()
        .filter(|mask| mask.enabled && !mask.object_id.is_empty() && !mask.content_id.is_empty())
        .ok_or(ServiceError::Fault("background.subject_mask"))?;
    if !background_wire.kind.is_content() {
        return Err(ServiceError::Fault("background.background"));
    }
    let parent_path = &path[..path.len() - 1];
    let subject_index = *path
        .last()
        .ok_or(ServiceError::Fault("background.subject"))?;
    let max_id = max_node_id(&tree.root);
    let mut next_id = max_id
        .checked_add(1)
        .ok_or(ServiceError::Fault("background.node_id"))?;
    let parent = node_at_mut(&mut tree.root, parent_path)
        .ok_or(ServiceError::Fault("background.subject"))?;
    let existing_index = parent
        .children
        .iter()
        .position(|child| child.id != subject_id && child.background_for == Some(subject_id));
    if let Some(index) = existing_index
        && (index + 1 != subject_index || !parent.children[index].kind.is_content())
    {
        return Err(ServiceError::Fault("background.relation"));
    }
    let mut template = background_wire.clone();
    template.background_for = Some(subject_id);
    template.clip_to = None;
    template.locked = false;
    template.children.clear();
    let background_node_id = if let Some(index) = existing_index {
        let existing = &mut parent.children[index];
        existing.kind = template.kind;
        existing.name = template.name;
        existing.background_for = Some(subject_id);
        existing.id
    } else {
        let id = next_id;
        next_id = next_id
            .checked_add(1)
            .ok_or(ServiceError::Fault("background.node_id"))?;
        template.id = id;
        parent.children.insert(subject_index, template);
        id
    };
    let background_name = {
        let path = node_path(&tree.root, background_node_id)
            .ok_or(ServiceError::Fault("background.background"))?;
        let node =
            node_at(&tree.root, &path).ok_or(ServiceError::Fault("background.background"))?;
        if node.name.trim().is_empty() {
            "背景".to_string()
        } else {
            node.name.clone()
        }
    };
    let subject_path =
        node_path(&tree.root, subject_id).ok_or(ServiceError::Fault("background.subject"))?;
    let subject_node = node_at_mut(&mut tree.root, &subject_path)
        .ok_or(ServiceError::Fault("background.subject"))?;
    for child in &mut subject_node.children {
        if let LayerKind::Adjustment(params) = &mut child.kind
            && !params.match_source.is_empty()
        {
            child.visible = false;
        }
    }
    tree.validate()
        .map_err(|_| ServiceError::Fault("background.tree"))?;
    let base_document = document.clone().with_layer_composition(Some(tree.clone()));
    let normalized_match = normalize_match(match_patch, &background_name)?;
    let mut candidate_tree = tree;
    let mut match_applied = false;
    if let Some(params) = normalized_match {
        match_applied = true;
        let subject_path = node_path(&candidate_tree.root, subject_id)
            .ok_or(ServiceError::Fault("background.subject"))?;
        let subject_node = node_at_mut(&mut candidate_tree.root, &subject_path)
            .ok_or(ServiceError::Fault("background.subject"))?;
        let name = if params.match_source.is_empty() {
            "匹配光色".to_string()
        } else {
            format!("匹配光色 · {}", params.match_source)
        };
        subject_node.children.push(match_row(next_id, name, params));
        candidate_tree
            .validate()
            .map_err(|_| ServiceError::Fault("background.tree"))?;
    }
    let document = document
        .clone()
        .with_layer_composition(Some(candidate_tree.clone()));
    Ok(BuiltCandidate {
        subject_mask: mask,
        background_node_id,
        match_applied,
        candidate_tree,
        base_document,
        document,
    })
}

fn slot_matches_state(
    slot: &BackgroundCandidateState,
    state: &ServiceState,
    revision: u64,
) -> bool {
    let source_ok = state
        .session
        .as_ref()
        .is_some_and(|session| session.source.log_label() == slot.source_id);
    let binding_ok = state
        .binding
        .as_ref()
        .is_some_and(|binding| binding.sha256.eq_ignore_ascii_case(&slot.source_sha256));
    let workspace_ok =
        state.workspace.as_ref().map_or("", |ws| ws.id.as_str()) == slot.workspace_id;
    let photo_ok = state
        .workspace
        .as_ref()
        .and_then(|ws| ws.current.as_deref())
        .unwrap_or("")
        == slot.photo_id;
    let current_variant = state
        .variant
        .as_ref()
        .map_or("", |variant| variant.variant_id.as_str());
    let variant_ok = current_variant == slot.variant_id
        || current_variant.is_empty()
        || slot.variant_id.is_empty();
    slot.base_revision == revision
        && slot.activation == state.activation_id
        && source_ok
        && binding_ok
        && workspace_ok
        && photo_ok
        && variant_ok
}

fn apply_check_base(
    document: &EditDocument,
    background_node_id: u64,
    base: BackgroundCheckBase,
) -> Result<EditDocument, ServiceError> {
    if base == BackgroundCheckBase::None {
        return Ok(document.clone());
    }
    let mut out = document.clone();
    let tree = out
        .layer_composition
        .as_mut()
        .ok_or(ServiceError::Fault("background.no_tree"))?;
    let path = node_path(&tree.root, background_node_id)
        .ok_or(ServiceError::Stale("background.candidate"))?;
    let node =
        node_at_mut(&mut tree.root, &path).ok_or(ServiceError::Stale("background.candidate"))?;
    let color = match base {
        BackgroundCheckBase::Dark => [0.04, 0.04, 0.045],
        BackgroundCheckBase::Light => [0.94, 0.94, 0.95],
        BackgroundCheckBase::None => [0.0, 0.0, 0.0],
    };
    node.kind = LayerKind::Solid(SolidColor {
        color,
        interpretation: 1,
    });
    out.schema = out.effective_schema();
    Ok(out)
}

fn disable_match_rows_in_document(
    document: &EditDocument,
    subject_id: u64,
) -> Result<EditDocument, ServiceError> {
    let mut out = document.clone();
    let tree = out
        .layer_composition
        .as_mut()
        .ok_or(ServiceError::Fault("background.no_tree"))?;
    let path =
        node_path(&tree.root, subject_id).ok_or(ServiceError::Fault("background.subject"))?;
    let subject =
        node_at_mut(&mut tree.root, &path).ok_or(ServiceError::Fault("background.subject"))?;
    for child in &mut subject.children {
        if let LayerKind::Adjustment(params) = &mut child.kind
            && !params.match_source.is_empty()
        {
            child.visible = false;
        }
    }
    out.schema = out.effective_schema();
    Ok(out)
}

impl EditorService {
    /// 更新换底草稿并分配新的候选代次；不改确认文档、不写历史。
    ///
    /// # Errors
    ///
    /// 确认身份/基线过期、存在未结算草稿、主体/蒙版/背景关系不合法或档库对象失配。
    pub fn update_background_candidate(
        &self,
        req: &BackgroundCandidateUpdateReq,
    ) -> Result<BackgroundCandidateAck, ServiceError> {
        let background_wire: LayerNode = serde_json::from_value(req.background.clone())
            .map_err(|_| ServiceError::Fault("background.node"))?;
        let check_base = BackgroundCheckBase::parse(&req.check_base)?;
        let (baseline, base_document) = {
            let state = lock(&self.state)?;
            let baseline = self.validate_confirm_locked(&state, &req.confirm)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.has_draft() {
                return Err(ServiceError::Busy("background.draft"));
            }
            (baseline, ledger.confirmed().clone())
        };
        let built = build_candidate(
            &base_document,
            req.subject_node_id,
            &background_wire,
            req.match_patch.as_ref(),
        )?;
        built
            .candidate_tree
            .validate()
            .map_err(|_| ServiceError::Fault("background.tree"))?;
        self.validate_tree_objects(&built.candidate_tree)?;
        let generation = self.background_seq.fetch_add(1, Ordering::SeqCst);
        let intent = req.confirm.intent.unwrap_or(0);
        {
            let state = lock(&self.state)?;
            let session_source = state
                .session
                .as_ref()
                .is_some_and(|session| session.source.log_label() == baseline.source_id);
            let workspace_ok =
                state.workspace.as_ref().map_or("", |ws| ws.id.as_str()) == baseline.workspace_id;
            let photo_ok = state
                .workspace
                .as_ref()
                .and_then(|ws| ws.current.as_deref())
                .unwrap_or("")
                == baseline.photo_id;
            let binding_ok = state.binding.as_ref().is_some_and(|binding| {
                binding.sha256.eq_ignore_ascii_case(&baseline.source_sha256)
            });
            let current_variant = state
                .variant
                .as_ref()
                .map_or("", |variant| variant.variant_id.as_str());
            let variant_ok = current_variant == baseline.variant_id
                || current_variant.is_empty()
                || baseline.variant_id.is_empty();
            if state.activation_id != baseline.activation
                || !session_source
                || !workspace_ok
                || !photo_ok
                || !binding_ok
                || !variant_ok
            {
                return Err(ServiceError::Stale("background.candidate"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != baseline.revision
                || ledger.has_draft()
                || ledger.confirmed() != &base_document
            {
                return Err(ServiceError::Stale("background.candidate"));
            }
            let mut slot = lock(&self.background_candidate)?;
            if slot.as_ref().is_some_and(|previous| {
                previous.activation == baseline.activation
                    && previous.base_revision == baseline.revision
                    && intent < previous.intent
            }) {
                return Err(ServiceError::Stale("background.candidate"));
            }
            *slot = Some(BackgroundCandidateState {
                activation: baseline.activation,
                workspace_id: baseline.workspace_id.clone(),
                photo_id: baseline.photo_id.clone(),
                source_id: baseline.source_id.clone(),
                source_sha256: baseline.source_sha256.clone(),
                variant_id: baseline.variant_id.clone(),
                base_revision: baseline.revision,
                intent,
                generation,
                subject_node_id: req.subject_node_id,
                subject_mask: built.subject_mask.clone(),
                background_node_id: built.background_node_id,
                match_applied: built.match_applied,
                check_base,
                candidate_tree: built.candidate_tree.clone(),
                base_document: built.base_document,
                document: built.document,
                last_preview: None,
            });
        }
        Ok(BackgroundCandidateAck {
            generation,
            subject_node_id: req.subject_node_id,
            background_node_id: built.background_node_id,
            mask_content_id: built.subject_mask.content_id,
            match_applied: built.match_applied,
            check_base: check_base.as_str().to_string(),
            revision: baseline.revision,
            revision_token: baseline.revision_token,
            variant_id: baseline.variant_id,
        })
    }

    /// 取消换底草稿候选并释放其临时画面。返回是否有候选被清掉。
    ///
    /// # Errors
    ///
    /// 候选槽锁不可用。
    pub fn cancel_background_candidate(&self) -> Result<bool, ServiceError> {
        let mut slot = lock(&self.background_candidate)?;
        Ok(slot.take().is_some())
    }

    /// 预览用：仅当候选仍对应当前照片、版本、修订与请求代次时返回观察文档。
    pub(crate) fn background_candidate_preview(
        &self,
        state: &ServiceState,
        revision: u64,
        requested_generation: u64,
    ) -> Result<(EditDocument, BackgroundPreviewInfo), ServiceError> {
        let slot = lock(&self.background_candidate)?;
        let candidate = slot
            .as_ref()
            .filter(|candidate| {
                candidate.generation == requested_generation
                    && slot_matches_state(candidate, state, revision)
            })
            .ok_or(ServiceError::Stale("background.candidate"))?;
        let document = apply_check_base(
            &candidate.document,
            candidate.background_node_id,
            candidate.check_base,
        )?;
        Ok((
            document,
            BackgroundPreviewInfo {
                generation: candidate.generation,
                recordable: candidate.check_base == BackgroundCheckBase::None,
            },
        ))
    }

    /// 记录最近一次正常候选预览的计划身份；检查底与对照视图不记录。
    #[allow(
        clippy::too_many_arguments,
        reason = "记录预览计划需同时核对身份、代次与观察配方"
    )]
    pub(crate) fn record_background_candidate_preview(
        &self,
        plan_id: &str,
        seq: u64,
        revision: u64,
        edit_generation: u64,
        activation: u64,
        generation: u64,
        observation: &Observation,
    ) {
        if *observation != Observation::After {
            return;
        }
        if let Ok(mut slot) = self.background_candidate.lock()
            && let Some(candidate) = slot.as_mut()
            && candidate.generation == generation
            && candidate.base_revision == revision
            && candidate.activation == activation
            && candidate.check_base == BackgroundCheckBase::None
        {
            candidate.last_preview = Some(BackgroundPreviewFrame {
                plan_id: plan_id.to_string(),
                seq,
                revision,
                edit_generation,
                activation,
                generation,
            });
        }
    }

    /// 采用已呈现的换底候选；携带原意图重复查询时回放原确认回执。
    ///
    /// # Errors
    ///
    /// 候选/代次/呈现凭据/确认身份任一不符，或档库写入失败；失败不改确认文档。
    pub fn adopt_background_candidate(
        &self,
        req: &BackgroundAdoptRequest,
    ) -> Result<ConfirmReceipt, ServiceError> {
        let payload = format!(
            "{}:{}:{}:{}:{}",
            req.subject_node_id,
            req.candidate_generation,
            req.frame_plan_id,
            req.frame_seq,
            req.frame_revision
        );
        if let Some(replayed) =
            self.find_confirm_replay(&req.confirm, "layer_background", &payload)?
        {
            return Ok(replayed);
        }
        let candidate = {
            let slot = lock(&self.background_candidate)?;
            slot.as_ref()
                .filter(|candidate| {
                    candidate.generation == req.candidate_generation
                        && candidate.subject_node_id == req.subject_node_id
                })
                .cloned()
                .ok_or(ServiceError::Stale("background.candidate"))?
        };
        if candidate.check_base != BackgroundCheckBase::None {
            return Err(ServiceError::Stale("background.adopt_frame"));
        }
        candidate
            .candidate_tree
            .validate()
            .map_err(|_| ServiceError::Fault("background.tree"))?;
        self.validate_tree_objects(&candidate.candidate_tree)?;
        let result = serde_json::json!({
            "subjectNodeId": candidate.subject_node_id,
            "backgroundNodeId": candidate.background_node_id,
            "matchApplied": candidate.match_applied,
        });
        self.confirm_patches_checked(
            &req.confirm,
            "layer_background",
            &payload,
            &[EditPatch::LayerComposition(Some(
                candidate.candidate_tree.clone(),
            ))],
            Some(result),
            |service, state, baseline| {
                service.verify_background_adopt(state, baseline, req, &candidate)
            },
        )
    }

    fn verify_background_adopt(
        &self,
        state: &ServiceState,
        baseline: &ConfirmBaseline,
        req: &BackgroundAdoptRequest,
        expected: &BackgroundCandidateState,
    ) -> Result<(), ServiceError> {
        let slot = lock(&self.background_candidate)?;
        let candidate = slot
            .as_ref()
            .ok_or(ServiceError::Stale("background.candidate"))?;
        if candidate.generation != req.candidate_generation
            || candidate.subject_node_id != req.subject_node_id
            || candidate.base_revision != baseline.revision
            || candidate.activation != baseline.activation
            || candidate.workspace_id != baseline.workspace_id
            || candidate.photo_id != baseline.photo_id
            || candidate.source_id != baseline.source_id
            || !candidate
                .source_sha256
                .eq_ignore_ascii_case(&baseline.source_sha256)
            || (candidate.variant_id != baseline.variant_id
                && !candidate.variant_id.is_empty()
                && !baseline.variant_id.is_empty())
            || candidate.check_base != BackgroundCheckBase::None
            || candidate.candidate_tree != expected.candidate_tree
        {
            return Err(ServiceError::Stale("background.candidate"));
        }
        let Some(frame) = candidate.last_preview.as_ref() else {
            return Err(ServiceError::Stale("background.adopt_frame"));
        };
        if frame.generation != req.candidate_generation
            || frame.activation != baseline.activation
            || frame.revision != baseline.revision
            || frame.edit_generation != baseline.render_generation
            || frame.plan_id != req.frame_plan_id
            || frame.seq != req.frame_seq
            || frame.revision != req.frame_revision
            || req
                .frame_edit_generation
                .is_some_and(|generation| generation != frame.edit_generation)
        {
            return Err(ServiceError::Stale("background.adopt_frame"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let tree = ledger
            .confirmed()
            .layer_composition
            .as_ref()
            .filter(|tree| tree.is_effective())
            .ok_or(ServiceError::Fault("background.no_tree"))?;
        let subject = find_node(&tree.root, candidate.subject_node_id)
            .ok_or(ServiceError::Fault("background.subject"))?;
        if subject.mask.as_ref() != Some(&candidate.subject_mask) {
            return Err(ServiceError::Stale("background.subject_mask"));
        }
        Ok(())
    }

    /// 主动估计主体与背景露出部分的光色匹配；纯色底只给明暗，样本不足保留原值。
    ///
    /// # Errors
    ///
    /// 确认身份过期、无主体蒙版/背景、渲染或采样失败。
    pub fn estimate_background_match(
        &self,
        req: &BackgroundMatchEstimateReq,
    ) -> Result<BackgroundMatchEstimate, ServiceError> {
        let (session, document, revision, subject_mask, subject_transform) = {
            let state = lock(&self.state)?;
            let baseline = self.validate_confirm_locked(&state, &req.confirm)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.has_draft() {
                return Err(ServiceError::Busy("background.draft"));
            }
            let session = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .clone();
            let confirmed = ledger.confirmed().clone();
            if let Some(generation) = req.candidate_generation {
                let slot = lock(&self.background_candidate)?;
                let candidate = slot
                    .as_ref()
                    .filter(|candidate| {
                        candidate.generation == generation
                            && candidate.subject_node_id == req.subject_node_id
                            && candidate.base_revision == baseline.revision
                            && candidate.activation == baseline.activation
                            && candidate.workspace_id == baseline.workspace_id
                            && candidate.photo_id == baseline.photo_id
                            && candidate.source_id == baseline.source_id
                            && candidate
                                .source_sha256
                                .eq_ignore_ascii_case(&baseline.source_sha256)
                            && slot_matches_state(candidate, &state, baseline.revision)
                    })
                    .ok_or(ServiceError::Stale("background.candidate"))?;
                let tree = candidate
                    .base_document
                    .layer_composition
                    .as_ref()
                    .ok_or(ServiceError::Fault("background.no_tree"))?;
                let subject = find_node(&tree.root, req.subject_node_id)
                    .ok_or(ServiceError::Fault("background.subject"))?;
                (
                    session,
                    candidate.base_document.clone(),
                    baseline.revision,
                    candidate.subject_mask.clone(),
                    subject.transform,
                )
            } else {
                let tree = confirmed
                    .layer_composition
                    .as_ref()
                    .filter(|tree| tree.is_effective())
                    .ok_or(ServiceError::Fault("background.no_tree"))?;
                let path = node_path(&tree.root, req.subject_node_id)
                    .filter(|path| !path.is_empty())
                    .ok_or(ServiceError::Fault("background.subject"))?;
                let subject =
                    node_at(&tree.root, &path).ok_or(ServiceError::Fault("background.subject"))?;
                let mask = subject
                    .mask
                    .clone()
                    .filter(|mask| mask.enabled && !mask.object_id.is_empty())
                    .ok_or(ServiceError::Fault("background.subject_mask"))?;
                let parent = node_at(&tree.root, &path[..path.len() - 1])
                    .ok_or(ServiceError::Fault("background.subject"))?;
                let subject_index = *path
                    .last()
                    .ok_or(ServiceError::Fault("background.subject"))?;
                let has_background = parent.children.iter().enumerate().any(|(index, child)| {
                    child.background_for == Some(req.subject_node_id)
                        && child.kind.is_content()
                        && index + 1 == subject_index
                });
                if !has_background {
                    return Err(ServiceError::Fault("background.match_background"));
                }
                let document = disable_match_rows_in_document(&confirmed, req.subject_node_id)?;
                (
                    session,
                    document,
                    baseline.revision,
                    mask,
                    subject.transform,
                )
            }
        };
        let image =
            self.render_document_linear(&session, &document, revision, RenderTarget::Full)?;
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &document, revision);
        let source_size = session.source.effective_size;
        let geometry = snapshot
            .geometry(Extent::new(source_size.0, source_size.1))
            .map_err(ServiceError::Document)?;
        let output = geometry.output();
        if image.width() != output.width || image.height() != output.height {
            return Err(ServiceError::Fault("background.match_samples"));
        }
        let archive = self.archive_handle();
        let source_hex = snapshot.source.as_hex().to_string();
        let coverage = resolve_mask_coverage_for_estimate(
            &subject_mask,
            archive.as_deref(),
            &source_hex,
            source_size,
            &geometry,
            output.width,
            output.height,
            &subject_transform,
        )
        .ok_or(ServiceError::Fault("background.match_mask"))?;
        let width = output.width as usize;
        let height = output.height as usize;
        let pixels = width * height;
        let data = image.data();
        let stride = image.stride();
        let step = (pixels / 2048).max(1);
        let mut subject_samples = Vec::new();
        let mut background_samples = Vec::new();
        for index in (0..pixels).step_by(step) {
            let x = index % width;
            let y = index / width;
            let base = y * stride + x * 4;
            let alpha = data[base + 3];
            let rgb = [data[base], data[base + 1], data[base + 2]];
            let cov = coverage.get(index).copied().unwrap_or(0.0);
            if cov >= 0.75 && alpha >= 0.5 {
                subject_samples.push(rgb);
            } else if cov <= 0.05 && alpha >= 0.9 {
                background_samples.push(rgb);
            }
        }
        let single_color = if background_samples.len() >= lumicraft_core::color_match::MIN_SAMPLES {
            let mut lo = [f32::INFINITY; 3];
            let mut hi = [f32::NEG_INFINITY; 3];
            for rgb in &background_samples {
                for channel in 0..3 {
                    lo[channel] = lo[channel].min(rgb[channel]);
                    hi[channel] = hi[channel].max(rgb[channel]);
                }
            }
            (0..3).all(|channel| hi[channel] - lo[channel] <= 0.005)
        } else {
            false
        };
        let suggestion = estimate_match(
            &MatchSamples {
                rgb: subject_samples,
            },
            &MatchSamples {
                rgb: background_samples,
            },
        );
        let reliable = suggestion.reliable;
        let color_available = reliable && !single_color;
        let reason = if !reliable {
            suggestion.reason.to_string()
        } else if single_color {
            "single_color".to_string()
        } else {
            String::new()
        };
        Ok(BackgroundMatchEstimate {
            exposure_ev: if reliable {
                suggestion.exposure_ev
            } else {
                0.0
            },
            temperature: if color_available {
                suggestion.temperature
            } else {
                0.0
            },
            tint: if color_available {
                suggestion.tint
            } else {
                0.0
            },
            reliable,
            reason,
            exposure_available: reliable,
            color_available,
        })
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "覆盖采样沿用蒙版几何解析的完整参数"
)]
fn resolve_mask_coverage_for_estimate(
    mask: &LayerMaskRef,
    archive: Option<&crate::archive::Archive>,
    source_hex: &str,
    source_size: (u32, u32),
    geometry: &lumicraft_core::FrameGeometry,
    ow: u32,
    oh: u32,
    transform: &NodeTransform,
) -> Option<Vec<f32>> {
    crate::layer_tree::resolve_mask_coverage(
        mask,
        archive,
        source_hex,
        source_size,
        geometry,
        ow,
        oh,
        transform,
    )
}
