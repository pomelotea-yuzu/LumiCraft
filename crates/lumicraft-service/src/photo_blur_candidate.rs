//! V4-15/4 · 自动景深候选：临时深度附件、所见参数与一次事务采用。
//!
//! 估计就绪后，候选只活在服务端私有状态里：前端每次改焦点/区间/参数时更新候选，
//! 每次变化推进候选代次；预览用正式照片配方 + 临时深度附件求值（不写编辑、不进历史）。
//! 采用命令携带候选身份与最新正常效果帧的呈现凭据；服务核对照片绑定、版本修订、
//! 候选代次与该帧参数，再一次事务写入深度对象与段。提交成功但回执丢失时按原事务身份
//! 查询结算，重复查询返回同一结算，历史仍只有一次采用。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::items_after_statements,
    reason = "候选/覆盖预览的坐标与颜色换算受有界深度栅格钳制；候选事务集中在一处便于审计"
)]

use std::sync::Arc;

use lumicraft_core::{
    AnalysisRequestKey, CoverageRect, DEPTH_INTERPRETATION_V2, DEPTH_OBJECT_VERSION_V2,
    DepthObjectRefV2, DepthSource, EditDocument, PhotoBlurSegment,
};

use crate::depth::{DEPTH_H, DEPTH_W, RawDepth, encode_raster_v2, sample_focus_depth};
use crate::error::ServiceError;
use crate::lens::PhotoBlurDepthAttachment;
use crate::{EditorService, lock};

/// 候选预览帧凭据：最近一次正常效果帧的计划身份与版本。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CandidatePreviewFrame {
    pub(crate) plan_id: String,
    pub(crate) seq: u64,
    pub(crate) revision: u64,
    pub(crate) edit_generation: u64,
    pub(crate) generation: u64,
}

/// 服务端景深候选：临时深度、参数与焦点；只在采用成功后才转成档库对象。
#[derive(Debug, Clone)]
pub(crate) struct PhotoBlurCandidateState {
    pub(crate) request_id: u64,
    pub(crate) activation: u64,
    pub(crate) ticket_generation: u64,
    pub(crate) key: AnalysisRequestKey,
    pub(crate) raw: RawDepth,
    pub(crate) provider_version: String,
    pub(crate) raster: Arc<[u8]>,
    pub(crate) content_hex: String,
    pub(crate) segment: PhotoBlurSegment,
    pub(crate) focus_x: f32,
    pub(crate) focus_y: f32,
    pub(crate) focus_depth: f32,
    pub(crate) generation: u64,
    pub(crate) last_preview: Option<CandidatePreviewFrame>,
}

/// 一次候选更新请求：前端带当前段与可选焦点（源图归一坐标）。
#[derive(Debug, Clone)]
pub struct PhotoBlurCandidateUpdate {
    pub activation: Option<u64>,
    pub request_id: u64,
    pub segment: PhotoBlurSegment,
    pub focus_x: Option<f32>,
    pub focus_y: Option<f32>,
}

/// 候选更新回执：候选身份、当前焦点与焦深。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurCandidateAck {
    pub request_id: u64,
    pub generation: u64,
    pub focus_x: f32,
    pub focus_y: f32,
    pub focus_depth: f32,
    pub key: String,
}

/// 采用请求：候选身份 + 最新正常效果帧的呈现凭据。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurAdoptRequest {
    #[serde(default)]
    pub activation: Option<u64>,
    pub request_id: u64,
    pub generation: u64,
    pub frame_plan_id: String,
    pub frame_seq: u64,
    pub frame_revision: u64,
    #[serde(default)]
    pub frame_edit_generation: Option<u64>,
}

/// 采用结算：按原事务身份可查，重复查询返回同一结算。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurAdoptSettlement {
    pub status: &'static str,
    pub request_id: u64,
    pub generation: u64,
    pub plan_id: String,
    pub revision: u64,
    pub object_id: String,
    pub focus_depth: f32,
    pub changed: bool,
    pub request_id_u64: u64,
}

/// 有界采用结算日志条数。
const ADOPT_LOG_CAP: usize = 32;

fn temp_object_id(request_id: u64) -> String {
    format!("candidate-depth-v2-{request_id:016x}")
}

impl EditorService {
    /// 更新景深候选（焦点/区间/参数）。每次内容变化推进候选代次。
    ///
    /// # Errors
    /// 候选不存在或已过期、焦点落在无有效深度处、坏段、激活/版本上下文已变。
    pub fn update_photo_blur_candidate(
        &self,
        req: &PhotoBlurCandidateUpdate,
    ) -> Result<PhotoBlurCandidateAck, ServiceError> {
        // 先锁状态 → 深度槽 → 候选槽（固定顺序避免死锁）。
        let state = lock(&self.state)?;
        let slot = lock(&self.depth_slot)?;
        let depth_candidate = slot
            .candidate
            .as_ref()
            .filter(|c| {
                c.purpose == crate::depth::DepthPurpose::DepthOfField
                    && c.request_id == req.request_id
                    && c.ticket.activation == state.activation_id
                    && c.ticket.generation == state.analysis.generation
                    && state.analysis.key.as_ref() == Some(&c.key)
            })
            .cloned()
            .ok_or(ServiceError::Stale("depth.candidates"))?;
        let activation = state.activation_id;
        let ticket_generation = state.analysis.generation;
        let key = depth_candidate.key.clone();
        drop(slot);
        drop(state);

        let mut candidate_slot = lock(&self.photo_blur_candidate)?;
        let (prev_focus, prev_generation, prev_segment) = candidate_slot
            .as_ref()
            .filter(|state| state.request_id == req.request_id && state.activation == activation)
            .map_or((None, 0u64, None), |state| {
                (
                    Some((state.focus_x, state.focus_y, state.focus_depth)),
                    state.generation,
                    Some(state.segment.clone()),
                )
            });
        // 焦点：带点时采样；无效落点保留上次焦点并明确报错。
        let (focus_x, focus_y, focus_depth) = match (req.focus_x, req.focus_y) {
            (Some(fx), Some(fy)) => {
                if !fx.is_finite()
                    || !fy.is_finite()
                    || !(0.0..1.0).contains(&fx)
                    || !(0.0..1.0).contains(&fy)
                {
                    return Err(ServiceError::Fault("depth.focus_invalid"));
                }
                let depth = sample_focus_depth(&depth_candidate.raw, fx, fy)?;
                (fx, fy, depth)
            }
            _ => {
                if let Some(previous) = prev_focus {
                    previous
                } else {
                    // 首次候选必须带有效焦点；沿用段里的焦点采样。
                    let dof = req
                        .segment
                        .depth
                        .as_ref()
                        .ok_or(ServiceError::Fault("depth.segment"))?;
                    let depth = sample_focus_depth(&depth_candidate.raw, dof.focus_x, dof.focus_y)?;
                    (dof.focus_x, dof.focus_y, depth)
                }
            }
        };
        let raster: Arc<[u8]> =
            encode_raster_v2(&depth_candidate.raw, &depth_candidate.proxy_rgba).into();
        let content_hex = lumicraft_core::digest_bytes(&raster);
        let depth_ref = DepthObjectRefV2 {
            object_id: temp_object_id(req.request_id),
            version: DEPTH_OBJECT_VERSION_V2,
            interpretation: DEPTH_INTERPRETATION_V2,
            model_signature: depth_candidate.provider_version.clone(),
            source_hex: key.source_hex.clone(),
            develop_key: key.develop_key.clone(),
            source_width: DEPTH_W,
            source_height: DEPTH_H,
            rect: depth_candidate.raw.rect,
            content_hex: content_hex.clone(),
        };
        let mut segment = req.segment.clone();
        let dof = segment
            .depth
            .as_mut()
            .ok_or(ServiceError::Fault("depth.segment"))?;
        dof.source = DepthSource::Auto;
        dof.enabled = true;
        dof.focus_x = focus_x;
        dof.focus_y = focus_y;
        dof.focus_depth = focus_depth;
        dof.depth_ref = Some(depth_ref);
        segment
            .validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        // 内容相同不推进代次（避免同一画面重复推进帧身份）。
        let changed = prev_segment
            .as_ref()
            .is_none_or(|prev| prev.canonical() != segment.canonical());
        let generation = if changed {
            prev_generation + 1
        } else {
            prev_generation.max(1)
        };
        let key_identity = key.identity();
        *candidate_slot = Some(PhotoBlurCandidateState {
            request_id: req.request_id,
            activation,
            ticket_generation,
            key,
            raw: depth_candidate.raw.clone(),
            provider_version: depth_candidate.provider_version.clone(),
            raster,
            content_hex,
            segment: segment.clone(),
            focus_x,
            focus_y,
            focus_depth,
            generation,
            // 参数或焦点变化后，旧帧不能作为采用凭据。
            last_preview: if changed {
                None
            } else {
                candidate_slot.as_ref().and_then(|s| s.last_preview.clone())
            },
        });
        Ok(PhotoBlurCandidateAck {
            request_id: req.request_id,
            generation,
            focus_x,
            focus_y,
            focus_depth,
            key: key_identity,
        })
    }

    /// 丢弃当前景深候选（取消/切手工/换片/采用成功）。
    pub fn leave_photo_blur_candidate(&self) {
        if let Ok(mut slot) = self.photo_blur_candidate.lock() {
            *slot = None;
        }
    }

    /// 预览用：当前候选文档与临时深度附件。`None` 表示当前没有有效候选。
    ///
    /// 只在候选仍属于当前激活、当前分析键与当前修订时返回；过期候选不参与预览。
    /// 调用方已持有状态锁时传调用点上下文，本函数不再重复取状态锁（避免自锁）。
    pub(crate) fn photo_blur_candidate_preview(
        &self,
        base: &EditDocument,
        revision: u64,
        activation: u64,
        live_key: Option<&AnalysisRequestKey>,
        analysis_generation: u64,
        ledger_revision: u64,
    ) -> Result<Option<(EditDocument, PhotoBlurDepthAttachment, u64)>, ServiceError> {
        if ledger_revision != revision {
            return Ok(None);
        }
        let slot = lock(&self.photo_blur_candidate)?;
        let Some(candidate) = slot.as_ref() else {
            return Ok(None);
        };
        let Some(live_key) = live_key else {
            return Ok(None);
        };
        if candidate.activation != activation
            || candidate.key != *live_key
            || analysis_generation != candidate.ticket_generation
        {
            return Ok(None);
        }
        // 候选段替换确认文档的 photo_blur；其余编辑原样保留。
        let mut document = base.clone();
        document.photo_blur = Some(candidate.segment.clone());
        let bytes = u64::try_from(candidate.raster.len())
            .map_err(|_| ServiceError::Budget("depth_raster_overflow"))?;
        let lease = Arc::new(
            self.budget
                .try_acquire(crate::budget::BudgetKind::External, bytes)?,
        );
        let ops = lumicraft_core::LensOps {
            raster: candidate.raster.clone(),
            rect: candidate.raw.rect,
            source_width: DEPTH_W,
            source_height: DEPTH_H,
            focus_x: candidate.focus_x,
            focus_y: candidate.focus_y,
            focus_depth: candidate.focus_depth,
            strength_percent: 100,
            interpretation: DEPTH_INTERPRETATION_V2,
            content_identity: candidate.content_hex.clone(),
        };
        Ok(Some((
            document,
            PhotoBlurDepthAttachment { ops, _lease: lease },
            candidate.generation,
        )))
    }

    /// 记录最近一次正常效果帧的计划身份（用于采用凭据核对）。
    pub(crate) fn record_photo_blur_candidate_preview(
        &self,
        plan_id: &str,
        seq: u64,
        revision: u64,
        edit_generation: u64,
        generation: u64,
        observation: &crate::preview::Observation,
    ) {
        if *observation != crate::preview::Observation::After {
            return;
        }
        if let Ok(mut slot) = self.photo_blur_candidate.lock()
            && let Some(candidate) = slot.as_mut()
            && candidate.generation == generation
        {
            candidate.last_preview = Some(CandidatePreviewFrame {
                plan_id: plan_id.to_string(),
                seq,
                revision,
                edit_generation,
                generation,
            });
        }
    }

    /// 按原候选与帧凭据一次事务采用自动景深。
    ///
    /// # Errors
    /// 候选/帧凭据/修订/绑定不符、焦点无效、冻结、档库写失败或预算不足。
    #[allow(clippy::too_many_lines, clippy::needless_pass_by_value)]
    pub fn adopt_photo_blur_candidate(
        &self,
        req: PhotoBlurAdoptRequest,
    ) -> Result<PhotoBlurAdoptSettlement, ServiceError> {
        // 幂等：按原事务身份查询已记录的结算，重复请求返回同一结果（历史仍只一步）。
        if let Some(settled) = self.find_photo_blur_adopt(&req) {
            return Ok(settled);
        }
        let (candidate, live, revision, variant_id, document, versions, binding, archive, expected) = {
            let state = lock(&self.state)?;
            let slot = lock(&self.photo_blur_candidate)?;
            let candidate = slot
                .as_ref()
                .filter(|c| {
                    c.request_id == req.request_id
                        && c.activation == state.activation_id
                        && c.generation == req.generation
                })
                .cloned()
                .ok_or(ServiceError::Stale("blur.candidate"))?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            // 帧凭据：候选代次与最新正常效果帧必须一致，且画面参数来自同一次所见。
            let Some(frame) = candidate.last_preview.as_ref() else {
                return Err(ServiceError::Stale("blur.adopt_frame"));
            };
            if frame.generation != candidate.generation
                || frame.plan_id != req.frame_plan_id
                || frame.seq != req.frame_seq
                || frame.revision != req.frame_revision
                || req
                    .frame_edit_generation
                    .is_some_and(|g| g != frame.edit_generation)
            {
                return Err(ServiceError::Stale("blur.adopt_frame"));
            }
            if ledger.revision() != req.frame_revision
                || ledger.revision() != frame.revision
                || ledger.gesture_owned()
            {
                return Err(ServiceError::Stale("blur.adopt_revision"));
            }
            let live = state
                .analysis
                .key
                .as_ref()
                .ok_or(ServiceError::Stale("depth.candidates"))?
                .clone();
            let variant_id = state
                .variant
                .as_ref()
                .map_or_else(String::new, |v| v.variant_id.clone());
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let expected_token = archive.variant_revision_token(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
            )?;
            let upstream = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                ledger.confirmed(),
                ledger.revision(),
            )
            .upstream_only();
            (
                candidate,
                live,
                ledger.revision(),
                variant_id,
                ledger.confirmed().clone(),
                upstream.versions.clone(),
                binding,
                archive,
                expected_token,
            )
        };
        if candidate.key != live {
            return Err(ServiceError::Stale("depth.input"));
        }
        let key_generation = {
            let state = lock(&self.state)?;
            state.analysis.generation
        };
        if candidate.ticket_generation != key_generation {
            return Err(ServiceError::Stale("depth.input"));
        }
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let object_id = format!("depth-v2-{nanos:016x}-{}", crate::depth::next_object_seq());
        // 组装最终段：候选段 + 真实对象引用（对象 ID 与内容摘要）。
        let mut photo = candidate.segment.clone();
        let dof = photo
            .depth
            .as_mut()
            .ok_or(ServiceError::Fault("depth.segment"))?;
        dof.depth_ref = Some(DepthObjectRefV2 {
            object_id: object_id.clone(),
            version: DEPTH_OBJECT_VERSION_V2,
            interpretation: DEPTH_INTERPRETATION_V2,
            model_signature: candidate.provider_version.clone(),
            source_hex: candidate.key.source_hex.clone(),
            develop_key: candidate.key.develop_key.clone(),
            source_width: DEPTH_W,
            source_height: DEPTH_H,
            rect: candidate.raw.rect,
            content_hex: candidate.content_hex.clone(),
        });
        photo
            .validate()
            .map_err(|_| ServiceError::Fault("depth.segment"))?;
        let mut confirmed = document.clone();
        confirmed = confirmed.with_photo_blur(Some(photo));
        // 采用有效新版景深时替换旧镜头虚化槽（保留拖影等其余子项）。
        if confirmed
            .lens_blur
            .as_ref()
            .is_some_and(lumicraft_core::LensBlurSlot::is_effective)
        {
            confirmed = confirmed.with_lens_blur(None);
        }
        let source_kind = lock(&self.state)?
            .session
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .source
            .source_kind();
        confirmed.validate(
            (candidate.key.source_size.0, candidate.key.source_size.1),
            source_kind,
        )?;
        let stored = {
            let reference_v2 = confirmed
                .photo_blur
                .as_ref()
                .and_then(|p| p.depth.as_ref())
                .and_then(|d| d.depth_ref.as_ref())
                .ok_or(ServiceError::Fault("depth.segment"))?;
            crate::archive::StoredDepthObject::new(
                reference_v2.to_stored_ref(),
                candidate.raster.clone(),
            )
            .map_err(|_| ServiceError::Fault("depth.object"))?
        };
        let saved = {
            let mut state = lock(&self.state)?;
            let candidate_slot = lock(&self.photo_blur_candidate)?;
            if state.activation_id != candidate.activation
                || state.binding.as_ref() != Some(&binding)
                || state.variant.as_ref().map_or("", |v| v.variant_id.as_str()) != variant_id
                || !candidate_slot.as_ref().is_some_and(|active| {
                    active.request_id == candidate.request_id
                        && active.generation == candidate.generation
                        && active.activation == candidate.activation
                })
            {
                return Err(ServiceError::Stale("blur.adopt_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen()
                || ledger.revision() != revision
                || ledger.gesture_owned()
                || ledger.confirmed() != &document
            {
                return Err(ServiceError::Stale("blur.adopt_revision"));
            }
            if !self.queue.settle(std::time::Duration::ZERO)
                || self.queue.failed_for_binding(&binding, revision).is_some()
            {
                return Err(ServiceError::Busy("blur.adopt_save"));
            }
            let save_versions = versions.for_document(&confirmed);
            let saved = archive.save_lens_confirmation(
                &binding,
                (!variant_id.is_empty()).then_some(variant_id.as_str()),
                expected.map(|_| revision),
                revision + 1,
                &confirmed,
                &save_versions,
                &stored,
            )?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &state
                    .session
                    .as_ref()
                    .ok_or(ServiceError::NoSession)?
                    .source,
                &confirmed,
                revision + 1,
            );
            snapshot.validate_params()?;
            state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .publish_exact(confirmed.clone(), saved.revision, revision)?;
            state.revision = saved.revision;
            if let Some(variant) = state.variant.as_mut() {
                variant.variant_id.clone_from(&variant_id);
                variant.revision_token.clone_from(&saved.revision_token);
            }
            drop(candidate_slot);
            state.committed = Some(snapshot);
            self.queue.attach(binding, Some(saved.revision), variant_id);
            self.analysis_invalidate_locked(&mut state);
            saved
        };
        // 采用成功：清掉候选与深度槽，并记录可按原事务查询的结算。
        lock(&self.photo_blur_candidate)?.take();
        lock(&self.depth_slot)?.candidate = None;
        self.sync_preview_generations();
        let settlement = PhotoBlurAdoptSettlement {
            status: "confirmed",
            request_id: req.request_id,
            generation: req.generation,
            plan_id: req.frame_plan_id.clone(),
            revision: saved.revision,
            object_id,
            focus_depth: candidate.focus_depth,
            changed: true,
            request_id_u64: req.request_id,
        };
        if let Ok(mut log) = self.photo_blur_adopt_log.lock() {
            if log.len() >= ADOPT_LOG_CAP {
                log.remove(0);
            }
            log.push(settlement.clone());
        }
        Ok(settlement)
    }

    /// 按原事务身份查询采用结算（提交成功丢回执时核对）。
    #[must_use]
    pub fn query_photo_blur_adopt(
        &self,
        activation: Option<u64>,
        request_id: u64,
        generation: u64,
        frame_plan_id: &str,
    ) -> Option<PhotoBlurAdoptSettlement> {
        let req = PhotoBlurAdoptRequest {
            activation,
            request_id,
            generation,
            frame_plan_id: frame_plan_id.to_string(),
            frame_seq: 0,
            frame_revision: 0,
            frame_edit_generation: None,
        };
        self.find_photo_blur_adopt(&req)
    }

    fn find_photo_blur_adopt(
        &self,
        req: &PhotoBlurAdoptRequest,
    ) -> Option<PhotoBlurAdoptSettlement> {
        let active_activation = self.activation_id();
        let activation = req.activation.unwrap_or(active_activation);
        if activation != active_activation {
            return None;
        }
        let log = self.photo_blur_adopt_log.lock().ok()?;
        log.iter()
            .rev()
            .find(|entry| {
                entry.request_id == req.request_id
                    && entry.generation == req.generation
                    && entry.plan_id == req.frame_plan_id
            })
            .cloned()
    }
}

/// V4-15/5 · 已采用深度对象离线换焦的回执。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurRefocus {
    pub revision: u64,
    pub changed: bool,
    pub focus_depth: f32,
}

impl EditorService {
    /// 在已采用的 v2 深度对象上按源图位置换焦（不调用模型、不重估）。
    ///
    /// 只读栅格取样并用普通编辑事务写入新焦点/焦深（一步、可撤销），复用原对象引用；
    /// 焦点落在无效域返回 `depth.focus_invalid` 并保留上次合法焦点。
    ///
    /// # Errors
    /// 无会话、无已采用自动景深、对象缺失/损坏/绑定不符或焦点无效。
    pub fn refocus_photo_blur(
        &self,
        focus_x: f32,
        focus_y: f32,
    ) -> Result<PhotoBlurRefocus, ServiceError> {
        if !focus_x.is_finite()
            || !focus_y.is_finite()
            || !(0.0..1.0).contains(&focus_x)
            || !(0.0..1.0).contains(&focus_y)
        {
            return Err(ServiceError::Fault("depth.focus_invalid"));
        }
        let document = self.document().ok_or(ServiceError::NoSession)?;
        let Some(segment) = document.photo_blur.clone() else {
            return Err(ServiceError::Stale("blur.no_segment"));
        };
        let Some(dof) = segment.depth.clone() else {
            return Err(ServiceError::Stale("blur.no_dof"));
        };
        if dof.source != DepthSource::Auto {
            return Err(ServiceError::Stale("blur.not_auto"));
        }
        let depth_ref = dof
            .depth_ref
            .clone()
            .ok_or(ServiceError::Fault("depth.segment"))?;
        if depth_ref.version != DEPTH_OBJECT_VERSION_V2
            || depth_ref.interpretation != DEPTH_INTERPRETATION_V2
        {
            return Err(ServiceError::Fault("depth.object_version"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let stored = archive
            .load_depth_object(&depth_ref.object_id)?
            .ok_or(ServiceError::Fault("depth.object_missing"))?;
        if stored.reference.version != DEPTH_OBJECT_VERSION_V2
            || stored.reference.interpretation != DEPTH_INTERPRETATION_V2
            || stored.reference.source_hex != depth_ref.source_hex
            || stored.reference.develop_key != depth_ref.develop_key
            || stored.reference.content_hex != depth_ref.content_hex
        {
            return Err(ServiceError::Fault("depth.object_binding"));
        }
        let raw = raw_from_v2_raster(&stored.raster, stored.reference.rect)?;
        let focus_depth = sample_focus_depth(&raw, focus_x, focus_y)?;
        let mut next = segment;
        let next_dof = next
            .depth
            .as_mut()
            .ok_or(ServiceError::Fault("depth.segment"))?;
        next_dof.focus_x = focus_x;
        next_dof.focus_y = focus_y;
        next_dof.focus_depth = focus_depth;
        let outcome = self.set_photo_blur(Some(next))?;
        Ok(PhotoBlurRefocus {
            revision: outcome.revision(),
            changed: outcome.changed(),
            focus_depth,
        })
    }
}

/// V4-15/5：把已存 v2 深度栅格解码回可采样的 RawDepth（只读换焦用）。
fn raw_from_v2_raster(raster: &[u8], rect: CoverageRect) -> Result<RawDepth, ServiceError> {
    let band_w = rect.width() as usize;
    let band_h = rect.height() as usize;
    let expected = band_w
        .checked_mul(band_h)
        .and_then(|n| n.checked_mul(3))
        .ok_or(ServiceError::Fault("depth.invalid_result"))?;
    if raster.len() != expected || rect.x1 > DEPTH_W || rect.y1 > DEPTH_H {
        return Err(ServiceError::Fault("depth.invalid_result"));
    }
    let count = (DEPTH_W as usize) * (DEPTH_H as usize);
    let mut depth = vec![0.0f32; count];
    let mut valid = vec![false; count];
    let mut idx = 0usize;
    for y in rect.y0 as usize..rect.y1 as usize {
        for x in rect.x0 as usize..rect.x1 as usize {
            let code = u16::from_le_bytes([raster[idx], raster[idx + 1]]);
            idx += 3;
            let i = y * DEPTH_W as usize + x;
            if let Some(value) = lumicraft_core::decode_depth_v2(code) {
                depth[i] = value;
                valid[i] = true;
            }
        }
    }
    Ok(RawDepth {
        depth,
        valid,
        width: DEPTH_W,
        height: DEPTH_H,
        rect,
        p02: 0.0,
        p98: 0.0,
    })
}

/// V4-15/5 · 清晰区间与有效区的只读覆盖预览网格（源图等比缩略）。
#[derive(Debug, Clone, serde::Serialize)]
pub struct BlurDepthOverlay {
    pub rgba: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl EditorService {
    /// 当前自动景深（候选优先，其次已采用对象）的清晰区间/过渡/无深度覆盖预览。
    ///
    /// 只走与成像同一个 `auto_dof_weights` 求值器；不写编辑、不进导出。
    ///
    /// # Errors
    /// 归档锁或读取对象失败。
    pub fn photo_blur_depth_overlay(&self) -> Result<Option<BlurDepthOverlay>, ServiceError> {
        // 1) 候选优先（临时深度在内存中）。
        let candidate_found = {
            let cand = lock(&self.photo_blur_candidate)?;
            cand.as_ref().and_then(|c| {
                c.segment
                    .depth
                    .as_ref()
                    .filter(|d| d.source == DepthSource::Auto)
                    .map(|d| (c.raw.clone(), d.clone()))
            })
        };
        let Some((raw, dof)) = candidate_found.or_else(|| {
            let document = self.document()?;
            let dof = document
                .photo_blur
                .as_ref()?
                .depth
                .clone()
                .filter(|d| d.source == DepthSource::Auto)?;
            let depth_ref = dof.depth_ref.as_ref()?;
            let archive = self.archive_handle()?;
            let stored = archive.load_depth_object(&depth_ref.object_id).ok()??;
            let raw = raw_from_v2_raster(&stored.raster, stored.reference.rect).ok()?;
            Some((raw, dof))
        }) else {
            return Ok(None);
        };
        let width = 160u32;
        let source = self.open_info().map_or((1, 1), |info| info.effective_size);
        let height = ((u64::from(width) * u64::from(source.1.max(1))) / u64::from(source.0.max(1)))
            .clamp(1, 2048) as u32;
        let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
        for oy in 0..height {
            let v = (oy as f32 + 0.5) / height as f32;
            for ox in 0..width {
                let u = (ox as f32 + 0.5) / width as f32;
                let gx = raw.rect.x0 as f32 + u * (raw.rect.x1 - raw.rect.x0) as f32;
                let gy = raw.rect.y0 as f32 + v * (raw.rect.y1 - raw.rect.y0) as f32;
                let depth = sample_depth_v2(&raw, gx, gy);
                let pixel = (oy * width + ox) as usize * 4;
                let (r, g, b, a) = match depth {
                    None => (130u8, 130u8, 130u8, 100u8),
                    Some(d) => {
                        let (fg, bg) = lumicraft_core::photo_blur_ops::auto_dof_weights(
                            d,
                            dof.focus_depth,
                            dof.far_width,
                            dof.near_width,
                            dof.transition,
                        );
                        let peak = fg.max(bg);
                        if peak <= 0.02 {
                            (80, 200, 120, 60)
                        } else if peak >= 0.98 {
                            if fg >= bg {
                                (235, 120, 80, 100)
                            } else {
                                (90, 140, 235, 100)
                            }
                        } else {
                            (240, 205, 80, 90)
                        }
                    }
                };
                rgba[pixel..pixel + 4].copy_from_slice(&[r, g, b, a]);
            }
        }
        Ok(Some(BlurDepthOverlay {
            rgba,
            width,
            height,
        }))
    }
}

/// V4-15/5：在候选原始深度栅格按带内格坐标双线性取相对逆深度（无效格返回 None）。
fn sample_depth_v2(raw: &RawDepth, gx: f32, gy: f32) -> Option<f32> {
    let rect = raw.rect;
    let x = gx - 0.5;
    let y = gy - 0.5;
    let fx = x.floor();
    let fy = y.floor();
    let ax = x - fx;
    let ay = y - fy;
    let x0 = fx as i32;
    let y0 = fy as i32;
    let mut sum_w = 0.0f32;
    let mut sum_d = 0.0f32;
    for (dx, dy, b) in [
        (0i32, 0i32, (1.0 - ax) * (1.0 - ay)),
        (1, 0, ax * (1.0 - ay)),
        (0, 1, (1.0 - ax) * ay),
        (1, 1, ax * ay),
    ] {
        if b <= 0.0 {
            continue;
        }
        let cx = x0 + dx;
        let cy = y0 + dy;
        if cx < rect.x0 as i32
            || cy < rect.y0 as i32
            || cx >= rect.x1 as i32
            || cy >= rect.y1 as i32
        {
            continue;
        }
        let i = cy as usize * DEPTH_W as usize + cx as usize;
        if i < raw.valid.len() && raw.valid[i] {
            sum_d += b * raw.depth[i];
            sum_w += b;
        }
    }
    (sum_w > 0.0).then_some(sum_d / sum_w)
}
