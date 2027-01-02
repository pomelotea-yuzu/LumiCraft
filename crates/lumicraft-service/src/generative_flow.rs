//! V3-25 · 可选生成式处理的服务编排：偏好、凭据、发送包、一次性确认与后台提交。
//!
//! 配置落在档库；凭据只经 [`CredentialStore`] 存取，启动和打开照片不调用它。
//! 停用、更新或移除凭据会推进确认代次，使尚未提交的发送确认失效。
//! 后台提交只把结果放回待落定队列；每次读取先核对当前照片、版本、修订与代次，
//! 迟到或过期回执直接丢弃，不改文档、不改候选、不恢复已离开的草稿。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::EditorService;
use crate::error::ServiceError;
use crate::generative::{
    AcceptedTask, CredentialStore, DEFAULT_BLEND_RADIUS, DraftStatusView, GENERATIVE_ADOPT_LOG_CAP,
    GENERATIVE_MODEL_DEFAULT, GENERATIVE_MODELS, GENERATIVE_PROVIDER, GENERATIVE_SERVICE,
    GenerativeAdoptPresent, GenerativeAdoptSettlement, GenerativeAdoptedUpdate,
    GenerativeAdoptedUpdateView, GenerativeConfirmReceipt, GenerativeDraftInput,
    GenerativeDraftView, GenerativeOperation, GenerativePreferenceView, GenerativePresentAck,
    GenerativePresentCoverage, GenerativePresentFrame, GenerativePresentSlot, GenerativePricing,
    GenerativeQueryOutcome, GenerativeRequest, GenerativeSpatialChange, GenerativeSpatialCommit,
    GenerativeSubmitOutcome, GenerativeTaskView, GenerativeTransport, GenerativeTrimInput,
    MAX_BLEND_RADIUS, MAX_INNER_SEAM, OperationAvailability, PendingOutcome, SendRect,
    SubmissionPhase, validate_api_key, validate_result_url,
};
use crate::generative_candidate::{
    align_expansion_candidate, cover_scale_percent, decode_background_candidate,
};
use crate::generative_package::{DraftRuntime, LocalMaskData, PackageInput, prepare_send_package};
use lumicraft_core::{
    COMPOSITION_INPUT_INTERPRETATION, COMPOSITION_OPERATOR_VERSION, CompositionAssetRef,
    EditDocument, Extent, GENERATIVE_BACKGROUND_OBJECT_KIND, GENERATIVE_EXPANSION_OBJECT_KIND,
    GENERATIVE_LAYER_ASSET_BUILTIN, GENERATIVE_OBJECT_INTERPRETATION, GenerativeBinding,
    GenerativeExpansion, GenerativeOrigin, GenerativePatchData, GenerativeSegment, ImagingSnapshot,
    LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource, RenderPlan,
    RenderTarget,
};
use lumicraft_io::Srgb8;

const PRICING: GenerativePricing = GenerativePricing {
    currency: "USD",
    image_input_usd_per_million: 8.0,
    image_input_cached_usd_per_million: 2.0,
    image_output_usd_per_million: 30.0,
    text_input_usd_per_million: 5.0,
    text_input_cached_usd_per_million: 1.25,
    note: "按 token 计费；已被服务处理的失败请求可能计费。估算只作上限参考，实际以服务账单为准。",
};

const BILLING_SUBJECT: &str = "用户自己的 OpenAI API 账户（按量计费）";
const DATA_USE: &str = "OpenAI API 数据默认不用于训练；输入与输出所有权归用户。";
const RETENTION: &str =
    "滥用监控日志通常留存不超过 30 天；符合条件的账户可申请零数据留存，以账号条款为准。";
const PROVENANCE: &str = "服务返回图像携带 C2PA 内容凭证与 SynthID 水印；本机保存生成对象记录，重新编码后的成片不能保留原签名容器。";

fn supported_model(model: &str) -> &'static str {
    GENERATIVE_MODELS
        .iter()
        .copied()
        .find(|candidate| *candidate == model)
        .unwrap_or(GENERATIVE_MODEL_DEFAULT)
}

fn error(code: &str) -> ServiceError {
    ServiceError::Generative(code.to_string())
}

fn draft_view(draft: &DraftRuntime) -> GenerativeDraftView {
    GenerativeDraftView {
        draft_id: draft.id,
        operation: draft.operation,
        description: draft.description.clone(),
        prompt: draft.package.prompt.clone(),
        baseline_revision: draft.baseline_revision,
        activation: draft.activation,
        confirmation_token: draft.confirmation,
        confirmed: draft.confirmed,
        send: draft.package.summary.clone(),
        status: status_view(draft),
    }
}

fn status_view(draft: &DraftRuntime) -> DraftStatusView {
    let (phase, request_id, error_code, note, can_cancel, can_query, can_retry) = match &draft
        .submission
    {
        SubmissionPhase::Prepared => (
            "prepared",
            String::new(),
            None,
            "核对上述内容后确认发送。".to_string(),
            false,
            false,
            false,
        ),
        SubmissionPhase::Submitting { .. } => (
            "submitting",
            draft.request_id.clone(),
            None,
            "已提交，正在等待服务返回…".to_string(),
            true,
            false,
            false,
        ),
        SubmissionPhase::Unknown {
            code,
            request_id,
            can_query,
            ..
        } => (
            "unknown",
            request_id.clone(),
            Some(code.clone()),
            "接单状态未知：请求可能已受理并计费；可查询已知请求、取消本机等待，或重新确认后重试。"
                .to_string(),
            true,
            *can_query && !request_id.is_empty(),
            true,
        ),
        SubmissionPhase::Waiting {
            request_id,
            can_query,
        } => (
            "waiting",
            request_id.clone(),
            None,
            "服务仍在处理同一请求，可稍后再次查询。".to_string(),
            true,
            *can_query && !request_id.is_empty(),
            false,
        ),
        SubmissionPhase::Failed { code, request_id } => (
            "failed",
            request_id.clone(),
            Some(code.clone()),
            format!("生成失败（{code}）；未采用任何像素，可重新确认后重试。"),
            false,
            false,
            true,
        ),
        SubmissionPhase::Cancelled {
            request_id,
            remote_cancelled,
        } => (
            "cancelled",
            request_id.clone(),
            None,
            if *remote_cancelled {
                "已取消，远端确认已取消。".to_string()
            } else {
                "已取消本机等待；远端可能已受理并计费，无法保证取消与留存。".to_string()
            },
            false,
            false,
            true,
        ),
        SubmissionPhase::Candidate { request_id } => (
            "candidate",
            request_id.clone(),
            None,
            "候选已取回，可核对预览后决定是否采用。".to_string(),
            false,
            false,
            false,
        ),
    };
    let blocked = matches!(
        draft.submission,
        SubmissionPhase::Submitting { .. } | SubmissionPhase::Candidate { .. }
    );
    DraftStatusView {
        phase,
        can_confirm: draft.confirmation.is_some() && !blocked,
        can_cancel,
        can_query,
        can_retry,
        request_id,
        note,
        error_code,
        candidate_ready: matches!(draft.submission, SubmissionPhase::Candidate { .. })
            && draft.candidate_bytes.is_some(),
        candidate_revision: draft.candidate_revision,
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeAdoptView {
    pub patch_id: String,
    pub object_id: String,
    pub content_id: String,
    pub revision: u64,
    pub description: String,
}

/// 采用生成背景后的回执：档库对象、背景层 ID、是否替换旧底与停用的旧匹配行。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeBackgroundAdoptView {
    pub object_id: String,
    pub content_id: String,
    pub background_node_id: u64,
    pub replaced: bool,
    pub disabled_matches: Vec<u64>,
    pub revision: u64,
    pub description: String,
}

/// 采用扩图后的回执：档库对象、最终画幅与原画面偏移、接缝与是否替换旧扩展。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeExpansionAdoptView {
    pub object_id: String,
    pub content_id: String,
    pub original_width: u32,
    pub original_height: u32,
    pub final_width: u32,
    pub final_height: u32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
    pub inner_seam: u32,
    pub replaced: bool,
    pub revision: u64,
    pub description: String,
}

/// 空间关系变更后受影响的已启用生成项（采用确认前供界面提示）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativePlacementConflict {
    /// `patch` 或 `expansion`。
    pub kind: String,
    pub id: String,
    pub object_id: String,
}

struct StateToken {
    activation: u64,
    variant_id: String,
    revision: u64,
    has_draft: bool,
    /// 当前会话原片内容摘要（来源身份；方案 ID 可为空时的精确来源判定依据）。
    source_hex: String,
}

impl EditorService {
    /// 解析快照中的生成段并读取已核对的补片对象；缺件、损坏或内容不符 fail closed。
    ///
    /// # Errors
    ///
    /// 存档未接入、对象缺失／损坏、内容摘要或形状不符或段非法。
    pub(crate) fn resolve_generative_binding(
        &self,
        snapshot: &ImagingSnapshot,
    ) -> Result<Option<GenerativeBinding>, ServiceError> {
        let Some(segment) = snapshot.generative.as_ref() else {
            return Ok(None);
        };
        segment.validate().map_err(|_| error("segment_invalid"))?;
        if segment.is_empty() {
            return Ok(None);
        }
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let source_hex = snapshot.source.as_hex();
        let mapping_key = lumicraft_core::placement_mapping_key(
            snapshot.framing,
            snapshot.crop,
            snapshot.frame_extras.as_ref(),
        );
        let layer_key = lumicraft_core::placement_layer_key(snapshot.layer_composition.as_ref());
        let mut patches = Vec::with_capacity(segment.patches.len());
        let mut placement_valid = Vec::with_capacity(segment.patches.len());
        for patch in &segment.patches {
            let placed = patch.basis.matches(
                source_hex,
                patch.basis.o_width,
                patch.basis.o_height,
                &mapping_key,
                &layer_key,
            );
            placement_valid.push(placed);
            if !patch.enabled || !placed {
                patches.push(None);
                continue;
            }
            let stored = archive
                .load_generative_object(&patch.object_id)
                .map_err(|_| error("object_corrupt"))?
                .ok_or_else(|| error("object_missing"))?;
            if stored.meta.kind != "patch"
                || stored.meta.width != patch.rect.width
                || stored.meta.height != patch.rect.height
                || stored.meta.content_id != patch.content_id
            {
                return Err(error("object_mismatch"));
            }
            patches.push(Some(GenerativePatchData {
                width: stored.meta.width,
                height: stored.meta.height,
                samples: stored.samples.into(),
            }));
        }
        let mut expansion = None;
        let mut expansion_placement_valid = true;
        if let Some(item) = segment.expansion.as_ref() {
            let placed = item.basis.matches(
                source_hex,
                item.basis.o_width,
                item.basis.o_height,
                &mapping_key,
                &layer_key,
            );
            expansion_placement_valid = placed;
            if item.enabled && placed {
                let (final_w, final_h) =
                    item.final_size().ok_or_else(|| error("expansion_size"))?;
                let stored = archive
                    .load_generative_object(&item.object_id)
                    .map_err(|_| error("object_corrupt"))?
                    .ok_or_else(|| error("object_missing"))?;
                if stored.meta.kind != GENERATIVE_EXPANSION_OBJECT_KIND
                    || stored.meta.width != final_w
                    || stored.meta.height != final_h
                    || stored.meta.content_id != item.content_id
                {
                    return Err(error("object_mismatch"));
                }
                expansion = Some(GenerativePatchData {
                    width: stored.meta.width,
                    height: stored.meta.height,
                    samples: stored.samples.into(),
                });
            }
        }
        Ok(Some(GenerativeBinding {
            segment: segment.clone(),
            patches,
            expansion,
            placement_valid,
            expansion_placement_valid,
        }))
    }

    /// 把已核对的生成补片数据装配进编译计划；不改计划身份与目标。
    ///
    /// # Errors
    ///
    /// 见 [`Self::resolve_generative_binding`]。
    pub(crate) fn with_generative_binding(
        &self,
        plan: RenderPlan,
        snapshot: &ImagingSnapshot,
    ) -> Result<RenderPlan, ServiceError> {
        let binding = self.resolve_generative_binding(snapshot)?;
        Ok(plan.with_generative(binding))
    }

    /// 当前确认作品里因空间关系变更而将停用的生成项。
    ///
    /// # Errors
    ///
    /// 未打开作品、无会话或几何不可计算。
    pub fn generative_placement_conflicts(
        &self,
    ) -> Result<Vec<GenerativePlacementConflict>, ServiceError> {
        let (session, document) = {
            let state = crate::lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (session, ledger.confirmed().clone())
        };
        Self::generative_placement_conflicts_for(&session, &document)
    }

    /// 对一份候选文档列出将因空间关系失配而停用的生成项（不改文档）。
    ///
    /// # Errors
    ///
    /// 未打开作品、无会话或几何不可计算。
    pub fn generative_placement_conflicts_for_document(
        &self,
        document: &EditDocument,
    ) -> Result<Vec<GenerativePlacementConflict>, ServiceError> {
        let session = {
            let state = crate::lock(&self.state)?;
            Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?)
        };
        Self::generative_placement_conflicts_for(&session, document)
    }

    /// 预检一次空间依据变更（裁剪、取景、附加构图、层序）将影响的已采用生成项；不提交、不写历史。
    ///
    /// # Errors
    ///
    /// 未打开作品、无会话或候选文档几何不可计算。
    pub fn generative_placement_conflicts_for_change(
        &self,
        change: &GenerativeSpatialChange,
    ) -> Result<Vec<GenerativePlacementConflict>, ServiceError> {
        let (session, mut document) = {
            let state = crate::lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (session, ledger.confirmed().clone())
        };
        apply_spatial_change(&mut document, change);
        Self::generative_placement_conflicts_for(&session, &document)
    }

    /// 已采用生成项的本机停用、启用或移除（一步历史，可撤销；不删除受保护对象）。
    ///
    /// # Errors
    ///
    /// 无会话、目标不存在、操作不受支持或保存被拒。
    pub fn generative_adopted_update(
        &self,
        req: &GenerativeAdoptedUpdate,
    ) -> Result<GenerativeAdoptedUpdateView, ServiceError> {
        let mut doc = self.document().ok_or(ServiceError::NoSession)?;
        let target = apply_adopted_update_to_document(&mut doc, req)?;
        let patch = match target {
            AdoptedTarget::Generative => {
                crate::gesture::EditPatch::Generative(doc.generative.clone())
            }
            AdoptedTarget::LayerComposition => {
                crate::gesture::EditPatch::LayerComposition(doc.layer_composition.clone())
            }
        };
        self.apply_implicit_patches(&[patch])?;
        let snapshot = self.commit()?;
        Ok(GenerativeAdoptedUpdateView {
            kind: req.kind.clone(),
            id: req.id.clone(),
            action: req.action.clone(),
            revision: snapshot.revision,
            render_generation: self.render_generation().unwrap_or_default(),
            document: self.document().unwrap_or_default(),
        })
    }

    /// 一次确认内提交空间依据变更并随同停用受影响的已采用项；一步历史，整体可撤销。
    ///
    /// `disable` 必须与预检冲突一一对应；有冲突而未确认停用，或停用项与冲突不符时拒绝提交。
    ///
    /// # Errors
    ///
    /// 无会话、存在未确认的受影响项、目标不存在或保存被拒。
    pub fn generative_commit_spatial_change(
        &self,
        req: &GenerativeSpatialCommit,
    ) -> Result<GenerativeAdoptedUpdateView, ServiceError> {
        let change = GenerativeSpatialChange::from(req);
        let (session, mut next) = {
            let state = crate::lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (session, ledger.confirmed().clone())
        };
        apply_spatial_change(&mut next, &change);
        let conflicts = Self::generative_placement_conflicts_for(&session, &next)?;
        if req.disable.len() != conflicts.len() {
            return Err(error("adopted_conflict"));
        }
        for item in &req.disable {
            if item.action != "disable"
                || !conflicts
                    .iter()
                    .any(|conflict| conflict.kind == item.kind && conflict.id == item.id)
            {
                return Err(error("adopted_conflict"));
            }
        }
        let mut touched_generative = false;
        let mut touched_layers = false;
        for item in &req.disable {
            match apply_adopted_update_to_document(&mut next, item)? {
                AdoptedTarget::Generative => touched_generative = true,
                AdoptedTarget::LayerComposition => touched_layers = true,
            }
        }
        let mut patches = Vec::new();
        if let Some(framing) = change.framing {
            patches.push(crate::gesture::EditPatch::Framing(framing));
        }
        if let Some(crop) = &change.crop {
            patches.push(crate::gesture::EditPatch::Crop(*crop));
        }
        if let Some(extras) = &change.frame_extras {
            patches.push(crate::gesture::EditPatch::FrameExtras(extras.clone()));
        }
        if touched_layers || change.layer_composition.is_some() {
            patches.push(crate::gesture::EditPatch::LayerComposition(
                next.layer_composition.clone(),
            ));
        }
        if touched_generative {
            patches.push(crate::gesture::EditPatch::Generative(
                next.generative.clone(),
            ));
        }
        self.apply_implicit_patches(&patches)?;
        let snapshot = self.commit()?;
        Ok(GenerativeAdoptedUpdateView {
            kind: "spatial".to_string(),
            id: req
                .disable
                .iter()
                .map(|item| format!("{}:{}", item.kind, item.id))
                .collect::<Vec<_>>()
                .join(","),
            action: "commit".to_string(),
            revision: snapshot.revision,
            render_generation: self.render_generation().unwrap_or_default(),
            document: self.document().unwrap_or_default(),
        })
    }

    fn apply_implicit_patches(
        &self,
        patches: &[crate::gesture::EditPatch],
    ) -> Result<(), ServiceError> {
        let mut state = crate::lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let draft = ledger.apply_implicit(patches)?;
        state.draft = draft.global.clone();
        Ok(())
    }

    fn generative_placement_conflicts_for(
        session: &crate::Session,
        document: &EditDocument,
    ) -> Result<Vec<GenerativePlacementConflict>, ServiceError> {
        let Some(segment) = document.generative.as_ref() else {
            return Ok(Vec::new());
        };
        let extent = session.source.effective_size;
        let source = Extent::new(extent.0, extent.1);
        let geometry = if document.crop.is_some() {
            lumicraft_core::FrameGeometry::new_extras(
                source,
                document.framing,
                document.crop,
                document.frame_extras.clone(),
            )
        } else {
            lumicraft_core::FrameGeometry::grid_of_extras(
                source,
                document.framing,
                document.frame_extras.clone(),
            )
        }
        .map_err(ServiceError::Document)?;
        let output = geometry.output();
        let source_hex = session.source.identity.as_hex();
        let mapping_key = lumicraft_core::placement_mapping_key(
            document.framing,
            document.crop,
            document.frame_extras.as_ref(),
        );
        let layer_key = lumicraft_core::placement_layer_key(document.layer_composition.as_ref());
        let matches = |basis: &lumicraft_core::PlacementBasis| {
            basis.matches(
                &source_hex,
                output.width,
                output.height,
                &mapping_key,
                &layer_key,
            )
        };
        let mut conflicts = Vec::new();
        for patch in &segment.patches {
            if patch.enabled && !matches(&patch.basis) {
                conflicts.push(GenerativePlacementConflict {
                    kind: "patch".to_string(),
                    id: patch.id.clone(),
                    object_id: patch.object_id.clone(),
                });
            }
        }
        if let Some(expansion) = segment.expansion.as_ref()
            && expansion.enabled
            && !matches(&expansion.basis)
        {
            conflicts.push(GenerativePlacementConflict {
                kind: "expansion".to_string(),
                id: "expansion".to_string(),
                object_id: expansion.object_id.clone(),
            });
        }
        Ok(conflicts)
    }

    /// 整体替换当前方案的生成段（草稿链内，确认提交时成长一步历史）。
    /// 停用项与数据保留由段自身携带；采用路径在后续任务接入。
    ///
    /// # Errors
    ///
    /// 段不合法、无会话或账本拒绝。
    pub fn set_generative_segment(
        &self,
        segment: Option<GenerativeSegment>,
    ) -> Result<(), ServiceError> {
        if let Some(segment) = segment.as_ref() {
            segment
                .validate()
                .map_err(|_| ServiceError::Document(lumicraft_core::DocumentError::Malformed))?;
        }
        let mut state = crate::lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let draft = ledger.apply_implicit(&[crate::gesture::EditPatch::Generative(segment)])?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// 安装凭据存储（桌面层接系统钥匙串）。安装本身不读取或验证凭据。
    pub fn set_generative_credential_store(&self, store: Arc<dyn CredentialStore>) {
        if let Ok(mut runtime) = crate::lock(&self.generative) {
            runtime.credential = Some(store);
        }
    }

    /// 安装结果传输。安装本身不联网。
    pub fn set_generative_transport(&self, transport: Arc<dyn GenerativeTransport>) {
        if let Ok(mut runtime) = crate::lock(&self.generative) {
            runtime.transport = Some(transport);
        }
    }

    /// 当前生成式确认代次；停用、改凭据或移除凭据会推进它。
    ///
    /// # Errors
    ///
    /// 运行时锁损坏。
    pub fn generative_confirmation_epoch(&self) -> Result<u64, ServiceError> {
        Ok(crate::lock(&self.generative)?.confirm_epoch)
    }

    /// 后台线程已回执（待落定或已落定）的累计条数；供测试等待回执落地。
    ///
    /// # Errors
    ///
    /// 运行时锁损坏。
    pub fn generative_last_completed_attempt(&self) -> Result<u64, ServiceError> {
        Ok(crate::lock(&self.generative)?.last_completed_attempt)
    }

    /// 是否已安装凭据接口；不读取凭据。
    #[must_use]
    pub fn has_generative_credential_store(&self) -> bool {
        crate::lock(&self.generative).is_ok_and(|runtime| runtime.credential.is_some())
    }

    /// 是否已安装结果传输；不联网。
    #[must_use]
    pub fn has_generative_transport(&self) -> bool {
        crate::lock(&self.generative).is_ok_and(|runtime| runtime.transport.is_some())
    }

    /// 偏好视图：选中服务的启用状态、密钥侧状态与逐操作可用性。只在用户打开偏好时调用。
    ///
    /// # Errors
    ///
    /// 存档未接入、SQL 失败或运行时锁损坏。
    pub fn generative_preferences(&self) -> Result<GenerativePreferenceView, ServiceError> {
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        self.settle_generative_outcomes();
        let config = archive.generative_config(GENERATIVE_SERVICE)?.unwrap_or(
            crate::archive::GenerativeConfigRecord {
                service: GENERATIVE_SERVICE.to_string(),
                enabled: false,
                model: GENERATIVE_MODEL_DEFAULT.to_string(),
                updated_at: 0,
            },
        );
        let (store, offline, credential_invalid_observed) = {
            let runtime = crate::lock(&self.generative)?;
            (
                runtime.credential.clone(),
                runtime.network_offline,
                runtime.credential_invalid,
            )
        };
        let (configured, credential_reason) = match store {
            None => (false, Some("credential_store_unavailable")),
            Some(store) => match store.load() {
                Ok(Some(secret)) if !secret.trim().is_empty() => (true, None),
                Ok(_) => (false, Some("credential_missing")),
                Err(_) => (false, Some("credential_unavailable")),
            },
        };
        let credential_invalid = configured && credential_invalid_observed;
        // 优先级：主动停用 → 缺/失效凭据 → 已观察到的离线 → 可用。
        let operation_reason = if !config.enabled {
            Some("disabled")
        } else if !configured {
            Some(credential_reason.unwrap_or("credential_missing"))
        } else if credential_invalid {
            Some("credential_invalid")
        } else if offline {
            Some("offline")
        } else {
            None
        };
        let operations = GenerativeOperation::ALL
            .iter()
            .map(|operation| OperationAvailability {
                operation: *operation,
                available: operation_reason.is_none(),
                reason: operation_reason,
            })
            .collect();
        Ok(GenerativePreferenceView {
            service: GENERATIVE_SERVICE,
            provider: GENERATIVE_PROVIDER,
            enabled: config.enabled,
            configured,
            model: supported_model(&config.model),
            credential_reason,
            offline,
            credential_invalid,
            operations,
            pricing: PRICING,
            billing_subject: BILLING_SUBJECT,
            data_use: DATA_USE,
            retention: RETENTION,
            provenance: PROVENANCE,
            updated_at: config.updated_at,
        })
    }

    /// 启停外部服务；停用时推进确认代次。
    ///
    /// # Errors
    ///
    /// 存档未接入、SQL 失败或运行时锁损坏。
    pub fn generative_set_enabled(
        &self,
        enabled: bool,
    ) -> Result<GenerativePreferenceView, ServiceError> {
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        archive.set_generative_config(GENERATIVE_SERVICE, enabled, GENERATIVE_MODEL_DEFAULT)?;
        if !enabled {
            crate::lock(&self.generative)?.bump_epoch();
            // 停用使草稿与确认失效；生成候选呈现槽一并清除。
            self.clear_generative_present(None);
        }
        self.generative_preferences()
    }

    /// 保存或更新 API 密钥到凭据存储，并推进确认代次。
    ///
    /// # Errors
    ///
    /// 密钥格式不合法、凭据存储不可用／写入失败或运行时锁损坏。
    pub fn generative_set_credential(
        &self,
        raw: &str,
    ) -> Result<GenerativePreferenceView, ServiceError> {
        let key =
            validate_api_key(raw).map_err(|code| ServiceError::Generative(code.to_string()))?;
        // 保存凭据与推进确认代次在同一运行时锁内完成，避免确认在改键期间用旧代次接纳。
        {
            let mut runtime = crate::lock(&self.generative)?;
            let store = runtime.credential.clone().ok_or_else(|| {
                ServiceError::Generative("credential_store_unavailable".to_string())
            })?;
            store
                .save(&key)
                .map_err(|code| ServiceError::Generative(code.to_string()))?;
            runtime.credential_invalid = false;
            runtime.bump_epoch();
        }
        // 换凭据使草稿与确认失效；生成候选呈现槽一并清除。
        self.clear_generative_present(None);
        self.generative_preferences()
    }

    /// 移除已保存的 API 密钥，并推进确认代次；已采用结果不受影响。
    ///
    /// # Errors
    ///
    /// 凭据存储不可用／删除失败或运行时锁损坏。
    pub fn generative_remove_credential(&self) -> Result<GenerativePreferenceView, ServiceError> {
        {
            let mut runtime = crate::lock(&self.generative)?;
            let store = runtime.credential.clone().ok_or_else(|| {
                ServiceError::Generative("credential_store_unavailable".to_string())
            })?;
            store
                .remove()
                .map_err(|code| ServiceError::Generative(code.to_string()))?;
            runtime.credential_invalid = false;
            runtime.bump_epoch();
        }
        // 移除凭据使草稿与确认失效；生成候选呈现槽一并清除。
        self.clear_generative_present(None);
        self.generative_preferences()
    }

    /// 受限结果下载：先核验链接，再由传输层执行并校验响应。
    ///
    /// # Errors
    ///
    /// 链接未核验、传输未安装、网络或响应校验失败。
    pub fn generative_download_result(&self, url: &str) -> Result<Vec<u8>, ServiceError> {
        validate_result_url(url).map_err(|code| ServiceError::Generative(code.to_string()))?;
        let transport = crate::lock(&self.generative)?
            .transport
            .clone()
            .ok_or_else(|| ServiceError::Generative("transport_unavailable".to_string()))?;
        transport.download(url)
    }

    /// 建立或替换当前草稿：从当前确认作品提取发送包并冻结，返回预览摘要与一次性确认令牌。
    /// 任何新准备都会先使旧草稿与旧确认失效；失败不保留旧草稿。
    ///
    /// # Errors
    ///
    /// 服务停用、缺凭据、未打开作品或存在未确认草稿、遮罩／描述／扩图非法或渲染失败。
    #[allow(clippy::too_many_lines)]
    pub fn generative_draft_prepare(
        &self,
        input: GenerativeDraftInput,
    ) -> Result<GenerativeDraftView, ServiceError> {
        // V4-24：新准备前先落定已接纳任务的迟到回执；旧待结算项不随新草稿清空丢失。
        self.settle_generative_outcomes();
        // 新准备替换旧草稿：旧的生成候选呈现槽一并失效。
        self.clear_generative_present(None);
        let (epoch, prepare_seq, archive_epoch) = {
            let mut runtime = crate::lock(&self.generative)?;
            runtime.draft = None;
            runtime.prepare_seq = runtime.prepare_seq.wrapping_add(1);
            (
                runtime.confirm_epoch,
                runtime.prepare_seq,
                self.archive_epoch.load(Ordering::SeqCst),
            )
        };
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let config = archive.generative_config(GENERATIVE_SERVICE)?;
        if !config.is_some_and(|config| config.enabled) {
            return Err(error("disabled"));
        }
        let store = crate::lock(&self.generative)?
            .credential
            .clone()
            .ok_or_else(|| error("credential_store_unavailable"))?;
        match store.load() {
            Ok(Some(secret)) if !secret.trim().is_empty() => {}
            Ok(_) => return Err(error("credential_missing")),
            Err(code) => return Err(error(code)),
        }

        let (session, document, revision, activation, variant_id, source_hex) = {
            let state = crate::lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.has_draft() {
                return Err(error("uncommitted_draft"));
            }
            let source_hex = session.source.identity.as_hex();
            (
                session,
                ledger.confirmed().clone(),
                ledger.revision(),
                state.activation_id,
                state
                    .variant
                    .as_ref()
                    .map(|variant| variant.variant_id.clone())
                    .unwrap_or_default(),
                source_hex,
            )
        };

        let (work_size, work, pre_expansion): ((u32, u32), Option<Srgb8>, Option<EditDocument>) =
            if input.operation == GenerativeOperation::Background {
                let snapshot =
                    lumicraft_io::snapshot_with_document(&session.source, &document, revision);
                let extent = Extent::new(
                    session.source.effective_size.0,
                    session.source.effective_size.1,
                );
                let output = snapshot.geometry(extent)?.output();
                ((output.width, output.height), None, None)
            } else {
                // 局部补片与扩图请求都读取扩展前的 O 画面（已含当前补片）。
                let pre = document_without_expansion(&document);
                let rendered = self.render_document_preview(
                    &session,
                    &pre,
                    revision,
                    RenderTarget::Full,
                    &[],
                    None,
                    None,
                )?;
                ((rendered.width, rendered.height), Some(rendered), Some(pre))
            };

        let decode = |value: Option<&str>| -> Result<Option<LocalMaskData>, ServiceError> {
            match value {
                Some(encoded) if input.operation != GenerativeOperation::Background => {
                    crate::generative_package::decode_mask_png_base64(encoded, work_size)
                        .map(Some)
                        .map_err(error)
                }
                _ => Ok(None),
            }
        };
        let mut target_mask = decode(input.mask_png_base64.as_deref())?;
        let mut protect_mask = decode(input.protect_png_base64.as_deref())?;
        // V4-24/1.2：套索／画笔／保护形状与已确认蒙版选区按同一口径栅格化为 O 网格蒙版。
        if input.target_shape.is_some()
            || input.protect_shape.is_some()
            || input.target_mask_id.is_some()
        {
            if !matches!(
                input.operation,
                GenerativeOperation::Erase | GenerativeOperation::Replace
            ) {
                return Err(error("shape_unsupported"));
            }
            let pre = pre_expansion
                .as_ref()
                .ok_or_else(|| error("work_missing"))?;
            let source_size = session.source.effective_size;
            let snapshot = lumicraft_io::snapshot_with_document(&session.source, pre, revision);
            let ranges =
                crate::manual_mask_range::resolve_range_bindings(self, &snapshot, source_size)?;
            let basis_for_expansion = placement_basis(&session, pre, work_size);
            let expansion = active_expansion_pixels(&document, &basis_for_expansion);
            let refine = lumicraft_core::CoverageRefine::default();
            if let Some(shape) = input.target_shape.as_ref() {
                let mask = crate::generative_mask::rasterize_shape(
                    &crate::generative_mask::ShapeRaster {
                        shape,
                        refine: &refine,
                        bindings: &ranges,
                    },
                    work_size,
                    input.shape_frame.as_ref(),
                    expansion,
                )
                .map_err(error)?;
                target_mask = Some(crate::generative_mask::merge_masks(target_mask, mask));
            }
            if let Some(shape) = input.protect_shape.as_ref() {
                let mask = crate::generative_mask::rasterize_shape(
                    &crate::generative_mask::ShapeRaster {
                        shape,
                        refine: &refine,
                        bindings: &ranges,
                    },
                    work_size,
                    input.shape_frame.as_ref(),
                    expansion,
                )
                .map_err(error)?;
                protect_mask = Some(crate::generative_mask::merge_masks(protect_mask, mask));
            }
            if let Some(mask_id) = input.target_mask_id {
                let geometry = crate::mask_overlay::frame_geometry_of(pre, source_size)?;
                let person = crate::person::resolve_person_attachment(self, &snapshot)?;
                let warp = crate::warp::resolve_warp_attachment(
                    self,
                    &snapshot,
                    pre.warp.as_ref(),
                    person.as_ref(),
                )?;
                let deform = lumicraft_core::DeformField::with_ranges(
                    warp.as_ref().map(|attachment| &attachment.binding),
                    pre.refine.as_ref(),
                    &ranges,
                )
                .map_err(|_| ServiceError::Fault("mask.deform"))?;
                let compiled =
                    lumicraft_core::CompiledMasks::compile(snapshot.manual_masks.as_ref(), &ranges);
                let index = compiled
                    .iter()
                    .position(|mask| mask.id() == mask_id)
                    .ok_or_else(|| error("mask_selection_missing"))?;
                let mask = crate::generative_mask::rasterize_source_weight(
                    work_size,
                    &geometry,
                    deform.is_effective().then_some(&deform),
                    source_size,
                    |x, y| compiled.weight_at(index, x, y),
                );
                target_mask = Some(crate::generative_mask::merge_masks(target_mask, mask));
            }
        }
        let blend_radius = match input.blend_radius {
            Some(radius) if radius > MAX_BLEND_RADIUS => return Err(error("blend_radius_range")),
            Some(radius) => radius,
            None => DEFAULT_BLEND_RADIUS,
        };
        let expand = input.expand.unwrap_or_default();
        let inner_seam = input.inner_seam.unwrap_or(0);
        let basis = placement_basis(&session, &document, work_size);
        if input.operation == GenerativeOperation::Background {
            validate_background_subject(&document, input.subject_node_id, true)?;
        }
        let package = prepare_send_package(PackageInput {
            operation: input.operation,
            description: &input.description,
            work: work.as_ref(),
            work_size,
            target_mask,
            protect_mask,
            blend_radius,
            expand,
            inner_seam,
        })
        .map_err(error)?;

        // 成像完成后复查：仍属本次准备、当前照片/版本/修订未变且档库未切换才发布。
        let latest = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        if runtime.confirm_epoch != epoch
            || runtime.prepare_seq != prepare_seq
            || self.archive_epoch.load(Ordering::SeqCst) != archive_epoch
            || latest.activation != activation
            || latest.variant_id != variant_id
            || latest.revision != revision
            || latest.has_draft
        {
            return Err(ServiceError::Stale("generative_draft"));
        }
        let id = runtime.next_draft();
        let token = runtime.next_confirm_token();
        let draft = DraftRuntime {
            id,
            activation,
            variant_id,
            baseline_revision: revision,
            epoch,
            operation: input.operation,
            description: input.description.trim().to_string(),
            package,
            confirmation: Some(token),
            confirmed: false,
            subject_node_id: input.subject_node_id,
            mask_object_id: input.mask_object_id,
            basis,
            submission: SubmissionPhase::Prepared,
            attempt_seq: 0,
            cancel: None,
            candidate_bytes: None,
            request_id: String::new(),
            candidate_revision: 0,
            edge_feather: 0,
            archive_epoch,
            task_id: 0,
            source_hex,
        };
        let view = draft_view(&draft);
        runtime.draft = Some(draft);
        Ok(view)
    }

    /// 读取当前草稿视图；草稿因切图、切版、改编辑、停用或改凭据失效时清除并返回过期。
    ///
    /// # Errors
    ///
    /// 无草稿、过期或服务状态锁损坏。
    pub fn generative_draft_view(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeDraftView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
        runtime
            .draft
            .as_ref()
            .map(draft_view)
            .ok_or(ServiceError::Stale("generative_draft"))
    }

    /// 实际编码发送用的图像 PNG（纯文本背景无图像）。
    ///
    /// # Errors
    ///
    /// 草稿过期或本操作没有发送图像。
    pub fn generative_draft_preview_image(&self, draft_id: u64) -> Result<Vec<u8>, ServiceError> {
        self.generative_preview_bytes(draft_id, true)
    }

    /// 实际编码发送用的蒙版 PNG（透明处为生成区）。
    ///
    /// # Errors
    ///
    /// 草稿过期或本操作没有发送蒙版。
    pub fn generative_draft_preview_mask(&self, draft_id: u64) -> Result<Vec<u8>, ServiceError> {
        self.generative_preview_bytes(draft_id, false)
    }

    /// 已取回的候选图像字节（PNG）；只在候选阶段可读。
    ///
    /// # Errors
    ///
    /// 草稿过期、尚未取回候选或候选不在当前草稿。
    pub fn generative_candidate_image(&self, draft_id: u64) -> Result<Vec<u8>, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
        let draft = runtime
            .draft
            .as_ref()
            .ok_or(ServiceError::Stale("generative_draft"))?;
        if !matches!(draft.submission, SubmissionPhase::Candidate { .. }) {
            return Err(error("no_candidate"));
        }
        draft
            .candidate_bytes
            .clone()
            .ok_or_else(|| error("no_candidate"))
    }

    fn generative_preview_bytes(
        &self,
        draft_id: u64,
        image: bool,
    ) -> Result<Vec<u8>, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
        let Some(draft) = runtime.draft.as_ref() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        let bytes = if image {
            draft.package.image_png.as_ref()
        } else {
            draft.package.mask_png.as_ref()
        };
        bytes.cloned().ok_or_else(|| {
            error(if image {
                "no_send_image"
            } else {
                "no_send_mask"
            })
        })
    }

    /// 取消尚未使用的发送确认：清除确认令牌，保留冻结包以便重新准备核对；不结束已提交请求。
    ///
    /// # Errors
    ///
    /// 草稿不存在或已过期。
    pub fn generative_draft_cancel_confirmation(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeDraftView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
        let Some(draft) = runtime.draft.as_mut() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        if !matches!(
            draft.submission,
            SubmissionPhase::Submitting { .. } | SubmissionPhase::Candidate { .. }
        ) {
            draft.confirmation = None;
            draft.confirmed = false;
        }
        Ok(draft_view(draft))
    }

    /// 修边当前候选（不重新请求）：补片调整融合半径/边缘羽化，扩图调整内侧接缝。
    /// 参数变化推进候选代次，使旧预览帧不能采用。
    ///
    /// # Errors
    ///
    /// 草稿过期、尚无候选、该操作不支持修边或参数越界。
    pub fn generative_draft_trim(
        &self,
        draft_id: u64,
        trim: GenerativeTrimInput,
    ) -> Result<GenerativeDraftView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
        let Some(draft) = runtime.draft.as_mut() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        if !matches!(draft.submission, SubmissionPhase::Candidate { .. }) {
            return Err(error("no_candidate"));
        }
        let mut changed = false;
        match draft.operation {
            GenerativeOperation::Erase | GenerativeOperation::Replace => {
                if trim.inner_seam.is_some() {
                    return Err(error("trim_scope"));
                }
                if let Some(radius) = trim.blend_radius {
                    if radius > MAX_BLEND_RADIUS {
                        return Err(error("blend_radius_range"));
                    }
                    if draft.package.blend_radius != radius {
                        draft.package.blend_radius = radius;
                        changed = true;
                    }
                }
                if let Some(feather) = trim.edge_feather {
                    if feather > lumicraft_core::MAX_GENERATIVE_FEATHER {
                        return Err(error("edge_feather_range"));
                    }
                    if draft.edge_feather != feather {
                        draft.edge_feather = feather;
                        changed = true;
                    }
                }
            }
            GenerativeOperation::Outpaint => {
                if trim.blend_radius.is_some() || trim.edge_feather.is_some() {
                    return Err(error("trim_scope"));
                }
                if let Some(seam) = trim.inner_seam {
                    if seam > MAX_INNER_SEAM {
                        return Err(error("inner_seam_range"));
                    }
                    if draft.package.inner_seam != seam {
                        draft.package.inner_seam = seam;
                        changed = true;
                    }
                }
            }
            GenerativeOperation::Background => return Err(error("trim_scope")),
        }
        if changed {
            draft.candidate_revision = draft.candidate_revision.wrapping_add(1).max(1);
        }
        Ok(draft_view(draft))
    }

    /// 为再次提交重新确认：仅在失败、接单未知或已取消阶段签发新的一次性令牌。
    ///
    /// # Errors
    ///
    /// 草稿不存在、过期、进行中或已有候选，或运行时锁损坏。
    pub fn generative_draft_rearm_confirmation(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeDraftView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
        if matches!(
            runtime.draft.as_ref().map(|draft| &draft.submission),
            Some(SubmissionPhase::Submitting { .. } | SubmissionPhase::Candidate { .. })
        ) {
            return Err(error("confirmation_not_rearmable"));
        }
        let new_token = runtime.next_confirm_token();
        let Some(draft) = runtime.draft.as_mut() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        draft.confirmation = Some(new_token);
        draft.confirmed = false;
        Ok(draft_view(draft))
    }

    /// 丢弃当前草稿（返回其他工具或主动放弃）；未知草稿号幂等成功。
    /// 同时清除该草稿的生成候选呈现槽。
    ///
    /// # Errors
    ///
    /// 运行时锁损坏。
    pub fn generative_draft_discard(&self, draft_id: u64) -> Result<(), ServiceError> {
        let mut runtime = crate::lock(&self.generative)?;
        if runtime
            .draft
            .as_ref()
            .is_some_and(|draft| draft.id == draft_id)
        {
            runtime.draft = None;
        }
        drop(runtime);
        self.clear_generative_present(Some(draft_id));
        Ok(())
    }

    /// V4-24/2.3：读取已接纳任务状态；结算迟到成功／失败，不与活动草稿或新照片混淆。
    /// V4-24/2.4：应用中断后从尝试记录重建的任务标注 interrupted，来源按档库核对。
    ///
    /// # Errors
    ///
    /// 服务状态锁损坏。
    pub fn generative_task_view(&self) -> Result<Option<GenerativeTaskView>, ServiceError> {
        self.settle_generative_outcomes();
        let runtime = crate::lock(&self.generative)?;
        Ok(self.build_generative_task_view(&runtime))
    }

    fn build_generative_task_view(
        &self,
        runtime: &crate::generative::GenerativeRuntime,
    ) -> Option<GenerativeTaskView> {
        let task = runtime.task.as_ref()?;
        let state_token = self.generative_state_token().ok();
        // 运行内任务以激活代次核对来源；中断重建的任务跨越会话，
        // 只按档库、方案身份与修订核对（激活代次不跨会话比较）。
        let source_matches = state_token.is_some_and(|token| {
            !token.has_draft
                && task.archive_epoch == self.archive_epoch.load(Ordering::SeqCst)
                // 稳定来源按已核验原片身份与保存修订核对；方案 ID 只隔离任务/回执，不作为来源身份。
                && task.source_hex == token.source_hex
                && task.baseline_revision == token.revision
                && (task.interrupted || task.activation == token.activation)
        });
        let (phase, request_id, error_code, can_query, can_cancel) = match &task.submission {
            SubmissionPhase::Prepared => ("prepared", String::new(), None, false, false),
            SubmissionPhase::Submitting { .. } => {
                ("submitting", task.request_id.clone(), None, false, true)
            }
            SubmissionPhase::Unknown {
                code,
                request_id,
                can_query,
                ..
            } => (
                "unknown",
                request_id.clone(),
                Some(code.clone()),
                *can_query && !request_id.is_empty(),
                true,
            ),
            SubmissionPhase::Waiting {
                request_id,
                can_query,
            } => (
                "waiting",
                request_id.clone(),
                None,
                *can_query && !request_id.is_empty(),
                true,
            ),
            SubmissionPhase::Failed { code, request_id } => (
                "failed",
                request_id.clone(),
                Some(code.clone()),
                false,
                false,
            ),
            SubmissionPhase::Cancelled { request_id, .. } => {
                ("cancelled", request_id.clone(), None, false, false)
            }
            SubmissionPhase::Candidate { request_id } => {
                ("candidate", request_id.clone(), None, false, false)
            }
        };
        Some(GenerativeTaskView {
            task_id: task.task_id,
            draft_id: runtime
                .draft
                .as_ref()
                .filter(|draft| draft.task_id == task.task_id)
                .map(|draft| draft.id),
            operation: task.operation,
            phase,
            request_id,
            error_code,
            can_query,
            can_cancel,
            candidate_ready: matches!(task.submission, SubmissionPhase::Candidate { .. })
                && task.candidate_bytes.is_some(),
            activation: task.activation,
            variant_id: task.variant_id.clone(),
            baseline_revision: task.baseline_revision,
            source_matches,
            prompt: task.prompt.clone(),
            interrupted: task.interrupted,
            source_path: task.source_path.clone(),
        })
    }

    /// V4-24/2.4：取消已接纳任务的本机等待或放弃未知接单；不保证远端已取消或不计费。
    ///
    /// # Errors
    ///
    /// 任务不存在或当前阶段无可取消请求。
    pub fn generative_task_cancel(&self, task_id: u64) -> Result<GenerativeTaskView, ServiceError> {
        self.settle_generative_outcomes();
        let mut runtime = crate::lock(&self.generative)?;
        let Some(task) = runtime.task.as_mut().filter(|task| task.task_id == task_id) else {
            return Err(error("task_missing"));
        };
        match &task.submission {
            SubmissionPhase::Submitting { .. }
            | SubmissionPhase::Unknown { .. }
            | SubmissionPhase::Waiting { .. } => {
                if let Some(cancel) = task.cancel.as_ref() {
                    cancel.store(true, Ordering::SeqCst);
                }
                task.cancel = None;
                task.submission = SubmissionPhase::Cancelled {
                    request_id: task.request_id.clone(),
                    remote_cancelled: false,
                };
                task.recorded_status = None;
            }
            _ => return Err(error("nothing_to_cancel")),
        }
        drop(runtime);
        self.settle_generative_outcomes();
        let runtime = crate::lock(&self.generative)?;
        self.build_generative_task_view(&runtime)
            .ok_or_else(|| error("task_missing"))
    }

    /// V4-24/2.4：按已知服务请求编号查询已接纳任务的结果；不重新提交生成。
    ///
    /// # Errors
    ///
    /// 任务不存在、当前状态没有可查询请求或传输未安装。
    pub fn generative_task_query(&self, task_id: u64) -> Result<GenerativeTaskView, ServiceError> {
        self.settle_generative_outcomes();
        let (request_id, transport) = {
            let runtime = crate::lock(&self.generative)?;
            let Some(task) = runtime.task.as_ref().filter(|task| task.task_id == task_id) else {
                return Err(error("task_missing"));
            };
            let request_id = match &task.submission {
                SubmissionPhase::Unknown {
                    request_id,
                    can_query,
                    ..
                }
                | SubmissionPhase::Waiting {
                    request_id,
                    can_query,
                } if *can_query && !request_id.is_empty() => request_id.clone(),
                _ => return Err(error("query_unavailable")),
            };
            let transport = runtime
                .transport
                .clone()
                .ok_or_else(|| error("transport_unavailable"))?;
            (request_id, transport)
        };
        let outcome = transport.query(&request_id, &|| false);
        let mut runtime = crate::lock(&self.generative)?;
        runtime.observe_query_outcome(&outcome);
        let Some(task) = runtime.task.as_mut().filter(|task| task.task_id == task_id) else {
            return Err(error("task_missing"));
        };
        apply_task_query_outcome(task, outcome, &request_id);
        drop(runtime);
        self.settle_generative_outcomes();
        let runtime = crate::lock(&self.generative)?;
        self.build_generative_task_view(&runtime)
            .ok_or_else(|| error("task_missing"))
    }

    /// 读取已接纳任务的候选图像字节（不依赖当前活动照片）。
    ///
    /// # Errors
    ///
    /// 任务不存在、未到达候选阶段或运行时锁损坏。
    pub fn generative_task_candidate_image(&self, task_id: u64) -> Result<Vec<u8>, ServiceError> {
        self.settle_generative_outcomes();
        let runtime = crate::lock(&self.generative)?;
        let task = runtime
            .task
            .as_ref()
            .filter(|task| task.task_id == task_id)
            .ok_or_else(|| error("task_missing"))?;
        if !matches!(task.submission, SubmissionPhase::Candidate { .. }) {
            return Err(error("no_candidate"));
        }
        task.candidate_bytes
            .clone()
            .ok_or_else(|| error("no_candidate"))
    }

    /// 放弃已接纳任务（不清除已保存编辑，不影响活动草稿以外的照片）。
    /// V4-24：同时删除该任务的尝试记录；记录删除失败时任务保留，可重试。
    ///
    /// # Errors
    ///
    /// 任务记录删除失败或运行时锁损坏。
    pub fn generative_task_discard(&self, task_id: u64) -> Result<(), ServiceError> {
        {
            let mut runtime = crate::lock(&self.generative)?;
            if runtime
                .task
                .as_ref()
                .is_some_and(|task| task.task_id == task_id)
            {
                runtime.task = None;
            }
        }
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        archive
            .delete_generative_attempt(task_id)
            .map_err(ServiceError::Archive)
    }

    /// 消费一次性确认并在后台提交：仅在草稿仍是当前版本、当前修订、未改服务且令牌匹配时成功。
    ///
    /// # Errors
    ///
    /// 确认令牌已被使用、已取消、草稿过期、服务状态改变、缺传输或缺凭据。
    #[allow(clippy::too_many_lines)]
    pub fn generative_send_confirm(
        &self,
        draft_id: u64,
        token: u64,
    ) -> Result<GenerativeConfirmReceipt, ServiceError> {
        self.settle_generative_outcomes();
        let mut runtime = crate::lock(&self.generative)?;
        // V4-24/2.2：先重查当前档库、照片/版本/修订、配置与草稿代次，再消费令牌。
        let archive_epoch_now = self.archive_epoch.load(Ordering::SeqCst);
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let enabled_now = archive
            .generative_config(GENERATIVE_SERVICE)?
            .is_some_and(|config| config.enabled);
        if !enabled_now {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            return Err(error("disabled"));
        }
        let archive_matches = runtime
            .draft
            .as_ref()
            .is_some_and(|draft| draft.archive_epoch == archive_epoch_now);
        if !archive_matches {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            return Err(ServiceError::Stale("generative_confirmation"));
        }
        // 锁内再读一次活动上下文，避免校验期间切图/切版仍被接纳。
        let latest = self.generative_state_token()?;
        if !draft_matches(
            runtime.draft.as_ref(),
            draft_id,
            &latest,
            runtime.confirm_epoch,
        ) {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            return Err(ServiceError::Stale("generative_confirmation"));
        }
        let transport = runtime
            .transport
            .clone()
            .ok_or_else(|| error("transport_unavailable"))?;
        let store = runtime
            .credential
            .clone()
            .ok_or_else(|| error("credential_store_unavailable"))?;
        let api_key = match store.load() {
            Ok(Some(secret)) if !secret.trim().is_empty() => secret,
            Ok(_) => return Err(error("credential_missing")),
            Err(code) => return Err(error(code)),
        };
        let next_task_id = runtime.next_task_id.wrapping_add(1).max(1);
        runtime.next_task_id = next_task_id;
        // 先以只读借用核对草稿阶段与令牌，再做任务槽检查，最后进入确认变更。
        let draft_source = {
            let Some(draft) = runtime.draft.as_ref() else {
                return Err(ServiceError::Stale("generative_confirmation"));
            };
            if matches!(
                draft.submission,
                SubmissionPhase::Submitting { .. } | SubmissionPhase::Candidate { .. }
            ) || draft.confirmation != Some(token)
            {
                return Err(ServiceError::Stale("generative_confirmation"));
            }
            (
                draft.activation,
                draft.variant_id.clone(),
                draft.baseline_revision,
                draft.source_hex.clone(),
            )
        };
        // V4-24/2.4：同一时间只保留一个可继续的生成任务及候选。已有任务来自
        // 另一原片来源时必须先采用或放弃，防止跨照片覆盖任务槽与已落盘尝试
        // 记录；同一原片同一方案的重新生成按设计取代旧候选。
        if let Some(task) = runtime
            .task
            .as_ref()
            .filter(|task| task.submission.is_resumable())
        {
            let same_source =
                task.source_hex == draft_source.3 && task.variant_id == draft_source.1;
            if !same_source {
                return Err(error("task_active"));
            }
        }
        let Some(draft) = runtime.draft.as_mut() else {
            return Err(ServiceError::Stale("generative_confirmation"));
        };
        let attempt = draft.attempt_seq.wrapping_add(1).max(1);
        let task_id = next_task_id;
        // V4-24/2.4：启动传输前落盘「可能已发送」的最小记录；写入失败停在本机
        // 准备阶段（确认令牌未消费，可修复后重新确认），不产生任何外发。
        if archive
            .put_generative_attempt(
                task_id,
                attempt,
                &draft.variant_id,
                draft.baseline_revision,
                &draft.source_hex,
                draft.operation.id(),
                "submitted",
                "",
                false,
                "",
            )
            .is_err()
        {
            return Err(error("attempt_record"));
        }
        draft.attempt_seq = attempt;
        draft.task_id = task_id;
        draft.confirmation = None;
        draft.confirmed = true;
        draft.candidate_bytes = None;
        draft.request_id.clear();
        let cancel = Arc::new(AtomicBool::new(false));
        draft.cancel = Some(Arc::clone(&cancel));
        draft.submission = SubmissionPhase::Submitting { attempt };

        let summary = draft.package.summary.clone();
        let request = GenerativeRequest {
            operation: draft.operation,
            prompt: draft.package.prompt.clone(),
            model: summary.model.to_string(),
            quality: summary.quality.to_string(),
            size: summary.size.clone(),
            image_png: draft.package.image_png.clone(),
            mask_png: draft.package.mask_png.clone(),
            api_key,
        };
        let receipt = GenerativeConfirmReceipt {
            draft_id: draft.id,
            package_digest: summary.package_digest.clone(),
            operation: draft.operation,
            request_kind: summary.request_kind,
            has_image: summary.has_image,
            has_mask: summary.has_mask,
            prompt: draft.package.prompt.clone(),
            provider: summary.provider,
            model: summary.model,
            size: summary.size.clone(),
            image_width: summary.image_width,
            image_height: summary.image_height,
            cost: summary.cost.clone(),
            confirmed: true,
            submitted: true,
            request_id: String::new(),
        };
        if let Some(draft) = runtime.draft.as_mut() {
            // V4-24/4.2：把接纳的任务身份回填到草稿，任务视图才能给出可呈现的 draftId。
            draft.task_id = task_id;
            runtime.task = Some(AcceptedTask {
                task_id,
                archive_epoch: draft.archive_epoch,
                activation: draft.activation,
                variant_id: draft.variant_id.clone(),
                baseline_revision: draft.baseline_revision,
                source_hex: draft.source_hex.clone(),
                operation: draft.operation,
                prompt: draft.package.prompt.clone(),
                package_digest: draft.package.summary.package_digest.clone(),
                attempt,
                request_id: String::new(),
                submission: SubmissionPhase::Submitting { attempt },
                candidate_bytes: None,
                cancel: Some(Arc::clone(&cancel)),
                interrupted: false,
                source_path: String::new(),
                recorded_status: Some("submitted".to_string()),
            });
        }
        let runtime_handle = Arc::clone(&self.generative);
        let spawned = std::thread::Builder::new()
            .name("lumicraft-generative-submit".to_string())
            .spawn(move || {
                let cancel_fn = || cancel.load(Ordering::SeqCst);
                let outcome = transport.submit(&request, &cancel_fn);
                if let Ok(mut runtime) = runtime_handle.lock() {
                    runtime.last_completed_attempt = runtime.last_completed_attempt.wrapping_add(1);
                    runtime.pending_outcomes.push(PendingOutcome {
                        task_id,
                        draft_id,
                        attempt,
                        outcome,
                    });
                }
            });
        if spawned.is_err() {
            // 传输未启动：本机状态与尝试记录都按明确失败收口，不冒充在途。
            if let Some(draft) = runtime.draft.as_mut() {
                draft.cancel = None;
                draft.confirmed = false;
                draft.submission = SubmissionPhase::Failed {
                    code: "submit_spawn".to_string(),
                    request_id: String::new(),
                };
            }
            if let Some(task) = runtime.task.as_mut()
                && task.task_id == task_id
            {
                task.cancel = None;
                task.submission = SubmissionPhase::Failed {
                    code: "submit_spawn".to_string(),
                    request_id: String::new(),
                };
                task.recorded_status = None;
            }
            return Err(error("submit_spawn"));
        }
        Ok(receipt)
    }

    /// 取消进行中的本机等待或放弃未知接单的请求；不保证远端已取消或不计费。
    ///
    /// # Errors
    ///
    /// 草稿过期或当前没有可取消的提交。
    pub fn generative_request_cancel(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeDraftView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
        let Some(draft) = runtime.draft.as_mut() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        let request_id = draft.request_id.clone();
        let draft_task_id = draft.task_id;
        let cancellable = matches!(
            draft.submission,
            SubmissionPhase::Submitting { .. }
                | SubmissionPhase::Unknown { .. }
                | SubmissionPhase::Waiting { .. }
        );
        if !cancellable {
            return Err(error("nothing_to_cancel"));
        }
        if let Some(cancel) = draft.cancel.as_ref() {
            cancel.store(true, Ordering::SeqCst);
        }
        draft.cancel = None;
        draft.submission = SubmissionPhase::Cancelled {
            request_id: request_id.clone(),
            remote_cancelled: false,
        };
        // V4-24：同一尝试的已接纳任务同步停止本机等待；迟到结果只升级远端取消确认。
        if draft_task_id != 0
            && let Some(task) = runtime.task.as_mut()
            && task.task_id == draft_task_id
        {
            if let Some(cancel) = task.cancel.as_ref() {
                cancel.store(true, Ordering::SeqCst);
            }
            task.cancel = None;
            task.submission = SubmissionPhase::Cancelled {
                request_id: task.request_id.clone(),
                remote_cancelled: false,
            };
            task.recorded_status = None;
        }
        drop(runtime);
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let runtime = crate::lock(&self.generative)?;
        if !draft_matches(
            runtime.draft.as_ref(),
            draft_id,
            &token,
            runtime.confirm_epoch,
        ) {
            return Err(ServiceError::Stale("generative_draft"));
        }
        let Some(draft) = runtime.draft.as_ref() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        Ok(draft_view(draft))
    }

    /// 查询同一请求的结果；不重新提交生成。
    ///
    /// # Errors
    ///
    /// 草稿过期、当前状态没有可查询请求或传输未安装。
    #[allow(
        clippy::too_many_lines,
        reason = "草稿与已接纳任务按同一查询结果分类分别落定"
    )]
    pub fn generative_request_query(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeDraftView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let (request_id, transport) = {
            let mut runtime = crate::lock(&self.generative)?;
            self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
            let Some(draft) = runtime.draft.as_ref() else {
                return Err(ServiceError::Stale("generative_draft"));
            };
            let request_id = match &draft.submission {
                SubmissionPhase::Unknown {
                    request_id,
                    can_query,
                    ..
                }
                | SubmissionPhase::Waiting {
                    request_id,
                    can_query,
                } if *can_query && !request_id.is_empty() => request_id.clone(),
                _ => return Err(error("query_unavailable")),
            };
            let transport = runtime
                .transport
                .clone()
                .ok_or_else(|| error("transport_unavailable"))?;
            (request_id, transport)
        };
        let outcome = transport.query(&request_id, &|| false);
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        runtime.observe_query_outcome(&outcome);
        if !draft_matches(
            runtime.draft.as_ref(),
            draft_id,
            &token,
            runtime.confirm_epoch,
        ) {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            return Err(ServiceError::Stale("generative_draft"));
        }
        let Some(draft) = runtime.draft.as_mut() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        let draft_task_id = draft.task_id;
        // 任务侧结果先克隆：草稿匹配按值取字段，任务结算用同一结果分类。
        let task_outcome = outcome.clone();
        match outcome {
            GenerativeQueryOutcome::Pending => {
                draft.submission = SubmissionPhase::Waiting {
                    request_id: request_id.clone(),
                    can_query: true,
                };
            }
            GenerativeQueryOutcome::Ready(reply) => {
                draft.apply_query_ready(reply);
            }
            GenerativeQueryOutcome::Failed { code } => {
                draft.submission = SubmissionPhase::Failed {
                    code,
                    request_id: request_id.clone(),
                };
            }
            GenerativeQueryOutcome::Unsupported => match &mut draft.submission {
                SubmissionPhase::Unknown { can_query, .. } => {
                    *can_query = false;
                }
                SubmissionPhase::Waiting { .. } => {
                    draft.submission = SubmissionPhase::Unknown {
                        attempt: draft.attempt_seq,
                        code: "query_unsupported".to_string(),
                        request_id: request_id.clone(),
                        can_query: false,
                    };
                }
                _ => {}
            },
        }
        // V4-24：同一尝试的已接纳任务按查询结果独立结算并落记录。
        if draft_task_id != 0
            && let Some(task) = runtime.task.as_mut()
            && task.task_id == draft_task_id
        {
            apply_task_query_outcome(task, task_outcome, &request_id);
        }
        drop(runtime);
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let runtime = crate::lock(&self.generative)?;
        if !draft_matches(
            runtime.draft.as_ref(),
            draft_id,
            &token,
            runtime.confirm_epoch,
        ) {
            return Err(ServiceError::Stale("generative_draft"));
        }
        let Some(draft) = runtime.draft.as_ref() else {
            return Err(ServiceError::Stale("generative_draft"));
        };
        Ok(draft_view(draft))
    }

    /// 把当前候选补片写入档库不可变对象并采用为版本内一个新的生成补片（一步历史）。
    ///
    /// # Errors
    ///
    /// 草稿过期、无候选、候选对齐失败、对象写入失败或保存被拒。
    #[allow(clippy::too_many_lines)]
    pub fn generative_adopt_patch(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeAdoptView, ServiceError> {
        self.adopt_patch_internal(draft_id, None)
    }

    /// 同 [`Self::generative_adopt_patch`]，但要求候选代次等于实际呈现的帧代次；
    /// 修边或重新生成后的旧帧不能采用。
    ///
    /// # Errors
    ///
    /// 同 [`Self::generative_adopt_patch`]；候选代次过期返回稳定过期错误。
    pub fn generative_adopt_patch_checked(
        &self,
        draft_id: u64,
        expected_candidate_revision: u64,
    ) -> Result<GenerativeAdoptView, ServiceError> {
        self.adopt_patch_internal(draft_id, Some(expected_candidate_revision))
    }

    #[allow(clippy::too_many_lines)]
    fn adopt_patch_internal(
        &self,
        draft_id: u64,
        expected_candidate_revision: Option<u64>,
    ) -> Result<GenerativeAdoptView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let (
            package,
            candidate,
            basis,
            request_id,
            operation,
            description,
            edge_feather,
            candidate_revision,
            task_id,
        ) = {
            let mut runtime = crate::lock(&self.generative)?;
            self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
            let Some(draft) = runtime.draft.as_ref() else {
                return Err(ServiceError::Stale("generative_draft"));
            };
            if !matches!(
                draft.operation,
                GenerativeOperation::Erase | GenerativeOperation::Replace
            ) {
                return Err(error("adopt_patch_scope"));
            }
            if !matches!(draft.submission, SubmissionPhase::Candidate { .. }) {
                return Err(error("no_candidate"));
            }
            if let Some(expected) = expected_candidate_revision
                && draft.candidate_revision != expected
            {
                return Err(ServiceError::Stale("generative_candidate"));
            }
            let Some(candidate) = draft.candidate_bytes.clone() else {
                return Err(error("no_candidate"));
            };
            (
                draft.package.clone(),
                candidate,
                draft.basis.clone(),
                draft.request_id.clone(),
                draft.operation,
                draft.description.clone(),
                draft.edge_feather,
                draft.candidate_revision,
                draft.task_id,
            )
        };
        let aligned = crate::generative_candidate::align_patch_candidate(&package, &candidate)
            .map_err(error)?;
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let meta = archive
            .put_generative_object(
                "patch",
                aligned.width,
                aligned.height,
                &aligned.samples,
                package.summary.provider,
                package.summary.model,
                &request_id,
                "openai_c2pa_synthid",
            )
            .map_err(ServiceError::Archive)?;
        let current = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        let epoch = runtime.confirm_epoch;
        let valid = !current.has_draft
            && runtime.draft.as_ref().is_some_and(|draft| {
                draft.id == draft_id
                    && draft.activation == current.activation
                    && draft.variant_id == current.variant_id
                    && draft.baseline_revision == current.revision
                    && draft.epoch == epoch
                    && draft.candidate_revision == candidate_revision
            });
        if !valid {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            return Err(ServiceError::Stale("generative_draft"));
        }
        drop(runtime);
        let mut segment = self
            .document()
            .and_then(|document| document.generative)
            .unwrap_or_default();
        let mut index = segment.patches.len() + 1;
        while segment
            .patches
            .iter()
            .any(|patch| patch.id == format!("g{index}"))
        {
            index += 1;
        }
        let patch_id = format!("g{index}");
        let kind = match operation {
            GenerativeOperation::Erase => lumicraft_core::GenerativePatchKind::Erase,
            _ => lumicraft_core::GenerativePatchKind::Replace,
        };
        segment.patches.push(lumicraft_core::GenerativePatch {
            id: patch_id.clone(),
            kind,
            enabled: true,
            object_id: meta.object_id.clone(),
            content_id: meta.content_id.clone(),
            interpretation: lumicraft_core::GENERATIVE_OBJECT_INTERPRETATION,
            rect: aligned.rect,
            blend_radius: package.blend_radius,
            edge_feather,
            basis,
            origin: lumicraft_core::GenerativeOrigin {
                provider: package.summary.provider.to_string(),
                model: package.summary.model.to_string(),
                request_id,
            },
        });
        segment.validate().map_err(|_| error("segment_invalid"))?;
        self.set_generative_segment(Some(segment))?;
        let snapshot = self.commit()?;
        self.finish_generative_adopt(draft_id, task_id);
        Ok(GenerativeAdoptView {
            patch_id,
            object_id: meta.object_id,
            content_id: meta.content_id,
            revision: snapshot.revision,
            description,
        })
    }

    /// 把当前背景候选存入档库并作为受管背景层采用（一步历史）。
    ///
    /// 采用按既有主体与背景的关联插入或替换：只替换该主体指定的旧底，
    /// 没有关联时放入主体（及其剪贴组合）正下方；主体下的旧匹配行默认停用。
    ///
    /// # Errors
    ///
    /// 草稿过期、无候选、主体或旧底/旧匹配被锁定、候选解码失败或保存被拒。
    #[allow(clippy::too_many_lines)]
    pub fn generative_adopt_background(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeBackgroundAdoptView, ServiceError> {
        self.adopt_background_internal(draft_id, None)
    }

    /// 同 [`Self::generative_adopt_background`]，但核对实际呈现的候选代次。
    ///
    /// # Errors
    ///
    /// 同 [`Self::generative_adopt_background`]；候选代次过期返回稳定过期错误。
    pub fn generative_adopt_background_checked(
        &self,
        draft_id: u64,
        expected_candidate_revision: u64,
    ) -> Result<GenerativeBackgroundAdoptView, ServiceError> {
        self.adopt_background_internal(draft_id, Some(expected_candidate_revision))
    }

    #[allow(clippy::too_many_lines)]
    fn adopt_background_internal(
        &self,
        draft_id: u64,
        expected_candidate_revision: Option<u64>,
    ) -> Result<GenerativeBackgroundAdoptView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let (package, candidate, request_id, description, subject_id, candidate_revision, task_id) = {
            let mut runtime = crate::lock(&self.generative)?;
            self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
            let Some(draft) = runtime.draft.as_ref() else {
                return Err(ServiceError::Stale("generative_draft"));
            };
            if draft.operation != GenerativeOperation::Background {
                return Err(error("adopt_background_scope"));
            }
            if !matches!(draft.submission, SubmissionPhase::Candidate { .. }) {
                return Err(error("no_candidate"));
            }
            if let Some(expected) = expected_candidate_revision
                && draft.candidate_revision != expected
            {
                return Err(ServiceError::Stale("generative_candidate"));
            }
            let Some(candidate) = draft.candidate_bytes.clone() else {
                return Err(error("no_candidate"));
            };
            let Some(subject_id) = draft.subject_node_id else {
                return Err(error("background_subject"));
            };
            (
                draft.package.clone(),
                candidate,
                draft.request_id.clone(),
                draft.description.clone(),
                subject_id,
                draft.candidate_revision,
                draft.task_id,
            )
        };
        let decoded = decode_background_candidate(&package, &candidate).map_err(error)?;
        let document = self.document().ok_or(ServiceError::NoSession)?;
        let tree = validate_background_subject(&document, Some(subject_id), true)?;
        let (ow, oh) = package.original_size;
        let scale_percent = cover_scale_percent(ow, oh, decoded.width, decoded.height);
        let placeholder = CompositionAssetRef {
            content_id: "pending".to_string(),
            width: decoded.width,
            height: decoded.height,
            interpretation: COMPOSITION_INPUT_INTERPRETATION,
            operator_version: COMPOSITION_OPERATOR_VERSION,
            byte_sha256: decoded.bytes_sha256.clone(),
            locator: "pending".to_string(),
            builtin: GENERATIVE_LAYER_ASSET_BUILTIN.to_string(),
        };
        let mut plan = plan_background_tree(tree, subject_id, placeholder, scale_percent)?;

        // 写入对象前复核一次草稿仍属于当前版本与确认代次，避免为过期草稿落库。
        self.ensure_generative_draft_current(draft_id)?;
        let asset_content_id = lumicraft_core::digest_bytes(
            &crate::compositing::canonical_rgba_bytes(&decoded.samples),
        );
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let meta = archive
            .put_generative_object(
                GENERATIVE_BACKGROUND_OBJECT_KIND,
                decoded.width,
                decoded.height,
                &decoded.samples,
                package.summary.provider,
                package.summary.model,
                &request_id,
                "openai_c2pa_synthid",
            )
            .map_err(ServiceError::Archive)?;
        let final_asset = CompositionAssetRef {
            content_id: asset_content_id.clone(),
            width: decoded.width,
            height: decoded.height,
            interpretation: COMPOSITION_INPUT_INTERPRETATION,
            operator_version: COMPOSITION_OPERATOR_VERSION,
            byte_sha256: decoded.bytes_sha256,
            locator: meta.object_id.clone(),
            builtin: GENERATIVE_LAYER_ASSET_BUILTIN.to_string(),
        };
        let node = find_layer_node_mut(&mut plan.tree.root, plan.background_node_id)
            .ok_or_else(|| error("layer_tree_invalid"))?;
        match &mut node.kind {
            LayerKind::Photo(PhotoSource::ManagedImage { asset }) => *asset = final_asset,
            _ => return Err(error("layer_tree_invalid")),
        }
        plan.tree
            .validate()
            .map_err(|_| error("layer_tree_invalid"))?;

        let current = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        let epoch = runtime.confirm_epoch;
        let valid = !current.has_draft
            && runtime.draft.as_ref().is_some_and(|draft| {
                draft.id == draft_id
                    && draft.activation == current.activation
                    && draft.variant_id == current.variant_id
                    && draft.baseline_revision == current.revision
                    && draft.epoch == epoch
                    && draft.candidate_revision == candidate_revision
            });
        if !valid {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            return Err(ServiceError::Stale("generative_draft"));
        }
        drop(runtime);
        self.set_layer_composition(Some(plan.tree))?;
        let snapshot = self.commit()?;
        self.finish_generative_adopt(draft_id, task_id);
        Ok(GenerativeBackgroundAdoptView {
            object_id: meta.object_id,
            content_id: asset_content_id,
            background_node_id: plan.background_node_id,
            replaced: plan.replaced,
            disabled_matches: plan.disabled_matches,
            revision: snapshot.revision,
            description,
        })
    }

    /// 把当前扩图候选对齐到最终画幅、写入档库生成对象并采用为版本扩展（一步历史）。
    ///
    /// 首版每版本一项扩展；再次采用以新结果替换旧扩展。原画幅内默认零覆盖，
    /// 只有新增区域与允许的内侧接缝参与融合。
    ///
    /// # Errors
    ///
    /// 草稿过期、无候选、候选解码/尺寸失败、对象写入失败或保存被拒。
    #[allow(clippy::too_many_lines)]
    pub fn generative_adopt_expansion(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeExpansionAdoptView, ServiceError> {
        self.adopt_expansion_internal(draft_id, None)
    }

    /// 同 [`Self::generative_adopt_expansion`]，但核对实际呈现的候选代次。
    ///
    /// # Errors
    ///
    /// 同 [`Self::generative_adopt_expansion`]；候选代次过期返回稳定过期错误。
    pub fn generative_adopt_expansion_checked(
        &self,
        draft_id: u64,
        expected_candidate_revision: u64,
    ) -> Result<GenerativeExpansionAdoptView, ServiceError> {
        self.adopt_expansion_internal(draft_id, Some(expected_candidate_revision))
    }

    #[allow(clippy::too_many_lines)]
    fn adopt_expansion_internal(
        &self,
        draft_id: u64,
        expected_candidate_revision: Option<u64>,
    ) -> Result<GenerativeExpansionAdoptView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let (package, candidate, basis, request_id, description, candidate_revision, task_id) = {
            let mut runtime = crate::lock(&self.generative)?;
            self.ensure_draft_matches(&mut runtime, draft_id, &token)?;
            let Some(draft) = runtime.draft.as_ref() else {
                return Err(ServiceError::Stale("generative_draft"));
            };
            if draft.operation != GenerativeOperation::Outpaint {
                return Err(error("adopt_expansion_scope"));
            }
            if !matches!(draft.submission, SubmissionPhase::Candidate { .. }) {
                return Err(error("no_candidate"));
            }
            if let Some(expected) = expected_candidate_revision
                && draft.candidate_revision != expected
            {
                return Err(ServiceError::Stale("generative_candidate"));
            }
            let Some(candidate) = draft.candidate_bytes.clone() else {
                return Err(error("no_candidate"));
            };
            (
                draft.package.clone(),
                candidate,
                draft.basis.clone(),
                draft.request_id.clone(),
                draft.description.clone(),
                draft.candidate_revision,
                draft.task_id,
            )
        };
        let aligned = align_expansion_candidate(&package, &candidate).map_err(error)?;
        self.ensure_generative_draft_current(draft_id)?;
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let meta = archive
            .put_generative_object(
                GENERATIVE_EXPANSION_OBJECT_KIND,
                aligned.width,
                aligned.height,
                &aligned.samples,
                package.summary.provider,
                package.summary.model,
                &request_id,
                "openai_c2pa_synthid",
            )
            .map_err(ServiceError::Archive)?;

        let current = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        let epoch = runtime.confirm_epoch;
        let valid = !current.has_draft
            && runtime.draft.as_ref().is_some_and(|draft| {
                draft.id == draft_id
                    && draft.activation == current.activation
                    && draft.variant_id == current.variant_id
                    && draft.baseline_revision == current.revision
                    && draft.epoch == epoch
                    && draft.candidate_revision == candidate_revision
            });
        if !valid {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            return Err(ServiceError::Stale("generative_draft"));
        }
        drop(runtime);
        let mut segment = self
            .document()
            .and_then(|document| document.generative)
            .unwrap_or_default();
        let replaced = segment.expansion.is_some();
        let expand = package.expand;
        segment.expansion = Some(GenerativeExpansion {
            enabled: true,
            object_id: meta.object_id.clone(),
            content_id: meta.content_id.clone(),
            interpretation: GENERATIVE_OBJECT_INTERPRETATION,
            left: expand.left,
            top: expand.top,
            right: expand.right,
            bottom: expand.bottom,
            inner_seam: package.inner_seam,
            basis,
            origin: GenerativeOrigin {
                provider: package.summary.provider.to_string(),
                model: package.summary.model.to_string(),
                request_id,
            },
        });
        segment.validate().map_err(|_| error("segment_invalid"))?;
        self.set_generative_segment(Some(segment))?;
        let snapshot = self.commit()?;
        self.finish_generative_adopt(draft_id, task_id);
        Ok(GenerativeExpansionAdoptView {
            object_id: meta.object_id,
            content_id: meta.content_id,
            original_width: package.original_size.0,
            original_height: package.original_size.1,
            final_width: aligned.width,
            final_height: aligned.height,
            offset_x: package.original_offset.0,
            offset_y: package.original_offset.1,
            left: expand.left,
            top: expand.top,
            right: expand.right,
            bottom: expand.bottom,
            inner_seam: package.inner_seam,
            replaced,
            revision: snapshot.revision,
            description,
        })
    }

    /// 校验草稿仍匹配当前状态；不匹配时清除旧草稿并返回过期。
    fn ensure_generative_draft_current(&self, draft_id: u64) -> Result<(), ServiceError> {
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        self.ensure_draft_matches(&mut runtime, draft_id, &token)
    }

    /// 清除生成候选呈现槽；携带草稿号时只清同一草稿的槽。
    pub(crate) fn clear_generative_present(&self, draft_id: Option<u64>) {
        if let Ok(mut slot) = crate::lock(&self.generative_present)
            && match (draft_id, slot.as_ref()) {
                (Some(id), Some(present)) => present.draft_id == id,
                (None, Some(_)) => true,
                (_, None) => false,
            }
        {
            *slot = None;
        }
    }

    /// 草稿读取前置：按代次与来源匹配；不匹配时尝试「回到同一来源重绑激活」，
    /// 重绑失败保留草稿并返回过期（草稿惰性失效：新准备替换、显式放弃或接库
    /// 时清理，误探针不销毁回源重绑机会）。重绑条件：草稿仍在本档库、其已接纳
    /// 任务的当前画布与任务来源一致（原片摘要、方案、修订）且画布无未提交草稿。
    /// 候选字节与修边代次保留，切走再回来时按原候选重画（V4-24/3.1）。
    fn ensure_draft_matches(
        &self,
        runtime: &mut crate::generative::GenerativeRuntime,
        draft_id: u64,
        token: &StateToken,
    ) -> Result<(), ServiceError> {
        let epoch = runtime.confirm_epoch;
        if draft_matches(runtime.draft.as_ref(), draft_id, token, epoch) {
            return Ok(());
        }
        let archive_epoch = self.archive_epoch.load(Ordering::SeqCst);
        let rebindable = {
            let Some(draft) = runtime.draft.as_mut() else {
                return Err(ServiceError::Stale("generative_draft"));
            };
            draft.id == draft_id
                && draft.archive_epoch == archive_epoch
                && !token.has_draft
                && runtime.task.as_ref().is_some_and(|task| {
                    task.task_id == draft.task_id
                        // 当前画布必须就是任务来源：按已核验原片身份与保存修订核对。
                        && token.source_hex == task.source_hex
                        && task.baseline_revision == token.revision
                })
        };
        if rebindable && let Some(draft) = runtime.draft.as_mut() {
            draft.activation = token.activation;
            draft.variant_id.clone_from(&token.variant_id);
            return Ok(());
        }
        Err(ServiceError::Stale("generative_draft"))
    }

    /// V4-24/3.1：把当前候选装配成画布呈现文档（与采用／出片同一放置融合口径）。
    /// 候选对象先以未引用形式写入档库供既有绑定解析读取；采用时按候选内容另写
    /// 归属对象，呈现对象成为无引用孤儿，由受管回收核实清理。
    ///
    /// # Errors
    ///
    /// 草稿过期、无候选、候选对齐/解码失败、对象写入失败或层树非法。
    #[allow(clippy::too_many_lines)]
    pub fn generative_candidate_present(
        &self,
        draft_id: u64,
    ) -> Result<GenerativePresentAck, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let (
            package,
            candidate,
            basis,
            request_id,
            operation,
            edge_feather,
            candidate_revision,
            subject_id,
        ) = {
            let runtime = crate::lock(&self.generative)?;
            if !draft_matches(
                runtime.draft.as_ref(),
                draft_id,
                &token,
                runtime.confirm_epoch,
            ) {
                return Err(ServiceError::Stale("generative_draft"));
            }
            let Some(draft) = runtime.draft.as_ref() else {
                return Err(ServiceError::Stale("generative_draft"));
            };
            if !matches!(draft.submission, SubmissionPhase::Candidate { .. }) {
                return Err(error("no_candidate"));
            }
            let Some(candidate) = draft.candidate_bytes.clone() else {
                return Err(error("no_candidate"));
            };
            (
                draft.package.clone(),
                candidate,
                draft.basis.clone(),
                draft.request_id.clone(),
                draft.operation,
                draft.edge_feather,
                draft.candidate_revision,
                draft.subject_node_id,
            )
        };
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let mut document = {
            let state = crate::lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            ledger.confirmed().clone()
        };
        let segment = document.generative.clone().unwrap_or_default();
        match operation {
            GenerativeOperation::Erase | GenerativeOperation::Replace => {
                let aligned =
                    crate::generative_candidate::align_patch_candidate(&package, &candidate)
                        .map_err(error)?;
                let meta = archive
                    .put_generative_object(
                        "patch",
                        aligned.width,
                        aligned.height,
                        &aligned.samples,
                        package.summary.provider,
                        package.summary.model,
                        &request_id,
                        "openai_c2pa_synthid",
                    )
                    .map_err(ServiceError::Archive)?;
                let mut next = segment;
                let kind = match operation {
                    GenerativeOperation::Erase => lumicraft_core::GenerativePatchKind::Erase,
                    _ => lumicraft_core::GenerativePatchKind::Replace,
                };
                let present_id = format!("present-{}", meta.object_id);
                next.patches.push(lumicraft_core::GenerativePatch {
                    id: present_id,
                    kind,
                    enabled: true,
                    object_id: meta.object_id.clone(),
                    content_id: meta.content_id.clone(),
                    interpretation: lumicraft_core::GENERATIVE_OBJECT_INTERPRETATION,
                    rect: aligned.rect,
                    blend_radius: package.blend_radius,
                    edge_feather,
                    basis,
                    origin: GenerativeOrigin {
                        provider: package.summary.provider.to_string(),
                        model: package.summary.model.to_string(),
                        request_id,
                    },
                });
                next.validate().map_err(|_| error("segment_invalid"))?;
                document.generative = Some(next);
            }
            GenerativeOperation::Outpaint => {
                let aligned = align_expansion_candidate(&package, &candidate).map_err(error)?;
                let meta = archive
                    .put_generative_object(
                        GENERATIVE_EXPANSION_OBJECT_KIND,
                        aligned.width,
                        aligned.height,
                        &aligned.samples,
                        package.summary.provider,
                        package.summary.model,
                        &request_id,
                        "openai_c2pa_synthid",
                    )
                    .map_err(ServiceError::Archive)?;
                let mut next = segment;
                let expand = package.expand;
                next.expansion = Some(GenerativeExpansion {
                    enabled: true,
                    object_id: meta.object_id.clone(),
                    content_id: meta.content_id.clone(),
                    interpretation: GENERATIVE_OBJECT_INTERPRETATION,
                    left: expand.left,
                    top: expand.top,
                    right: expand.right,
                    bottom: expand.bottom,
                    inner_seam: package.inner_seam,
                    basis,
                    origin: GenerativeOrigin {
                        provider: package.summary.provider.to_string(),
                        model: package.summary.model.to_string(),
                        request_id,
                    },
                });
                next.validate().map_err(|_| error("segment_invalid"))?;
                document.generative = Some(next);
            }
            GenerativeOperation::Background => {
                let decoded = decode_background_candidate(&package, &candidate).map_err(error)?;
                let meta = archive
                    .put_generative_object(
                        GENERATIVE_BACKGROUND_OBJECT_KIND,
                        decoded.width,
                        decoded.height,
                        &decoded.samples,
                        package.summary.provider,
                        package.summary.model,
                        &request_id,
                        "openai_c2pa_synthid",
                    )
                    .map_err(ServiceError::Archive)?;
                let subject_id = subject_id.ok_or_else(|| error("background_subject"))?;
                let tree = validate_background_subject(&document, Some(subject_id), true)?;
                let (ow, oh) = package.original_size;
                let scale_percent = cover_scale_percent(ow, oh, decoded.width, decoded.height);
                let asset_content_id = lumicraft_core::digest_bytes(
                    &crate::compositing::canonical_rgba_bytes(&decoded.samples),
                );
                let asset = CompositionAssetRef {
                    content_id: asset_content_id,
                    width: decoded.width,
                    height: decoded.height,
                    interpretation: COMPOSITION_INPUT_INTERPRETATION,
                    operator_version: COMPOSITION_OPERATOR_VERSION,
                    byte_sha256: decoded.bytes_sha256,
                    locator: meta.object_id.clone(),
                    builtin: GENERATIVE_LAYER_ASSET_BUILTIN.to_string(),
                };
                let plan = plan_background_tree(tree, subject_id, asset, scale_percent)?;
                document.layer_composition = Some(plan.tree);
            }
        }
        let (ow, oh) = package.original_size;
        let expand = package.expand;
        let frame_width = ow.saturating_add(expand.left).saturating_add(expand.right);
        let frame_height = oh.saturating_add(expand.top).saturating_add(expand.bottom);
        let original_rect = SendRect {
            x: expand.left,
            y: expand.top,
            width: ow,
            height: oh,
        };
        let sent_rect = if operation == GenerativeOperation::Outpaint {
            Some(SendRect {
                x: 0,
                y: 0,
                width: frame_width,
                height: frame_height,
            })
        } else {
            package.sent_rect_on_original.map(|rect| SendRect {
                x: rect.x.saturating_add(expand.left),
                y: rect.y.saturating_add(expand.top),
                width: rect.width,
                height: rect.height,
            })
        };
        let editable_rect = match operation {
            GenerativeOperation::Erase | GenerativeOperation::Replace => document
                .generative
                .as_ref()
                .and_then(|segment| segment.patches.last())
                .map(|patch| SendRect {
                    x: patch.rect.x,
                    y: patch.rect.y,
                    width: patch.rect.width,
                    height: patch.rect.height,
                }),
            _ => None,
        };
        let coverage = GenerativePresentCoverage {
            frame_width,
            frame_height,
            original_rect,
            sent_rect,
            editable_rect,
        };
        let generation = self
            .generative_present_seq
            .fetch_add(1, Ordering::SeqCst)
            .wrapping_add(1)
            .max(1);
        let slot = GenerativePresentSlot {
            activation: token.activation,
            variant_id: token.variant_id.clone(),
            base_revision: token.revision,
            draft_id,
            candidate_revision,
            operation,
            generation,
            last_preview: None,
            document,
        };
        *crate::lock(&self.generative_present)? = Some(slot);
        Ok(GenerativePresentAck {
            generation,
            draft_id,
            candidate_revision,
            operation,
            baseline_revision: token.revision,
            coverage,
        })
    }

    /// 预览管线用：候选槽仍对应当前照片、版本、修订、草稿与候选代次时返回呈现文档。
    /// 调用方已持 `state` 锁，因此身份由调用方传入，避免重入锁。
    pub(crate) fn generative_candidate_preview(
        &self,
        activation: u64,
        variant_id: &str,
        revision: u64,
        requested_generation: u64,
    ) -> Result<lumicraft_core::EditDocument, ServiceError> {
        let slot = crate::lock(&self.generative_present)?;
        let slot = slot
            .as_ref()
            .filter(|slot| slot.generation == requested_generation)
            .ok_or(ServiceError::Stale("generative.present"))?;
        if slot.base_revision != revision
            || slot.activation != activation
            || slot.variant_id != variant_id
        {
            return Err(ServiceError::Stale("generative.present"));
        }
        let runtime = crate::lock(&self.generative)?;
        let draft_ok = runtime.draft.as_ref().is_some_and(|draft| {
            draft.id == slot.draft_id && draft.candidate_revision == slot.candidate_revision
        });
        if !draft_ok {
            return Err(ServiceError::Stale("generative.present"));
        }
        Ok(slot.document.clone())
    }

    /// 记录最近一次正常候选效果帧（「前」对照与覆盖帧不记录），供采用凭据核对。
    #[allow(
        clippy::too_many_arguments,
        reason = "记录候选呈现帧需同时核对计划、代次与活动身份"
    )]
    pub(crate) fn record_generative_candidate_preview(
        &self,
        plan_id: &str,
        seq: u64,
        revision: u64,
        edit_generation: u64,
        activation: u64,
        generation: u64,
        observation: &crate::preview::Observation,
    ) {
        if *observation != crate::preview::Observation::After {
            return;
        }
        if let Ok(mut slot) = self.generative_present.lock()
            && let Some(slot) = slot.as_mut()
            && slot.generation == generation
            && slot.base_revision == revision
            && slot.activation == activation
        {
            slot.last_preview = Some(GenerativePresentFrame {
                plan_id: plan_id.to_string(),
                seq,
                revision,
                edit_generation,
                activation,
                generation,
            });
        }
    }

    /// 核对采用声明对应的候选已由当前档库、来源、代次与画布实际呈现。
    fn verify_generative_present(
        &self,
        present: &GenerativeAdoptPresent,
    ) -> Result<(), ServiceError> {
        let token = self.generative_state_token()?;
        if token.has_draft {
            return Err(ServiceError::Stale("generative.present"));
        }
        let slot = crate::lock(&self.generative_present)?;
        let slot = slot
            .as_ref()
            .ok_or(ServiceError::Stale("generative.present"))?;
        if slot.generation != present.present_generation
            || slot.draft_id != present.draft_id
            || slot.candidate_revision != present.candidate_revision
            || slot.activation != token.activation
            || slot.variant_id != token.variant_id
            || slot.base_revision != token.revision
        {
            return Err(ServiceError::Stale("generative.present"));
        }
        let frame = slot
            .last_preview
            .as_ref()
            .ok_or(ServiceError::Stale("generative.present"))?;
        if frame.plan_id != present.frame_plan_id
            || frame.seq != present.frame_seq
            || frame.revision != present.frame_revision
            || frame.edit_generation != present.frame_edit_generation
            || frame.activation != present.frame_activation
            || frame.generation != present.present_generation
        {
            return Err(ServiceError::Stale("generative.present"));
        }
        Ok(())
    }

    /// 按原采用身份回放已提交回执（提交成功但 IPC 回执丢失时避免重复编辑）。
    fn find_generative_adopt_receipt(
        &self,
        present: &GenerativeAdoptPresent,
    ) -> Result<Option<serde_json::Value>, ServiceError> {
        let activation = self.generative_state_token()?.activation;
        let log = crate::lock(&self.generative_adopt_log)?;
        Ok(log
            .iter()
            .rev()
            .find(|entry| entry.activation == activation && entry.claim == *present)
            .map(|entry| entry.receipt.clone()))
    }

    fn record_generative_adopt_receipt(
        &self,
        present: &GenerativeAdoptPresent,
        receipt: serde_json::Value,
    ) -> Result<(), ServiceError> {
        let activation = self.generative_state_token()?.activation;
        let mut log = crate::lock(&self.generative_adopt_log)?;
        if log.len() >= GENERATIVE_ADOPT_LOG_CAP {
            log.remove(0);
        }
        log.push(GenerativeAdoptSettlement {
            claim: present.clone(),
            activation,
            receipt,
        });
        Ok(())
    }

    /// 正式桌面入口的候选补片采用：呈现凭据与候选最新代次都须核对。
    ///
    /// # Errors
    ///
    /// 同 [`Self::generative_adopt_patch_checked`]；未呈现或旧帧返回 `service.stale.generative.present`。
    pub fn generative_adopt_patch_presented(
        &self,
        present: &GenerativeAdoptPresent,
    ) -> Result<GenerativeAdoptView, ServiceError> {
        if let Some(replay) = self.find_generative_adopt_receipt(present)? {
            return serde_json::from_value(replay)
                .map_err(|_| ServiceError::Fault("generative.adopt_replay"));
        }
        self.verify_generative_present(present)?;
        let out = self.adopt_patch_internal(present.draft_id, Some(present.candidate_revision))?;
        if let Ok(receipt) = serde_json::to_value(&out) {
            let _ = self.record_generative_adopt_receipt(present, receipt);
        }
        Ok(out)
    }

    /// 正式桌面入口的换底候选采用：呈现凭据与候选最新代次都须核对。
    ///
    /// # Errors
    ///
    /// 同 [`Self::generative_adopt_background_checked`]；未呈现或旧帧返回 `service.stale.generative.present`。
    pub fn generative_adopt_background_presented(
        &self,
        present: &GenerativeAdoptPresent,
    ) -> Result<GenerativeBackgroundAdoptView, ServiceError> {
        if let Some(replay) = self.find_generative_adopt_receipt(present)? {
            return serde_json::from_value(replay)
                .map_err(|_| ServiceError::Fault("generative.adopt_replay"));
        }
        self.verify_generative_present(present)?;
        let out =
            self.adopt_background_internal(present.draft_id, Some(present.candidate_revision))?;
        if let Ok(receipt) = serde_json::to_value(&out) {
            let _ = self.record_generative_adopt_receipt(present, receipt);
        }
        Ok(out)
    }

    /// 正式桌面入口的扩图候选采用：呈现凭据与候选最新代次都须核对。
    ///
    /// # Errors
    ///
    /// 同 [`Self::generative_adopt_expansion_checked`]；未呈现或旧帧返回 `service.stale.generative.present`。
    pub fn generative_adopt_expansion_presented(
        &self,
        present: &GenerativeAdoptPresent,
    ) -> Result<GenerativeExpansionAdoptView, ServiceError> {
        if let Some(replay) = self.find_generative_adopt_receipt(present)? {
            return serde_json::from_value(replay)
                .map_err(|_| ServiceError::Fault("generative.adopt_replay"));
        }
        self.verify_generative_present(present)?;
        let out =
            self.adopt_expansion_internal(present.draft_id, Some(present.candidate_revision))?;
        if let Ok(receipt) = serde_json::to_value(&out) {
            let _ = self.record_generative_adopt_receipt(present, receipt);
        }
        Ok(out)
    }

    /// V4-24/2.4：采用成功后的收尾——清除草稿与同一任务槽，删除该任务的尝试记录
    /// （结果已进入版本历史；记录清理失败只留一条孤儿记录，重开后可放弃）。
    fn finish_generative_adopt(&self, draft_id: u64, task_id: u64) {
        if let Ok(mut runtime) = crate::lock(&self.generative) {
            if runtime
                .draft
                .as_ref()
                .is_some_and(|draft| draft.id == draft_id)
            {
                runtime.draft = None;
            }
            if task_id != 0
                && runtime
                    .task
                    .as_ref()
                    .is_some_and(|task| task.task_id == task_id)
            {
                runtime.task = None;
            }
        }
        self.clear_generative_present(Some(draft_id));
        if task_id != 0
            && let Some(archive) = self.archive_handle()
        {
            let _ = archive.delete_generative_attempt(task_id);
        }
    }

    /// V4-24/2.4：接库后从最小尝试记录重建可继续任务（应用中断后的状态与可能计费提示）。
    /// 只重建最新一条记录；未采用候选不持久化，重开后需重新生成或放弃。
    /// 任务号从持久记录继续推进，避免新确认覆盖旧记录。
    pub(crate) fn restore_generative_task(&self) {
        let Ok(mut runtime) = crate::lock(&self.generative) else {
            return;
        };
        runtime.task = None;
        // 接库后旧草稿与呈现槽一律失效（呈现对象属未引用孤儿，按受管回收清理）。
        runtime.draft = None;
        if let Ok(mut slot) = crate::lock(&self.generative_present) {
            *slot = None;
        }
        let Some(archive) = self.archive_handle() else {
            return;
        };
        let Ok(instance) = archive
            .connection()
            .and_then(|conn| crate::archive::selective_store::library_generation(&conn))
        else {
            return;
        };
        if archive
            .delete_generative_attempts_except(&instance)
            .is_err()
        {
            return;
        }
        let Ok(records) = archive.generative_attempts(&instance) else {
            return;
        };
        let Some(max_task_id) = records.iter().map(|record| record.task_id).max() else {
            return;
        };
        runtime.next_task_id = runtime.next_task_id.max(max_task_id);
        let Some(record) = records.into_iter().next() else {
            return;
        };
        let Some(operation) = GenerativeOperation::from_id(&record.operation) else {
            return;
        };
        let fallback_code = "app_interrupted".to_string();
        let reason = if record.reason.is_empty() {
            fallback_code
        } else {
            record.reason.clone()
        };
        let can_query = record.can_query && !record.request_id.is_empty();
        let submission = match record.status.as_str() {
            "submitted" => SubmissionPhase::Unknown {
                attempt: record.attempt,
                code: "app_interrupted".to_string(),
                request_id: String::new(),
                can_query: false,
            },
            "unknown" => SubmissionPhase::Unknown {
                attempt: record.attempt,
                code: reason,
                request_id: record.request_id.clone(),
                can_query,
            },
            "waiting" => SubmissionPhase::Waiting {
                request_id: record.request_id.clone(),
                can_query,
            },
            "failed" => SubmissionPhase::Failed {
                code: reason,
                request_id: record.request_id.clone(),
            },
            "cancelled" => SubmissionPhase::Cancelled {
                request_id: record.request_id.clone(),
                remote_cancelled: false,
            },
            "candidate" => SubmissionPhase::Candidate {
                request_id: record.request_id.clone(),
            },
            _ => return,
        };
        let source_path = archive
            .variant_source_path(&record.variant_id)
            .ok()
            .flatten()
            .unwrap_or_default();
        runtime.task = Some(AcceptedTask {
            task_id: record.task_id,
            archive_epoch: self.archive_epoch.load(Ordering::SeqCst),
            activation: 0,
            variant_id: record.variant_id.clone(),
            baseline_revision: record.baseline_revision,
            source_hex: record.source_hex.clone(),
            operation,
            prompt: String::new(),
            package_digest: String::new(),
            attempt: record.attempt,
            request_id: record.request_id.clone(),
            submission,
            candidate_bytes: None,
            cancel: None,
            interrupted: true,
            source_path,
            recorded_status: Some(record.status.clone()),
        });
    }

    /// 把后台完成回执按当前照片、版本、修订与阶段落定；不匹配者丢弃。
    /// V4-24：任务阶段变化同步到最小尝试记录（一致时跳过写库）。
    fn settle_generative_outcomes(&self) {
        let Ok(token) = self.generative_state_token() else {
            return;
        };
        let Ok(mut runtime) = crate::lock(&self.generative) else {
            return;
        };
        let pending: Vec<PendingOutcome> = std::mem::take(&mut runtime.pending_outcomes);
        // 即使回执不属于当前草稿，也记下实际请求观察到的连通性与凭据状态（仅本机记录）。
        for item in &pending {
            runtime.observe_submit_outcome(&item.outcome);
        }
        // V4-24/2.3：已接纳任务按任务与尝试身份独立结算，不依赖当前照片或草稿是否仍在。
        for item in &pending {
            if let Some(task) = runtime.task.as_mut()
                && task.task_id == item.task_id
                && task.attempt == item.attempt
            {
                apply_task_outcome(task, &item.outcome);
            }
        }
        self.sync_generative_task_record(&mut runtime);
        let epoch = runtime.confirm_epoch;
        let Some(draft) = runtime.draft.as_mut() else {
            return;
        };
        for item in &pending {
            let matches = !token.has_draft
                && draft.id == item.draft_id
                && draft.epoch == epoch
                && draft.activation == token.activation
                && draft.variant_id == token.variant_id
                && draft.baseline_revision == token.revision
                && (matches!(
                    draft.submission,
                    SubmissionPhase::Submitting { attempt } if attempt == item.attempt
                ) || (
                    // 已取消的本机等待只接收远端取消确认，用于升级说明。
                    matches!(draft.submission, SubmissionPhase::Cancelled { .. })
                        && matches!(
                            item.outcome,
                            GenerativeSubmitOutcome::Cancelled {
                                remote_cancelled: true
                            }
                        )
                ));
            if matches {
                draft.apply_outcome(item.attempt, item.outcome.clone());
            }
        }
    }

    /// V4-24：把已接纳任务的当前阶段同步到档库尝试记录；只在阶段变化时写库，
    /// 记录只跟随本机档库实例（写入按当前库实例归属）。失败不影响运行时状态。
    fn sync_generative_task_record(&self, runtime: &mut crate::generative::GenerativeRuntime) {
        let Some(task) = runtime.task.as_ref() else {
            return;
        };
        if task.archive_epoch != self.archive_epoch.load(Ordering::SeqCst) {
            return;
        }
        let Some((status, can_query, reason)) = task.pending_record() else {
            return;
        };
        let Some(archive) = self.archive_handle() else {
            return;
        };
        if archive
            .put_generative_attempt(
                task.task_id,
                task.attempt,
                &task.variant_id,
                task.baseline_revision,
                &task.source_hex,
                task.operation.id(),
                status,
                &task.request_id,
                can_query,
                reason,
            )
            .is_ok()
            && let Some(task) = runtime.task.as_mut()
        {
            task.recorded_status = Some(status.to_string());
        }
    }

    fn generative_state_token(&self) -> Result<StateToken, ServiceError> {
        let state = crate::lock(&self.state)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        let source_hex = state
            .session
            .as_ref()
            .map(|session| session.source.identity.as_hex())
            .unwrap_or_default();
        Ok(StateToken {
            activation: state.activation_id,
            variant_id: state
                .variant
                .as_ref()
                .map(|variant| variant.variant_id.clone())
                .unwrap_or_default(),
            revision: ledger.revision(),
            has_draft: ledger.has_draft(),
            source_hex,
        })
    }
}

/// 冻结采用时的放置依据：原片身份、O 尺寸、源到 O 映射与影响位置的图层结构摘要。
/// 当前文档中与扩展前 O 画幅放置一致的生效扩图增量；供形状反投判定扩展新增区。
fn active_expansion_pixels(
    document: &EditDocument,
    basis: &lumicraft_core::PlacementBasis,
) -> crate::generative::ExpansionPixels {
    document
        .generative
        .as_ref()
        .and_then(|segment| segment.expansion.as_ref())
        .filter(|expansion| {
            expansion.enabled
                && expansion.basis.matches(
                    &basis.source_hex,
                    basis.o_width,
                    basis.o_height,
                    &basis.mapping_key,
                    &basis.layer_key,
                )
        })
        .map_or_else(crate::generative::ExpansionPixels::default, |expansion| {
            crate::generative::ExpansionPixels {
                left: expansion.left,
                top: expansion.top,
                right: expansion.right,
                bottom: expansion.bottom,
            }
        })
}

/// 把后台结果应用到已接纳任务；仅进行中的尝试接收结果，
/// 已取消的本机等待只接收远端取消确认，迟到候选按已放弃的尝试释放。
fn apply_task_outcome(task: &mut AcceptedTask, outcome: &GenerativeSubmitOutcome) {
    if !matches!(
        task.submission,
        SubmissionPhase::Submitting { attempt: current } if current == task.attempt
    ) {
        if let (
            SubmissionPhase::Cancelled {
                remote_cancelled, ..
            },
            GenerativeSubmitOutcome::Cancelled {
                remote_cancelled: true,
            },
        ) = (&mut task.submission, outcome)
        {
            *remote_cancelled = true;
        }
        return;
    }
    task.cancel = None;
    task.recorded_status = None;
    match outcome {
        GenerativeSubmitOutcome::Ready(reply) => {
            task.request_id.clone_from(&reply.request_id);
            task.candidate_bytes = Some(reply.image_bytes.clone());
            task.submission = SubmissionPhase::Candidate {
                request_id: reply.request_id.clone(),
            };
        }
        GenerativeSubmitOutcome::Rejected { code } => {
            task.submission = SubmissionPhase::Failed {
                code: code.clone(),
                request_id: task.request_id.clone(),
            };
        }
        GenerativeSubmitOutcome::Unknown { code, request_id } => {
            let can_query = !request_id.is_empty();
            task.request_id.clone_from(request_id);
            task.submission = SubmissionPhase::Unknown {
                attempt: task.attempt,
                code: code.clone(),
                request_id: request_id.clone(),
                can_query,
            };
        }
        GenerativeSubmitOutcome::Cancelled { remote_cancelled } => {
            task.submission = SubmissionPhase::Cancelled {
                request_id: task.request_id.clone(),
                remote_cancelled: *remote_cancelled,
            };
        }
    }
}

/// 把同请求查询结果应用到已接纳任务；不重新提交生成。
fn apply_task_query_outcome(
    task: &mut AcceptedTask,
    outcome: GenerativeQueryOutcome,
    request_id: &str,
) {
    task.recorded_status = None;
    match outcome {
        GenerativeQueryOutcome::Pending => {
            task.request_id = request_id.to_string();
            task.submission = SubmissionPhase::Waiting {
                request_id: request_id.to_string(),
                can_query: true,
            };
        }
        GenerativeQueryOutcome::Ready(reply) => {
            task.request_id.clone_from(&reply.request_id);
            task.candidate_bytes = Some(reply.image_bytes);
            task.submission = SubmissionPhase::Candidate {
                request_id: reply.request_id,
            };
        }
        GenerativeQueryOutcome::Failed { code } => {
            task.submission = SubmissionPhase::Failed {
                code,
                request_id: request_id.to_string(),
            };
        }
        GenerativeQueryOutcome::Unsupported => match &mut task.submission {
            SubmissionPhase::Unknown { can_query, .. } => {
                *can_query = false;
            }
            SubmissionPhase::Waiting { request_id, .. } => {
                task.submission = SubmissionPhase::Unknown {
                    attempt: task.attempt,
                    code: "query_unsupported".to_string(),
                    request_id: request_id.clone(),
                    can_query: false,
                };
            }
            _ => {}
        },
    }
}

fn placement_basis(
    session: &crate::Session,
    document: &lumicraft_core::EditDocument,
    o_size: (u32, u32),
) -> lumicraft_core::PlacementBasis {
    lumicraft_core::PlacementBasis {
        source_hex: session.source.identity.as_hex(),
        o_width: o_size.0,
        o_height: o_size.1,
        mapping_key: lumicraft_core::placement_mapping_key(
            document.framing,
            document.crop,
            document.frame_extras.as_ref(),
        ),
        layer_key: lumicraft_core::placement_layer_key(document.layer_composition.as_ref()),
    }
}

fn draft_matches(
    draft: Option<&DraftRuntime>,
    draft_id: u64,
    token: &StateToken,
    epoch: u64,
) -> bool {
    !token.has_draft
        && draft.is_some_and(|draft| {
            draft.id == draft_id
                && draft.activation == token.activation
                && draft.variant_id == token.variant_id
                && draft.baseline_revision == token.revision
                && draft.epoch == epoch
        })
}

struct BackgroundTreePlan {
    tree: LayerComposition,
    background_node_id: u64,
    replaced: bool,
    disabled_matches: Vec<u64>,
}

fn document_without_expansion(document: &EditDocument) -> EditDocument {
    let mut copy = document.clone();
    if let Some(segment) = copy.generative.as_mut()
        && let Some(expansion) = segment.expansion.as_mut()
    {
        expansion.enabled = false;
    }
    copy
}

fn default_photo_tree() -> LayerComposition {
    let mut tree = LayerComposition::new();
    tree.root.children.push(LayerNode {
        id: 2,
        name: "当前照片".to_string(),
        kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
            instance: false,
            subject_cutout: false,
        }),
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
    });
    tree
}

fn layer_is_content(node: &LayerNode) -> bool {
    matches!(
        node.kind,
        LayerKind::Group | LayerKind::Photo(_) | LayerKind::Solid(_)
    )
}

fn tree_node_path(node: &LayerNode, id: u64) -> Option<Vec<usize>> {
    if node.id == id {
        return Some(Vec::new());
    }
    for (index, child) in node.children.iter().enumerate() {
        if let Some(tail) = tree_node_path(child, id) {
            let mut path = vec![index];
            path.extend(tail);
            return Some(path);
        }
    }
    None
}

fn tree_node_at<'a>(node: &'a LayerNode, path: &[usize]) -> &'a LayerNode {
    let mut current = node;
    for &index in path {
        current = &current.children[index];
    }
    current
}

fn tree_node_at_mut<'a>(node: &'a mut LayerNode, path: &[usize]) -> &'a mut LayerNode {
    let mut current = node;
    for &index in path {
        current = &mut current.children[index];
    }
    current
}

fn tree_path_locked(root: &LayerNode, path: &[usize]) -> bool {
    if root.locked {
        return true;
    }
    for depth in 1..=path.len() {
        if tree_node_at(root, &path[..depth]).locked {
            return true;
        }
    }
    false
}

fn find_layer_node_mut(node: &mut LayerNode, id: u64) -> Option<&mut LayerNode> {
    if node.id == id {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_layer_node_mut(child, id) {
            return Some(found);
        }
    }
    None
}

fn find_background_for_path(node: &LayerNode, subject_id: u64) -> Option<Vec<usize>> {
    fn walk(node: &LayerNode, subject_id: u64, prefix: &mut Vec<usize>) -> Option<Vec<usize>> {
        for (index, child) in node.children.iter().enumerate() {
            prefix.push(index);
            if child.background_for == Some(subject_id) && layer_is_content(child) {
                return Some(prefix.clone());
            }
            if let Some(found) = walk(child, subject_id, prefix) {
                return Some(found);
            }
            prefix.pop();
        }
        None
    }
    walk(node, subject_id, &mut Vec::new())
}

enum AdoptedTarget {
    Generative,
    LayerComposition,
}

fn apply_spatial_change(document: &mut EditDocument, change: &GenerativeSpatialChange) {
    if let Some(crop) = &change.crop {
        document.crop = *crop;
    }
    if let Some(framing) = change.framing {
        document.framing = framing;
    }
    if let Some(extras) = &change.frame_extras {
        document.frame_extras.clone_from(extras);
    }
    if let Some(layer_composition) = &change.layer_composition {
        document.layer_composition.clone_from(layer_composition);
    }
}

fn apply_adopted_update_to_document(
    doc: &mut EditDocument,
    req: &GenerativeAdoptedUpdate,
) -> Result<AdoptedTarget, ServiceError> {
    let action = req.action.as_str();
    if !matches!(action, "disable" | "enable" | "remove") {
        return Err(error("adopted_action"));
    }
    match req.kind.as_str() {
        "patch" => {
            let Some(segment) = doc.generative.as_mut() else {
                return Err(error("adopted_missing"));
            };
            let Some(patch) = segment.patches.iter_mut().find(|patch| patch.id == req.id) else {
                return Err(error("adopted_missing"));
            };
            match action {
                "disable" => patch.enabled = false,
                "enable" => patch.enabled = true,
                _ => segment.patches.retain(|patch| patch.id != req.id),
            }
            Ok(AdoptedTarget::Generative)
        }
        "expansion" => {
            let Some(segment) = doc.generative.as_mut() else {
                return Err(error("adopted_missing"));
            };
            let Some(expansion) = segment.expansion.as_mut() else {
                return Err(error("adopted_missing"));
            };
            match action {
                "disable" => expansion.enabled = false,
                "enable" => expansion.enabled = true,
                _ => segment.expansion = None,
            }
            Ok(AdoptedTarget::Generative)
        }
        "background" => {
            let subject_id = req
                .id
                .parse::<u64>()
                .map_err(|_| error("adopted_missing"))?;
            let Some(tree) = doc.layer_composition.as_mut() else {
                return Err(error("adopted_missing"));
            };
            let path = find_background_for_path(&tree.root, subject_id)
                .ok_or_else(|| error("adopted_missing"))?;
            let node = tree_node_at_mut(&mut tree.root, &path);
            match action {
                "disable" => node.visible = false,
                "enable" => node.visible = true,
                _ => {
                    if path.len() < 2 {
                        return Err(error("adopted_missing"));
                    }
                    let parent_path = &path[..path.len() - 1];
                    let index = *path.last().ok_or_else(|| error("adopted_missing"))?;
                    tree_node_at_mut(&mut tree.root, parent_path)
                        .children
                        .remove(index);
                }
            }
            tree.validate().map_err(|_| error("layer_tree_invalid"))?;
            Ok(AdoptedTarget::LayerComposition)
        }
        _ => Err(error("adopted_kind")),
    }
}

fn max_layer_node_id(node: &LayerNode) -> u64 {
    node.children
        .iter()
        .map(|child| max_layer_node_id(child).max(child.id))
        .fold(node.id, u64::max)
}

fn effective_layer_tree(document: &EditDocument) -> Result<LayerComposition, ServiceError> {
    let tree = document
        .layer_composition
        .clone()
        .filter(|tree| !tree.root.children.is_empty())
        .unwrap_or_else(default_photo_tree);
    tree.validate().map_err(|_| error("layer_tree_invalid"))?;
    Ok(tree)
}

fn validate_background_subject(
    document: &EditDocument,
    subject_id: Option<u64>,
    check_locks: bool,
) -> Result<LayerComposition, ServiceError> {
    let tree = effective_layer_tree(document)?;
    let id = subject_id.ok_or_else(|| error("background_subject"))?;
    let path = tree_node_path(&tree.root, id)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| error("background_subject"))?;
    if !layer_is_content(tree_node_at(&tree.root, &path)) {
        return Err(error("background_subject"));
    }
    if check_locks && tree_path_locked(&tree.root, &path) {
        return Err(error("subject_locked"));
    }
    Ok(tree)
}

fn background_layer_node(
    id: u64,
    subject_id: u64,
    asset: CompositionAssetRef,
    scale_percent: u16,
) -> LayerNode {
    LayerNode {
        id,
        name: "生成背景".to_string(),
        kind: LayerKind::Photo(PhotoSource::ManagedImage { asset }),
        visible: true,
        locked: false,
        opacity: 100,
        blend: LayerBlendMode::Normal,
        transform: NodeTransform {
            scale_percent,
            ..NodeTransform::default()
        },
        mask: None,
        shadow: None,
        stroke: None,
        clip_to: None,
        background_for: Some(subject_id),
        children: Vec::new(),
    }
}

fn plan_background_tree(
    mut tree: LayerComposition,
    subject_id: u64,
    asset: CompositionAssetRef,
    scale_percent: u16,
) -> Result<BackgroundTreePlan, ServiceError> {
    tree.validate().map_err(|_| error("layer_tree_invalid"))?;
    let subject_path = tree_node_path(&tree.root, subject_id)
        .filter(|path| !path.is_empty())
        .ok_or_else(|| error("background_subject"))?;
    let subject = tree_node_at(&tree.root, &subject_path);
    if !layer_is_content(subject) {
        return Err(error("background_subject"));
    }
    if tree_path_locked(&tree.root, &subject_path) {
        return Err(error("subject_locked"));
    }
    let existing_path = find_background_for_path(&tree.root, subject_id);
    if let Some(path) = existing_path.as_ref() {
        if subject_path.starts_with(path) {
            return Err(error("background_relation"));
        }
        if tree_path_locked(&tree.root, path) {
            return Err(error("background_locked"));
        }
    }
    let mut disabled_matches = Vec::new();
    for child in &subject.children {
        if let LayerKind::Adjustment(params) = &child.kind
            && !params.match_source.is_empty()
        {
            if child.locked {
                return Err(error("match_locked"));
            }
            disabled_matches.push(child.id);
        }
    }
    let (node_id, replaced) = match existing_path.as_ref() {
        Some(path) => (tree_node_at(&tree.root, path).id, true),
        None => (max_layer_node_id(&tree.root) + 1, false),
    };
    let new_node = background_layer_node(node_id, subject_id, asset, scale_percent);
    if let Some(path) = existing_path {
        *tree_node_at_mut(&mut tree.root, &path) = new_node;
    } else {
        let mut insert_path = subject_path;
        let mut seen = std::collections::HashSet::new();
        loop {
            if !seen.insert(insert_path.clone()) {
                return Err(error("layer_tree_invalid"));
            }
            let clip = tree_node_at(&tree.root, &insert_path).clip_to;
            let Some(target) = clip else {
                break;
            };
            if target == subject_id {
                return Err(error("layer_tree_invalid"));
            }
            insert_path =
                tree_node_path(&tree.root, target).ok_or_else(|| error("layer_tree_invalid"))?;
        }
        let parent_path = &insert_path[..insert_path.len() - 1];
        let index = *insert_path
            .last()
            .ok_or_else(|| error("layer_tree_invalid"))?;
        tree_node_at_mut(&mut tree.root, parent_path)
            .children
            .insert(index, new_node);
    }
    let subject_mut = find_layer_node_mut(&mut tree.root, subject_id)
        .ok_or_else(|| error("background_subject"))?;
    for child in &mut subject_mut.children {
        if let LayerKind::Adjustment(_) = &child.kind
            && disabled_matches.contains(&child.id)
        {
            child.visible = false;
        }
    }
    tree.validate().map_err(|_| error("layer_tree_invalid"))?;
    Ok(BackgroundTreePlan {
        tree,
        background_node_id: node_id,
        replaced,
        disabled_matches,
    })
}
