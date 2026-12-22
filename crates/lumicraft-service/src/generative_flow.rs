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
    CredentialStore, DEFAULT_BLEND_RADIUS, DraftStatusView, GENERATIVE_MODEL_DEFAULT,
    GENERATIVE_MODELS, GENERATIVE_PROVIDER, GENERATIVE_SERVICE, GenerativeConfirmReceipt,
    GenerativeDraftInput, GenerativeDraftView, GenerativeOperation, GenerativePreferenceView,
    GenerativePricing, GenerativeQueryOutcome, GenerativeRequest, GenerativeTransport,
    MAX_BLEND_RADIUS, OperationAvailability, PendingOutcome, SubmissionPhase, validate_api_key,
    validate_result_url,
};
use crate::generative_package::{DraftRuntime, LocalMaskData, PackageInput, prepare_send_package};
use lumicraft_core::{
    Extent, GenerativeBinding, GenerativePatchData, GenerativeSegment, ImagingSnapshot, RenderPlan,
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
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GenerativeAdoptView {
    pub patch_id: String,
    pub object_id: String,
    pub content_id: String,
    pub revision: u64,
    pub description: String,
}

struct StateToken {
    activation: u64,
    variant_id: String,
    revision: u64,
    has_draft: bool,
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
        let mut patches = Vec::with_capacity(segment.patches.len());
        for patch in &segment.patches {
            if !patch.enabled {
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
        Ok(Some(GenerativeBinding {
            segment: segment.clone(),
            patches,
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
        let config = archive.generative_config(GENERATIVE_SERVICE)?.unwrap_or(
            crate::archive::GenerativeConfigRecord {
                service: GENERATIVE_SERVICE.to_string(),
                enabled: false,
                model: GENERATIVE_MODEL_DEFAULT.to_string(),
                updated_at: 0,
            },
        );
        let store = { crate::lock(&self.generative)?.credential.clone() };
        let (configured, credential_reason) = match store {
            None => (false, Some("credential_store_unavailable")),
            Some(store) => match store.load() {
                Ok(Some(secret)) if !secret.trim().is_empty() => (true, None),
                Ok(_) => (false, Some("credential_missing")),
                Err(_) => (false, Some("credential_unavailable")),
            },
        };
        let operation_reason = if config.enabled {
            if configured {
                None
            } else {
                Some(credential_reason.unwrap_or("credential_missing"))
            }
        } else {
            Some("disabled")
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
        let store = crate::lock(&self.generative)?
            .credential
            .clone()
            .ok_or_else(|| ServiceError::Generative("credential_store_unavailable".to_string()))?;
        store
            .save(&key)
            .map_err(|code| ServiceError::Generative(code.to_string()))?;
        crate::lock(&self.generative)?.bump_epoch();
        self.generative_preferences()
    }

    /// 移除已保存的 API 密钥，并推进确认代次；已采用结果不受影响。
    ///
    /// # Errors
    ///
    /// 凭据存储不可用／删除失败或运行时锁损坏。
    pub fn generative_remove_credential(&self) -> Result<GenerativePreferenceView, ServiceError> {
        let store = crate::lock(&self.generative)?
            .credential
            .clone()
            .ok_or_else(|| ServiceError::Generative("credential_store_unavailable".to_string()))?;
        store
            .remove()
            .map_err(|code| ServiceError::Generative(code.to_string()))?;
        crate::lock(&self.generative)?.bump_epoch();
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
        let epoch = {
            let mut runtime = crate::lock(&self.generative)?;
            runtime.draft = None;
            runtime.pending_outcomes.clear();
            runtime.confirm_epoch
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

        let (session, document, revision, activation, variant_id) = {
            let state = crate::lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.has_draft() {
                return Err(error("uncommitted_draft"));
            }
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
            )
        };

        let (work_size, work): ((u32, u32), Option<Srgb8>) =
            if input.operation == GenerativeOperation::Background {
                let snapshot =
                    lumicraft_io::snapshot_with_document(&session.source, &document, revision);
                let extent = Extent::new(
                    session.source.effective_size.0,
                    session.source.effective_size.1,
                );
                let output = snapshot.geometry(extent)?.output();
                ((output.width, output.height), None)
            } else {
                let rendered = self.render_document_preview(
                    &session,
                    &document,
                    revision,
                    RenderTarget::Full,
                    &[],
                    None,
                    None,
                )?;
                ((rendered.width, rendered.height), Some(rendered))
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
        let target_mask = decode(input.mask_png_base64.as_deref())?;
        let protect_mask = decode(input.protect_png_base64.as_deref())?;
        let blend_radius = match input.blend_radius {
            Some(radius) if radius > MAX_BLEND_RADIUS => return Err(error("blend_radius_range")),
            Some(radius) => radius,
            None => DEFAULT_BLEND_RADIUS,
        };
        let expand = input.expand.unwrap_or_default();
        let inner_seam = input.inner_seam.unwrap_or(0);
        let basis = placement_basis(&session, &document, work_size)?;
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

        let mut runtime = crate::lock(&self.generative)?;
        if runtime.confirm_epoch != epoch {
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

    fn generative_preview_bytes(
        &self,
        draft_id: u64,
        image: bool,
    ) -> Result<Vec<u8>, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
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
        if !matches!(
            draft.submission,
            SubmissionPhase::Submitting { .. } | SubmissionPhase::Candidate { .. }
        ) {
            draft.confirmation = None;
            draft.confirmed = false;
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
        Ok(())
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
        let state_token = self.generative_state_token()?;
        let mut runtime = crate::lock(&self.generative)?;
        if !draft_matches(
            runtime.draft.as_ref(),
            draft_id,
            &state_token,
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
        let Some(draft) = runtime.draft.as_mut() else {
            return Err(ServiceError::Stale("generative_confirmation"));
        };
        if matches!(
            draft.submission,
            SubmissionPhase::Submitting { .. } | SubmissionPhase::Candidate { .. }
        ) || draft.confirmation != Some(token)
        {
            return Err(ServiceError::Stale("generative_confirmation"));
        }
        let attempt = draft.attempt_seq.wrapping_add(1).max(1);
        draft.attempt_seq = attempt;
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
        let runtime_handle = Arc::clone(&self.generative);
        let spawned = std::thread::Builder::new()
            .name("lumicraft-generative-submit".to_string())
            .spawn(move || {
                let cancel_fn = || cancel.load(Ordering::SeqCst);
                let outcome = transport.submit(&request, &cancel_fn);
                if let Ok(mut runtime) = runtime_handle.lock() {
                    runtime.last_completed_attempt = runtime.last_completed_attempt.wrapping_add(1);
                    runtime.pending_outcomes.push(PendingOutcome {
                        draft_id,
                        attempt,
                        outcome,
                    });
                }
            });
        if spawned.is_err() {
            if let Some(draft) = runtime.draft.as_mut() {
                draft.cancel = None;
                draft.confirmed = false;
                draft.submission = SubmissionPhase::Failed {
                    code: "submit_spawn".to_string(),
                    request_id: String::new(),
                };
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
        let request_id = draft.request_id.clone();
        match &draft.submission {
            SubmissionPhase::Submitting { .. } => {
                if let Some(cancel) = draft.cancel.as_ref() {
                    cancel.store(true, Ordering::SeqCst);
                }
                draft.cancel = None;
                draft.submission = SubmissionPhase::Cancelled {
                    request_id,
                    remote_cancelled: false,
                };
            }
            SubmissionPhase::Unknown { .. } | SubmissionPhase::Waiting { .. } => {
                draft.submission = SubmissionPhase::Cancelled {
                    request_id,
                    remote_cancelled: false,
                };
            }
            _ => return Err(error("nothing_to_cancel")),
        }
        Ok(draft_view(draft))
    }

    /// 查询同一请求的结果；不重新提交生成。
    ///
    /// # Errors
    ///
    /// 草稿过期、当前状态没有可查询请求或传输未安装。
    pub fn generative_request_query(
        &self,
        draft_id: u64,
    ) -> Result<GenerativeDraftView, ServiceError> {
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let (request_id, transport) = {
            let runtime = crate::lock(&self.generative)?;
            if !draft_matches(
                runtime.draft.as_ref(),
                draft_id,
                &token,
                runtime.confirm_epoch,
            ) {
                drop(runtime);
                let mut runtime = crate::lock(&self.generative)?;
                if runtime
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.id == draft_id)
                {
                    runtime.draft = None;
                }
                return Err(ServiceError::Stale("generative_draft"));
            }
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
        match outcome {
            GenerativeQueryOutcome::Pending => {
                draft.submission = SubmissionPhase::Waiting {
                    request_id,
                    can_query: true,
                };
            }
            GenerativeQueryOutcome::Ready(reply) => {
                draft.apply_query_ready(reply);
            }
            GenerativeQueryOutcome::Failed { code } => {
                draft.submission = SubmissionPhase::Failed { code, request_id };
            }
            GenerativeQueryOutcome::Unsupported => match &mut draft.submission {
                SubmissionPhase::Unknown { can_query, .. } => {
                    *can_query = false;
                }
                SubmissionPhase::Waiting { .. } => {
                    draft.submission = SubmissionPhase::Unknown {
                        attempt: draft.attempt_seq,
                        code: "query_unsupported".to_string(),
                        request_id,
                        can_query: false,
                    };
                }
                _ => {}
            },
        }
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
        self.settle_generative_outcomes();
        let token = self.generative_state_token()?;
        let (package, candidate, basis, request_id, operation, description) = {
            let runtime = crate::lock(&self.generative)?;
            if !draft_matches(
                runtime.draft.as_ref(),
                draft_id,
                &token,
                runtime.confirm_epoch,
            ) {
                drop(runtime);
                let mut runtime = crate::lock(&self.generative)?;
                if runtime
                    .draft
                    .as_ref()
                    .is_some_and(|draft| draft.id == draft_id)
                {
                    runtime.draft = None;
                }
                return Err(ServiceError::Stale("generative_draft"));
            }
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
            edge_feather: 0,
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
        crate::lock(&self.generative)?.draft = None;
        Ok(GenerativeAdoptView {
            patch_id,
            object_id: meta.object_id,
            content_id: meta.content_id,
            revision: snapshot.revision,
            description,
        })
    }

    /// 把后台完成回执按当前照片、版本、修订与阶段落定；不匹配者丢弃。
    fn settle_generative_outcomes(&self) {
        let Ok(token) = self.generative_state_token() else {
            return;
        };
        let Ok(mut runtime) = crate::lock(&self.generative) else {
            return;
        };
        let pending: Vec<PendingOutcome> = std::mem::take(&mut runtime.pending_outcomes);
        if pending.is_empty() {
            return;
        }
        let epoch = runtime.confirm_epoch;
        let Some(draft) = runtime.draft.as_mut() else {
            return;
        };
        for item in pending {
            let matches = !token.has_draft
                && draft.id == item.draft_id
                && draft.epoch == epoch
                && draft.activation == token.activation
                && draft.variant_id == token.variant_id
                && draft.baseline_revision == token.revision
                && matches!(
                    draft.submission,
                    SubmissionPhase::Submitting { attempt } if attempt == item.attempt
                );
            if matches {
                draft.apply_outcome(item.attempt, item.outcome);
            }
        }
    }

    fn generative_state_token(&self) -> Result<StateToken, ServiceError> {
        let state = crate::lock(&self.state)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        Ok(StateToken {
            activation: state.activation_id,
            variant_id: state
                .variant
                .as_ref()
                .map(|variant| variant.variant_id.clone())
                .unwrap_or_default(),
            revision: ledger.revision(),
            has_draft: ledger.has_draft(),
        })
    }
}

/// 冻结采用时的放置依据：原片身份、O 尺寸、源到 O 映射与影响位置的图层结构摘要。
fn placement_basis(
    session: &crate::Session,
    document: &lumicraft_core::EditDocument,
    o_size: (u32, u32),
) -> Result<lumicraft_core::PlacementBasis, ServiceError> {
    let source_hex = session.source.identity.as_hex();
    let mapping_key = lumicraft_core::digest(&[
        "framing".to_string(),
        serde_json::to_string(&document.framing)
            .map_err(|_| ServiceError::Fault("generative.basis"))?,
        "crop".to_string(),
        serde_json::to_string(&document.crop).unwrap_or_default(),
        "frame_extras".to_string(),
        serde_json::to_string(&document.frame_extras).unwrap_or_default(),
    ]);
    let layer_key = lumicraft_core::digest(&[
        "layers".to_string(),
        serde_json::to_string(&document.layer_composition).unwrap_or_default(),
    ]);
    Ok(lumicraft_core::PlacementBasis {
        source_hex,
        o_width: o_size.0,
        o_height: o_size.1,
        mapping_key,
        layer_key,
    })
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
