// FIX04 D4 · 视口发布与预览编排。PreviewGate / PublishedView 与账本联动仍在根模块。
// V3-09：预览请求在既有附件解析链上加了 LUT 恢复判定，顺序展开略超百行。
#![allow(
    clippy::too_many_lines,
    reason = "预览请求按附件解析顺序展开，恢复判定插入其中"
)]
use super::{
    Arc, BoundInput, BudgetKind, CompositionWire, EditorService, Extent, FaultPoint, FrameGeometry,
    FrameMeta, FramePacket, GestureScope, ImagingSnapshot, Observation, PreviewCompletion,
    PreviewDecision, PreviewFrame, PreviewIdentity, PreviewTask, PublishedView, RenderPlan,
    RenderTarget, ServiceError, TaskClass, TaskPriority, ViewportSignature, lock,
    observed_document, preview, to_display_p3_8, to_srgb8,
};
use crate::{RenderedWork, lens::LensTrace, trace::TraceContext};
use std::time::Duration;

impl EditorService {
    /// 发布新视图：核对会话、几何与单调意图号，**只在这里推进视图代次**。
    ///
    /// # Errors
    ///
    /// 没有会话、几何非法或意图号不递增。
    pub fn publish_viewport(
        &self,
        intent: u64,
        viewport: ViewportSignature,
    ) -> Result<PublishedView, ServiceError> {
        if viewport.width == 0
            || viewport.height == 0
            || viewport.width > 16_384
            || viewport.height > 16_384
        {
            return Err(ServiceError::Fault("invalid_viewport"));
        }
        let generation = {
            let mut state = lock(&self.state)?;
            state.session.as_ref().ok_or(ServiceError::NoSession)?;
            if intent <= state.view_intent_high {
                return Err(ServiceError::Stale("view_intent"));
            }
            state.view_intent_high = intent;
            state.view_generation += 1;
            state.published_viewport = Some(viewport);
            state.view_generation
        };
        if let Ok(mut gate) = self.preview.lock() {
            gate.publish_view(generation, viewport);
        }
        Ok(PublishedView {
            intent,
            generation,
            viewport,
        })
    }

    /// 把已接纳的帧封成交给 Tauri 的字节：`IpcCopy` 按实际封包长度预留，
    /// 租约随返回的 [`FramePacket`] 活到调用方交出响应为止。
    ///
    /// # Errors
    ///
    /// 元数据或长度不符，或 IPC 预算拒绝。
    pub fn encode_frame(&self, meta: &FrameMeta, rgba: &[u8]) -> Result<FramePacket, ServiceError> {
        crate::frame::encode_leased(meta, rgba, &self.budget)
    }

    /// 原生 GPU 直出帧的元数据-only 封包（不携带 RGBA8 像素）。
    ///
    /// # Errors
    ///
    /// 元数据编码失败或 IPC 预算拒绝。
    pub fn encode_meta_frame(&self, meta: &FrameMeta) -> Result<FramePacket, ServiceError> {
        crate::frame::encode_leased_meta(meta, &self.budget)
    }

    /// 按确认文档渲染成片预览，沿用成片配方与 sRGB 变换。
    ///
    /// # Errors
    ///
    /// 没有会话、存在未确认草稿，或来源、绑定和渲染不可用。
    pub fn export_preview(&self, original_size: bool) -> Result<lumicraft_io::Srgb8, ServiceError> {
        use crate::batch_export::OutputSize;
        self.export_preview_for_size(if original_size {
            OutputSize::Original
        } else {
            OutputSize::Fit2048
        })
    }

    /// 单张成片预览使用自己的渲染工作位，主画布序号和视口可以独立前进。
    ///
    /// # Errors
    ///
    /// 没有会话、存在未确认草稿，或来源、绑定和渲染不可用。
    pub fn export_preview_for_size(
        &self,
        size: crate::batch_export::OutputSize,
    ) -> Result<lumicraft_io::Srgb8, ServiceError> {
        let (session, document, revision) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.has_draft() {
                return Err(ServiceError::Fault("export_preview_unconfirmed"));
            }
            (session, ledger.confirmed().clone(), ledger.revision())
        };
        self.render_document_preview(
            &session,
            &document,
            revision,
            size.normalize().render_target(),
            &[],
            None,
            None,
        )
    }

    /// V3-18：按成片目标色与背景生成预览像素（供面板查看所选行的实际色彩/透明规则）。
    ///
    /// 尺寸与成像走同一确认文档与成片配方；有损容器不模拟压缩，仅像素与色彩按目标量化。
    ///
    /// # Errors
    ///
    /// 没有会话、存在未确认草稿，或来源、绑定和渲染不可用。
    pub fn export_preview_with_spec(
        &self,
        size: crate::batch_export::OutputSize,
        spec: &lumicraft_io::EncodeSpec,
    ) -> Result<lumicraft_io::Srgb8, ServiceError> {
        let (session, document, revision) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.has_draft() {
                return Err(ServiceError::Fault("export_preview_unconfirmed"));
            }
            (session, ledger.confirmed().clone(), ledger.revision())
        };
        self.render_document_preview(
            &session,
            &document,
            revision,
            size.normalize().render_target(),
            &[],
            Some(spec),
            None,
        )
    }

    /// 渲染一份确认文档到线性工作图，同时返回是否含 HDR 输入与任务许可（供调用方择路编码）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_document_work(
        &self,
        session: &crate::Session,
        document: &lumicraft_core::EditDocument,
        revision: u64,
        target: RenderTarget,
        staged: &[crate::archive::StoredRangeObject],
    ) -> Result<(RenderedWork, bool, crate::TaskPermit), ServiceError> {
        let permit = self.admit_task(
            TaskClass::Interactive,
            "export-preview",
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        )?;
        self.render_document_work_permitted(
            permit, session, document, None, revision, target, staged,
        )
    }

    /// V4-13：目录小图等后台只读渲染走交付类低优先级任务，不占用交互预览工作位。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_document_work_background(
        &self,
        key: &str,
        session: &crate::Session,
        document: &lumicraft_core::EditDocument,
        revision: u64,
        target: RenderTarget,
        staged: &[crate::archive::StoredRangeObject],
    ) -> Result<(RenderedWork, bool, crate::TaskPermit), ServiceError> {
        let permit = self.admit_task(
            TaskClass::Delivery,
            key,
            Vec::new(),
            TaskPriority::Draft,
            Duration::from_secs(10),
        )?;
        self.render_document_work_permitted(
            permit, session, document, None, revision, target, staged,
        )
    }

    /// FIX10：按已保存版本的原解释版本组渲染固定画面（不改当前会话、不读活态文档）。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_document_work_background_with_versions(
        &self,
        key: &str,
        session: &crate::Session,
        document: &lumicraft_core::EditDocument,
        versions: Option<&lumicraft_core::ImageVersions>,
        revision: u64,
        target: RenderTarget,
        staged: &[crate::archive::StoredRangeObject],
    ) -> Result<(RenderedWork, bool, crate::TaskPermit), ServiceError> {
        let permit = self.admit_task(
            TaskClass::Delivery,
            key,
            Vec::new(),
            TaskPriority::Draft,
            Duration::from_secs(10),
        )?;
        self.render_document_work_permitted(
            permit, session, document, versions, revision, target, staged,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_document_work_permitted(
        &self,
        permit: crate::TaskPermit,
        session: &crate::Session,
        document: &lumicraft_core::EditDocument,
        versions: Option<&lumicraft_core::ImageVersions>,
        revision: u64,
        target: RenderTarget,
        staged: &[crate::archive::StoredRangeObject],
    ) -> Result<(RenderedWork, bool, crate::TaskPermit), ServiceError> {
        let mut snapshot = self.capture_external(&lumicraft_io::snapshot_with_document(
            &session.source,
            document,
            revision,
        ));
        if let Some(versions) = versions {
            snapshot.versions = versions.clone();
            snapshot.validate_params()?;
        }
        let inputs = self.prepare_external(&snapshot.external_refs)?;
        let lut = self.prepare_local_lut(&snapshot)?;
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        let skin = crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            document.skin.as_ref(),
            person.as_ref(),
        )?;
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            document.warp.as_ref(),
            person.as_ref(),
        )?;
        let makeup = crate::makeup::resolve_makeup_attachment(
            self,
            &snapshot,
            document.makeup.as_ref(),
            person.as_ref(),
        )?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        let lens = self.resolve_lens_attachment(&snapshot)?;
        let ranges: Vec<_> = crate::manual_mask_range::resolve_range_attachments_with(
            self,
            &snapshot,
            session.source.effective_size,
            staged,
        )?
        .iter()
        .map(lumicraft_core::range_binding)
        .collect();
        // V3-15：逐人精修绑定从**观察文档**的段解析，单项/整人前后对照只旁路送显、
        // 不改档库；缺生效对象即 fail closed。V4-10/7：同步候选暂存的范围对象优先。
        let portrait = self.resolve_portrait_binding_with_staged(
            snapshot.portrait.as_ref(),
            &session.source.identity.as_hex(),
            session.source.effective_size,
            staged,
        )?;
        let rendered = self.render(
            &session.source,
            &session.verified()?,
            &snapshot,
            target,
            "",
            &inputs,
            None,
            None,
            Some(lut.as_slice()),
            person.as_ref().map(|attachment| &attachment.binding),
            skin.as_ref().map(|attachment| &attachment.binding),
            warp.as_ref().map(|attachment| &attachment.binding),
            makeup.as_ref().map(|attachment| &attachment.binding),
            portrait.as_ref(),
            auto.as_ref(),
            lens.as_ref(),
            None,
            &ranges,
            false,
            false,
            None,
            None,
        )?;
        Ok((rendered, snapshot.hdr.is_some(), permit))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_document_preview(
        &self,
        session: &crate::Session,
        document: &lumicraft_core::EditDocument,
        revision: u64,
        target: RenderTarget,
        staged: &[crate::archive::StoredRangeObject],
        encode_spec: Option<&lumicraft_io::EncodeSpec>,
        finish: Option<crate::export_preflight::PreviewFinish<'_>>,
    ) -> Result<lumicraft_io::Srgb8, ServiceError> {
        let (mut rendered, hdr, _permit) =
            self.render_document_work(session, document, revision, target, staged)?;
        if let (Some(mut finish), Some(spec)) = (finish, encode_spec) {
            let _work = self.budget.try_acquire(
                BudgetKind::Work,
                u64::from(rendered.image.width()) * u64::from(rendered.image.height()) * 16,
            )?;
            let _frame = self.budget.try_acquire(
                BudgetKind::PreviewFrame,
                u64::from(rendered.image.width().min(1200))
                    * u64::from(rendered.image.height().min(1200))
                    * 4,
            )?;
            return crate::export_preflight::apply_preview_finish(
                self,
                rendered.image,
                &mut finish,
                *spec,
                hdr,
            );
        }
        let frame_bytes =
            u64::from(rendered.image.width()) * u64::from(rendered.image.height()) * 4;
        let _rgba = self
            .budget
            .try_acquire(BudgetKind::PreviewFrame, frame_bytes)?;
        // V3-18：成片预览按目标色与背景量化，与出片共用成像配方；未指定时沿用
        // 旧的 sRGB + 保留透明（浏览器预览的既有行为逐字节不变）。
        let alpha = encode_spec.map_or(lumicraft_io::AlphaHandling::Keep, |s| s.background.alpha());
        if hdr {
            let target = encode_spec.map_or(lumicraft_io::OutputColor::Srgb, |spec| spec.color);
            lumicraft_io::map_hdr_output(&mut rendered.image, lumicraft_io::HdrOutput::Sdr(target));
        }
        Ok(match encode_spec.map(|s| s.color) {
            Some(lumicraft_io::OutputColor::DisplayP3) => to_display_p3_8(&rendered.image, alpha),
            _ => to_srgb8(&rendered.image, alpha),
        })
    }

    /// V3-27：按冻结绑定渲染一张照片的线性裁后画面，供排版整幅出片装配素材。
    /// 与成片预览共用同一成像链；HDR 输入在这里做一次 SDR 亮度映射。
    pub(crate) fn render_document_linear(
        &self,
        session: &crate::Session,
        document: &lumicraft_core::EditDocument,
        revision: u64,
        target: RenderTarget,
    ) -> Result<lumicraft_core::WorkingImage, ServiceError> {
        let (mut rendered, hdr, _permit) =
            self.render_document_work(session, document, revision, target, &[])?;
        if hdr {
            lumicraft_io::map_hdr_output(
                &mut rendered.image,
                lumicraft_io::HdrOutput::Sdr(lumicraft_io::OutputColor::Srgb),
            );
        }
        Ok(rendered.image)
    }

    /// 按已发布视图登记一次预览请求：预览本身**不写视图**。
    ///
    /// # Errors
    ///
    /// 没有会话；所引用的代次／视口已被更新的发布取代（`stale_context`）。
    #[allow(
        clippy::needless_pass_by_value,
        reason = "公开预览 API 保持按值传入观察配方，兼容既有调用方"
    )]
    pub fn request_preview_published(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_published_scoped(seq, published, target, observation, None)
    }

    /// V4-05：带活跃手势意图的已发布视图预览请求；候选按账本已接纳补丁快照冻结身份。
    ///
    /// # Errors
    ///
    /// 见 [`Self::request_preview`]；手势不属于活跃显式手势时返回 `service.stale.gesture`。
    #[allow(
        clippy::needless_pass_by_value,
        reason = "公开预览 API 保持按值传入观察配方，兼容既有调用方"
    )]
    pub fn request_preview_published_scoped(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        gesture_intent: Option<u64>,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_published_scoped_candidate(
            seq,
            published,
            target,
            observation,
            gesture_intent,
            false,
        )
    }

    /// V4-15/4：带候选预览开关的同一预览入口。`blur_candidate` 为真时，
    /// 观察文档用服务端候选段替换 `photo_blur`，并随票携带临时深度附件（不写档库）。
    ///
    /// # Errors
    /// 没有会话、上下文或视口代次过期、计划编译失败或预算不足。
    #[allow(
        clippy::needless_pass_by_value,
        clippy::too_many_arguments,
        reason = "在既有预览参数上追加一个候选开关；公开入口保持按值传入观察配方"
    )]
    pub fn request_preview_published_scoped_candidate(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        gesture_intent: Option<u64>,
        blur_candidate: bool,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_published_scoped_candidates(
            seq,
            published,
            target,
            observation,
            gesture_intent,
            blur_candidate,
            None,
            None,
        )
    }

    /// FIX10 · 追加换底候选预览：请求代次必须与当前候选一致，检查底不记录采用凭据。
    /// V4-24/3.1 · 追加生成候选预览：请求代次必须与当前呈现槽一致，草稿修边或换候选后须重新呈现。
    ///
    /// # Errors
    ///
    /// 同 [`Self::request_preview_published_scoped_candidate`]；候选缺失或过期时返回 `service.stale.background.candidate` 或 `service.stale.generative.present`。
    #[allow(
        clippy::needless_pass_by_value,
        clippy::too_many_arguments,
        reason = "在既有预览参数上追加候选开关；公开入口保持按值传入观察配方"
    )]
    pub fn request_preview_published_scoped_candidates(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        gesture_intent: Option<u64>,
        blur_candidate: bool,
        background_candidate_generation: Option<u64>,
        generative_candidate_generation: Option<u64>,
    ) -> Result<PreviewDecision, ServiceError> {
        let (
            session,
            mut snapshot,
            view,
            edit,
            observed_warp,
            gesture,
            blur_preview,
            background_preview,
            generative_candidate_generation,
            revision,
            activation,
        ) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            if state.view_generation != published.generation
                || state.published_viewport != Some(published.viewport)
            {
                return Err(ServiceError::Stale("stale_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            // V4-17/13：对照观察固定使用当前确认修订，不采纳未确认草稿或试色候选。
            let candidate = if observation.uses_confirmed_revision() {
                ledger.confirmed().clone()
            } else {
                state.trial.as_ref().map_or_else(
                    || ledger.candidate().clone(),
                    |trial| trial.document.clone(),
                )
            };
            let revision = ledger.revision();
            // V4-15/4：候选只在仍属于当前激活/分析键/修订时参与预览。
            let blur_preview = if blur_candidate && !observation.uses_confirmed_revision() {
                self.photo_blur_candidate_preview(
                    &candidate,
                    revision,
                    state.activation_id,
                    state.analysis.key.as_ref(),
                    state.analysis.generation,
                    revision,
                )?
            } else {
                None
            };
            let candidate = blur_preview
                .as_ref()
                .map_or(candidate, |(doc, _, _)| doc.clone());
            let background_preview = if let Some(generation) = background_candidate_generation {
                if observation.uses_confirmed_revision() {
                    return Err(ServiceError::Stale("background.candidate"));
                }
                Some(self.background_candidate_preview(&state, revision, generation)?)
            } else {
                None
            };
            let candidate = background_preview
                .as_ref()
                .map_or(candidate, |(doc, _)| doc.clone());
            // V4-24/3.1：生成候选文档按请求代次注入；修边/换候选后旧代次拒绝。
            let candidate = if let Some(generation) = generative_candidate_generation {
                if observation.uses_confirmed_revision() {
                    return Err(ServiceError::Stale("generative.present"));
                }
                self.generative_candidate_preview(
                    state.activation_id,
                    state
                        .variant
                        .as_ref()
                        .map(|variant| variant.variant_id.clone())
                        .unwrap_or_default()
                        .as_str(),
                    revision,
                    generation,
                )?
            } else {
                candidate
            };
            let observed = observed_document(&candidate, &observation);
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &observed, revision);
            let gesture = freeze_gesture_scope(state.trial.is_some(), ledger, gesture_intent)?;
            let blur_preview =
                blur_preview.map(|(_, attachment, generation)| (attachment, generation));
            let background_preview = background_preview.map(|(_, info)| info);
            (
                session,
                snapshot,
                published.generation,
                ledger.render_generation(),
                observed.warp,
                gesture,
                blur_preview,
                background_preview,
                generative_candidate_generation,
                revision,
                state.activation_id,
            )
        };
        let identity = PreviewIdentity {
            source_id: session.source.log_label(),
            view_generation: view,
            viewport: published.viewport,
            edit_generation: edit,
            gesture,
            observation: observation.identity_key(),
        };
        let inputs = self.prepare_preview_inputs(&identity, seq, &mut snapshot)?;
        // V3-09：LUT 失联时降级为无 LUT 临时配方，画布标注恢复态；其它错误照常返回。
        let (view_snapshot, local_lut, lut_recovery) = self.prepare_lut_for_view(&snapshot)?;
        if lut_recovery {
            snapshot = view_snapshot;
            if let Ok(mut state) = self.state.lock() {
                state.lut_recovery = true;
            }
        }
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        // C15/C17：滑杆草稿随候选文档进入预览，确认头不动但照片像素必须变；
        // V4-17/13：对照观察只认确认修订，不掺入草稿附件。
        let candidate_document = if observation.uses_confirmed_revision() {
            None
        } else {
            self.candidate_document()
        };
        let skin = crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            candidate_document
                .as_ref()
                .and_then(|doc| doc.skin.as_ref()),
            person.as_ref(),
        )?;
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            observed_warp.as_ref(),
            person.as_ref(),
        )?;
        let makeup = crate::makeup::resolve_makeup_attachment(
            self,
            &snapshot,
            candidate_document
                .as_ref()
                .and_then(|doc| doc.makeup.as_ref()),
            person.as_ref(),
        )?;
        // 最终入队复核：慢准备／编译期间代次若已推进，旧准备一律作废。
        self.verify_preview_context(&identity)?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        // C21：深度附件随确切方案从档库解析；与执行端共用同一份绑定编 plan_id。
        let lens = self.resolve_lens_attachment(&snapshot)?;
        // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同一份绑定编身份。
        // V4-17/4：暂存的人像临时附件按当前激活/修订装入预览配方（未采用不改档）。
        let staged_portrait = self.staged_portrait_objects(activation, revision);
        let range_objects = crate::manual_mask_range::resolve_range_attachments_with(
            self,
            &snapshot,
            session.source.effective_size,
            &staged_portrait,
        )?;
        let range_bindings: Vec<lumicraft_core::RangeBinding> = range_objects
            .iter()
            .map(lumicraft_core::range_binding)
            .collect();
        // V3-15：逐人精修绑定从观察文档的段解析；单项/整人对照在这里冻结旁路。
        let portrait = self.resolve_portrait_binding_with_staged(
            snapshot.portrait.as_ref(),
            &session.source.identity.as_hex(),
            session.source.effective_size,
            &staged_portrait,
        )?;
        let plan = if portrait.is_some() {
            RenderPlan::compile_with_portrait(
                &snapshot,
                target,
                &inputs,
                person.as_ref().map(|attachment| &attachment.binding),
                Some(local_lut.as_slice()),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
                portrait.as_ref(),
                auto.as_ref()
                    .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
                None,
                lens.as_ref().map(|attachment| &attachment.ops),
                &range_bindings,
            )?
        } else {
            RenderPlan::compile_with_ranges(
                &snapshot,
                target,
                &inputs,
                person.as_ref().map(|attachment| &attachment.binding),
                Some(local_lut.as_slice()),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
                auto.as_ref()
                    .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
                None,
                lens.as_ref().map(|attachment| &attachment.ops),
                &range_bindings,
            )?
        };
        let plan = self.with_generative_binding(plan, &snapshot)?;
        // V4-15/4：记录候选正常效果帧的计划身份，供采用凭据核对（对照/覆盖帧不记录）。
        if let Some((_, generation)) = blur_preview.as_ref() {
            self.record_photo_blur_candidate_preview(
                &plan.plan_id,
                seq,
                revision,
                edit,
                *generation,
                &observation,
            );
        }
        if let Some(info) = background_preview.as_ref()
            && info.recordable
        {
            self.record_background_candidate_preview(
                &plan.plan_id,
                seq,
                revision,
                edit,
                activation,
                info.generation,
                &observation,
            );
        }
        if let Some(generation) = generative_candidate_generation {
            self.record_generative_candidate_preview(
                &plan.plan_id,
                seq,
                revision,
                edit,
                activation,
                generation,
                &observation,
            );
        }
        let mut gate = lock(&self.preview)?;
        gate.observe(identity.clone());
        let decision = gate.request_with_lut(
            identity,
            seq,
            plan.plan_id,
            target,
            snapshot,
            inputs,
            local_lut,
            person.clone(),
            skin.clone(),
            makeup.clone(),
            warp.clone(),
            None,
            None,
        )?;
        gate.bind_person(seq, person.as_ref());
        gate.bind_warp(seq, warp.as_ref());
        gate.bind_auto(seq, auto.as_ref());
        gate.bind_range(seq, &range_bindings);
        gate.bind_portrait(seq, portrait.as_ref());
        gate.bind_lens(seq, lens.as_ref());
        gate.bind_photo_blur_depth(seq, blur_preview.as_ref().map(|(attachment, _)| attachment));
        // 返回挂完附件的票副本；只挂在 gate 内会让执行端缺绑定重编出不同计划。
        let bound = gate
            .bound_task(seq)
            .ok_or(ServiceError::Fault("preview.bind"))?;
        Ok(match decision {
            PreviewDecision::Start(_) => PreviewDecision::Start(bound),
            PreviewDecision::Queue(_) => PreviewDecision::Queue(bound),
        })
    }

    pub fn bump_view_generation(&self) -> u64 {
        let Ok(mut state) = self.state.lock() else {
            return 0;
        };
        state.view_generation += 1;
        let next = state.view_generation;
        drop(state);
        if let Ok(mut gate) = self.preview.lock() {
            gate.bump_view_generation();
        }
        next
    }

    /// 采纳外部（GUI）的视图代次，作为唯一权威写入服务状态。
    ///
    /// 生产壳每次预览请求前调用：视图切换完全由前端驱动，后端不再自己推进计数，
    /// 否则两份计数失步会让每一帧都被 `accepted=false` 丢弃、画布永远停在旧图。
    /// 直接赋值而非取 max：前端是唯一权威，迟到请求的顺序由序号栅栏单独防御。
    pub fn set_view_generation(&self, generation: u64) {
        if let Ok(mut state) = self.state.lock() {
            state.view_generation = generation;
        }
    }

    /// 当前文档（按观察配方投影）的构图回执：G／O 尺寸、映射参数与构图身份。
    ///
    /// 前端必须先拿到它再发 100% 取片：裁片坐标落在 O 上，G 与源网格在旋转后完全不同；
    /// 回执里的 `composition_id` 同时是帧与映射的对齐锚点（设计 §D4）。
    ///
    /// # Errors
    ///
    /// 没有会话，或文档里的构图角／裁框不能组成合法几何。
    pub fn composition(&self, observation: &Observation) -> Result<CompositionWire, ServiceError> {
        let (source, document, generation) = {
            let state = lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let candidate = state.trial.as_ref().map_or_else(
                || ledger.candidate().clone(),
                |trial| trial.document.clone(),
            );
            (
                session.source.effective_size,
                observed_document(&candidate, observation),
                ledger.render_generation(),
            )
        };
        let extent = Extent::new(source.0, source.1);
        // V3-07：观测文档里的构图扩展段一并进入几何，三种观察配方共用同一映射源。
        let extras = document.frame_extras.clone();
        let geometry = if document.crop.is_some() {
            FrameGeometry::new_extras(extent, document.framing, document.crop, extras)
        } else {
            FrameGeometry::grid_of_extras(extent, document.framing, extras)
        }
        .map_err(ServiceError::Document)?;
        Ok(CompositionWire::of(&geometry, generation, observation))
    }

    /// 入队前的最终复核（C30 D5）：慢准备与编译期间，视图／编辑代次或激活可能已推进。
    /// 只用状态里的当前值比对入境时捕获的身份，过期即拒绝，不重设门禁上下文。
    ///
    /// # Errors
    ///
    /// 会话、激活或视图／编辑代次已变化。
    fn verify_preview_context(&self, identity: &PreviewIdentity) -> Result<(), ServiceError> {
        let state = lock(&self.state)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if state.view_generation != identity.view_generation {
            return Err(ServiceError::Stale("view"));
        }
        if let Some(scope) = &identity.gesture {
            // V4-05：手势候选凭账本核对冻结快照仍属活跃手势已接纳补丁；不要求编辑代次相等。
            if !ledger.gesture_accepts(scope.intent, scope.patch_seq, &scope.content_key) {
                return Err(ServiceError::Stale("gesture"));
            }
        } else if ledger.render_generation() != identity.edit_generation {
            return Err(ServiceError::Stale("edit"));
        }
        Ok(())
    }

    /// V4-05：执行中止点核对。手势候选在活跃手势仍持有其冻结快照时继续；
    /// 确认、取消、切换或取景/来源/视图变化后立即标记为被取代。
    fn preview_task_superseded(&self, task: &PreviewTask) -> bool {
        if let Some(scope) = &task.identity.gesture {
            let live = lock(&self.state).is_ok_and(|state| {
                state.ledger.as_ref().is_some_and(|ledger| {
                    ledger.gesture_accepts(scope.intent, scope.patch_seq, &scope.content_key)
                })
            });
            if !live {
                return true;
            }
        }
        lock(&self.preview).is_ok_and(|gate| gate.is_superseded(task))
    }

    /// 慢绑定接线：先登记上下文与序号，锁外准备，入队边界再原子复核。
    fn prepare_preview_inputs(
        &self,
        identity: &PreviewIdentity,
        seq: u64,
        snapshot: &mut ImagingSnapshot,
    ) -> Result<Vec<Arc<BoundInput>>, ServiceError> {
        let Some(binder) = self.external_binder() else {
            return Ok(Vec::new());
        };
        *snapshot = binder.capture(snapshot);
        {
            let mut gate = lock(&self.preview)?;
            gate.begin_prepare(identity, seq)?;
        }
        let prepared = binder.prepare(&snapshot.external_refs);
        let mut gate = lock(&self.preview)?;
        if !gate.finish_prepare(identity, seq) {
            return Err(ServiceError::Stale("binding_context"));
        }
        prepared
    }

    /// 5.2：登记一次预览请求。视口尺寸是物理像素，DPR 只作诊断，不进编辑快照。
    ///
    /// C04 起预览渲染的是**候选文档**（有活跃草稿时是草稿，否则是确认修订），
    /// 并把该输入冻结进票据；`edit_generation` 用账本的渲染代次而非修订号，
    /// 因此"改了但没提交"的帧也能被后续状态作废。
    ///
    /// # Errors
    ///
    /// 没有会话／快照、目标几何非法或与当前上下文不符。
    pub fn request_preview(
        &self,
        seq: u64,
        viewport: ViewportSignature,
        target: RenderTarget,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_observed(seq, viewport, target, Observation::After)
    }

    /// 按观察配方登记预览请求。配方只改送显内容，**不改文档、不产生修订、不影响导出**。
    ///
    /// # Errors
    ///
    /// 见 [`Self::request_preview`]。
    #[allow(
        clippy::needless_pass_by_value,
        reason = "公开预览 API 保持按值传入观察配方，兼容既有调用方"
    )]
    pub fn request_preview_observed(
        &self,
        seq: u64,
        viewport: ViewportSignature,
        target: RenderTarget,
        observation: Observation,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_observed_scoped(seq, viewport, target, observation, None)
    }

    /// V4-05：带活跃手势意图的观察请求；候选按账本已接纳补丁快照冻结身份。
    ///
    /// # Errors
    ///
    /// 见 [`Self::request_preview`]；手势不属于活跃显式手势时返回 `service.stale.gesture`。
    #[allow(
        clippy::needless_pass_by_value,
        reason = "公开预览 API 保持按值传入观察配方，兼容既有调用方"
    )]
    pub fn request_preview_observed_scoped(
        &self,
        seq: u64,
        viewport: ViewportSignature,
        target: RenderTarget,
        observation: Observation,
        gesture_intent: Option<u64>,
    ) -> Result<PreviewDecision, ServiceError> {
        let (session, mut snapshot, view, edit, observed_warp, gesture, revision, activation) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let candidate = if observation.uses_confirmed_revision() {
                ledger.confirmed().clone()
            } else {
                state.trial.as_ref().map_or_else(
                    || ledger.candidate().clone(),
                    |trial| trial.document.clone(),
                )
            };
            let observed = observed_document(&candidate, &observation);
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &observed, ledger.revision());
            let gesture = freeze_gesture_scope(state.trial.is_some(), ledger, gesture_intent)?;
            (
                session,
                snapshot,
                state.view_generation,
                ledger.render_generation(),
                observed.warp,
                gesture,
                ledger.revision(),
                state.activation_id,
            )
        };
        let identity = PreviewIdentity {
            source_id: session.source.log_label(),
            view_generation: view,
            viewport,
            edit_generation: edit,
            gesture,
            observation: observation.identity_key(),
        };
        let inputs = self.prepare_preview_inputs(&identity, seq, &mut snapshot)?;
        // V3-09：LUT 失联时降级为无 LUT 临时配方，画布标注恢复态；其它错误照常返回。
        let (view_snapshot, local_lut, lut_recovery) = self.prepare_lut_for_view(&snapshot)?;
        if lut_recovery {
            snapshot = view_snapshot;
            if let Ok(mut state) = self.state.lock() {
                state.lut_recovery = true;
            }
        }
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        // C15/C17：滑杆草稿随候选文档进入预览，确认头不动但照片像素必须变；
        // V4-17/13：对照观察只认确认修订，不掺入草稿附件。
        let candidate_document = if observation.uses_confirmed_revision() {
            None
        } else {
            self.candidate_document()
        };
        let skin = crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            candidate_document
                .as_ref()
                .and_then(|doc| doc.skin.as_ref()),
            person.as_ref(),
        )?;
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            observed_warp.as_ref(),
            person.as_ref(),
        )?;
        let makeup = crate::makeup::resolve_makeup_attachment(
            self,
            &snapshot,
            candidate_document
                .as_ref()
                .and_then(|doc| doc.makeup.as_ref()),
            person.as_ref(),
        )?;
        // 最终入队复核：慢准备／编译期间代次若已推进，旧准备一律作废。
        self.verify_preview_context(&identity)?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        // C21：深度附件随确切方案从档库解析；与执行端共用同一份绑定编 plan_id。
        let lens = self.resolve_lens_attachment(&snapshot)?;
        // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同一份绑定编身份。
        // V4-17/4：暂存的人像临时附件按当前激活/修订装入预览配方（未采用不改档）。
        let staged_portrait = self.staged_portrait_objects(activation, revision);
        let range_objects = crate::manual_mask_range::resolve_range_attachments_with(
            self,
            &snapshot,
            session.source.effective_size,
            &staged_portrait,
        )?;
        let range_bindings: Vec<lumicraft_core::RangeBinding> = range_objects
            .iter()
            .map(lumicraft_core::range_binding)
            .collect();
        // V3-15：逐人精修绑定从观察文档的段解析；单项/整人对照在这里冻结旁路。
        let portrait = self.resolve_portrait_binding_with_staged(
            snapshot.portrait.as_ref(),
            &session.source.identity.as_hex(),
            session.source.effective_size,
            &staged_portrait,
        )?;
        let plan = if portrait.is_some() {
            RenderPlan::compile_with_portrait(
                &snapshot,
                target,
                &inputs,
                person.as_ref().map(|attachment| &attachment.binding),
                Some(local_lut.as_slice()),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
                portrait.as_ref(),
                auto.as_ref()
                    .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
                None,
                lens.as_ref().map(|attachment| &attachment.ops),
                &range_bindings,
            )?
        } else {
            RenderPlan::compile_with_ranges(
                &snapshot,
                target,
                &inputs,
                person.as_ref().map(|attachment| &attachment.binding),
                Some(local_lut.as_slice()),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
                auto.as_ref()
                    .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
                None,
                lens.as_ref().map(|attachment| &attachment.ops),
                &range_bindings,
            )?
        };
        let plan = self.with_generative_binding(plan, &snapshot)?;
        let mut gate = lock(&self.preview)?;
        gate.observe(identity.clone());
        let decision = gate.request_with_lut(
            identity,
            seq,
            plan.plan_id,
            target,
            snapshot,
            inputs,
            local_lut,
            person.clone(),
            skin.clone(),
            makeup.clone(),
            warp.clone(),
            None,
            None,
        )?;
        gate.bind_person(seq, person.as_ref());
        gate.bind_warp(seq, warp.as_ref());
        gate.bind_auto(seq, auto.as_ref());
        gate.bind_range(seq, &range_bindings);
        gate.bind_portrait(seq, portrait.as_ref());
        gate.bind_lens(seq, lens.as_ref());
        // 返回挂完附件的票副本；只挂在 gate 内会让执行端缺绑定重编出不同计划。
        let bound = gate
            .bound_task(seq)
            .ok_or(ServiceError::Fault("preview.bind"))?;
        Ok(match decision {
            PreviewDecision::Start(_) => PreviewDecision::Start(bound),
            PreviewDecision::Queue(_) => PreviewDecision::Queue(bound),
        })
    }

    /// 带构图回执的预览请求：**先核对同代几何，再取票**（C06 T07）。
    ///
    /// 前端拿到 [`Self::composition`] 之后才能算 100% 裁片；这里再核一次，旧尺寸、
    /// 旧代次的请求一律拒绝——不允许拿旧 G／O 去钳新视口，也不允许回一帧旧映射。
    ///
    /// # Errors
    ///
    /// 没有会话、几何或计划非法，或 `compositionId`／`editGeneration` 与当前文档不符。
    pub fn request_preview_composed(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        composition_id: &str,
        edit_generation: u64,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_composed_scoped(
            seq,
            published,
            target,
            observation,
            composition_id,
            edit_generation,
            None,
        )
    }

    /// V4-05：带活跃手势意图的组合请求。手势候选允许编辑代次在输入端前进（已接纳后续补丁），
    /// 构图身份仍须一致；冻结快照与序号由账本核对。
    ///
    /// # Errors
    ///
    /// 同 [`Self::request_preview_composed`]；手势候选资格不符时返回 `service.stale.gesture`。
    #[allow(
        clippy::too_many_arguments,
        reason = "组合请求在既有参数上追加一项可选手势意图"
    )]
    pub fn request_preview_composed_scoped(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        composition_id: &str,
        edit_generation: u64,
        gesture_intent: Option<u64>,
    ) -> Result<PreviewDecision, ServiceError> {
        let current = self.composition(&observation)?;
        if current.composition_id != composition_id {
            return Err(ServiceError::Stale("composition"));
        }
        if gesture_intent.is_none() && current.edit_generation != edit_generation {
            return Err(ServiceError::Stale("composition"));
        }
        self.request_preview_published_scoped(seq, published, target, observation, gesture_intent)
    }

    /// V4-15/4：带候选预览开关的组合请求；其余核对与 [`Self::request_preview_composed_scoped`] 同源。
    ///
    /// # Errors
    ///
    /// 同 [`Self::request_preview_composed`]。
    #[allow(
        clippy::too_many_arguments,
        reason = "在既有组合请求参数上追加一个候选预览开关"
    )]
    pub fn request_preview_composed_candidate(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        composition_id: &str,
        edit_generation: u64,
        gesture_intent: Option<u64>,
        blur_candidate: bool,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_composed_candidates(
            seq,
            published,
            target,
            observation,
            composition_id,
            edit_generation,
            gesture_intent,
            blur_candidate,
            None,
            None,
        )
    }

    /// FIX10 · 带换底候选代次的组合预览请求；其余核对与上方同源。
    /// V4-24/3.1 · 追加生成候选呈现代次；预览管线按代次注入候选文档。
    ///
    /// # Errors
    ///
    /// 同 [`Self::request_preview_composed_candidate`]。
    #[allow(
        clippy::too_many_arguments,
        reason = "在既有组合请求参数上追加换底候选与生成候选代次"
    )]
    pub fn request_preview_composed_candidates(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        composition_id: &str,
        edit_generation: u64,
        gesture_intent: Option<u64>,
        blur_candidate: bool,
        background_candidate_generation: Option<u64>,
        generative_candidate_generation: Option<u64>,
    ) -> Result<PreviewDecision, ServiceError> {
        let current = self.composition(&observation)?;
        if current.composition_id != composition_id {
            return Err(ServiceError::Stale("composition"));
        }
        if gesture_intent.is_none() && current.edit_generation != edit_generation {
            return Err(ServiceError::Stale("composition"));
        }
        self.request_preview_published_scoped_candidates(
            seq,
            published,
            target,
            observation,
            gesture_intent,
            blur_candidate,
            background_candidate_generation,
            generative_candidate_generation,
        )
    }

    /// 执行一张预览票。可由调用方放到后台线程；不持状态锁。
    ///
    /// # Errors
    ///
    /// 上下文已变、计划身份不符、解码／执行／预算失败。
    pub fn execute_preview(&self, task: &PreviewTask) -> Result<PreviewFrame, ServiceError> {
        self.execute_preview_with_edr(task, None)
    }

    /// Render and optionally retain native display pixels from the same float result.
    ///
    /// # Errors
    /// Same as [`Self::execute_preview`]. A native frame that cannot fit falls back to SDR.
    pub fn execute_preview_with_edr(
        &self,
        task: &PreviewTask,
        headroom: Option<f32>,
    ) -> Result<PreviewFrame, ServiceError> {
        let session = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            if session.source.log_label() != task.identity.source_id {
                return Err(ServiceError::Stale("preview_context"));
            }
            session
        };
        self.faults.pause(FaultPoint::BeforeExecute);
        let bytes = session.verified()?;
        // C32：交互类工作位准入。demand 不预留字节——工作图的分配前计费与最后持有
        // 退租由 C31 既有路径负责（C08 峰值判据以此为准），准入只协调工作位与排队，
        // 避免与既有租约双重计费或抬高峰值。permit 离开作用域即归还工作位。
        let permit = self.admit_task(
            TaskClass::Interactive,
            format!("canvas:{}", task.identity.source_id),
            Vec::new(),
            TaskPriority::Normal,
            Duration::from_secs(2),
        )?;
        // 被新请求/确认/取消/换片取代时不再白算：块之间与修补候选之间都可中止。
        let superseded = || self.preview_task_superseded(task);
        // C23 T08 复测：无镜头附件的预览不构建逐帧回执（请求/交付两端的 JSON 与
        // 有界日志写入在 Release 上有可测开销，会把 EV 确认 p95 抬出锁定值）；
        // 有镜头附件时保持 lens-* 回执，含零强度／未启用的合法旁路。
        let trace = task.lens.as_ref().and_then(|_| {
            self.lens_trace(
                TraceContext::source(task.identity.source_id.clone())
                    .with_seq(task.seq)
                    .with_task(permit.id().get()),
                "preview",
                &task.plan_id,
                task.snapshot.revision,
                task.target,
                || {
                    serde_json::json!({"seq": task.seq, "token": task.token,
                "editGeneration": task.identity.edit_generation, "viewGeneration": task.identity.view_generation})
                },
            )
        });
        let hdr_headroom = headroom.filter(|value| value.is_finite() && *value > 1.0);
        let diagnose = task.diagnostics.any();
        let hdr_fast = !diagnose
            && task.snapshot.hdr.is_some()
            && hdr_headroom.is_some()
            && task.native_color_space.is_some();
        let render_native_space = if diagnose {
            None
        } else {
            task.native_color_space
        };
        let (delivered, core) = LensTrace::capture(trace.as_ref(), || {
            self.render(
                &session.source,
                &bytes,
                &task.snapshot,
                task.target,
                &task.plan_id,
                &task.inputs,
                Some(&superseded),
                task.analysis_binding.as_ref(),
                Some(task.local_lut.as_slice()),
                task.person.as_ref().map(|attachment| &attachment.binding),
                task.skin.as_ref().map(|attachment| &attachment.binding),
                task.warp.as_ref().map(|attachment| &attachment.binding),
                task.makeup.as_ref().map(|attachment| &attachment.binding),
                task.portrait.as_ref(),
                task.auto.as_ref(),
                task.lens.as_ref(),
                task.photo_blur_depth.as_ref(),
                &task.ranges,
                task.identity.gesture.is_some() && !diagnose,
                !diagnose
                    && (task.snapshot.hdr.is_none()
                        && (task.display_target == crate::frame::DisplayTarget::Srgb
                            || task.native_color_space.is_some())
                        || hdr_fast),
                render_native_space,
                hdr_headroom,
            )
        });
        let mut delivered = delivered?;
        let mut fast = delivered.fast.take();
        let native = fast.as_mut().and_then(|fast| fast.native.take());
        let edr_native = fast.as_mut().and_then(|fast| fast.edr_native.take());
        let frame_w = fast
            .as_ref()
            .map_or(delivered.image.width(), |fast| fast.width);
        let frame_h = fast
            .as_ref()
            .map_or(delivered.image.height(), |fast| fast.height);
        let lens_receipt = trace.map(|trace| {
            trace.finish(
                self.trace(),
                task.lens
                    .as_ref()
                    .is_some_and(|lens| lens.ops.is_effective()),
                (frame_w, frame_h),
                core,
            )
        });
        // 先在**分配之前**按实际交付尺寸申请帧租约，再转 sRGB8；
        // 租约放进帧里，随最后一个持有者释放。
        let expected = u64::from(frame_w)
            .checked_mul(u64::from(frame_h))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        // 原生直出帧不在 CPU 保存整幅 RGBA8，只保留有界元数据租约。
        let lease_bytes = if native.is_some() { 64 } else { expected };
        let lease = self
            .budget
            .try_acquire(BudgetKind::PreviewFrame, lease_bytes)?;
        // V3-01 诊断：把送显变换从 render 分开计时，定位帧耗时大头（默认关闭零开销）。
        // V3-03/3.4：按发起时冻结的送显目标选末端变换；两目标共用同一浮点工作图和
        // encode_rgba8 路径，只是 RGB 目标不同。sRGB 仍是默认/回退目标。
        let encode_ctx = TraceContext::source(task.identity.source_id.clone()).with_seq(task.seq);
        let encode_span = self.trace().timed("to_display", encode_ctx);
        // V4-5.5/2.3：交互候选走 GPU 快路时，sRGB RGBA8 与直方图已由设备侧交付，
        // 不再回读整幅 f32 或重做 CPU 显示编码/采样统计。
        // V4-12/10：诊断开启时强制走完整 CPU 工作图，在同一有效像素上取警示位图与统计。
        let diagnostics = if task.diagnostics.any() && fast.is_none() {
            Some(crate::diagnostics::diagnose_work_image(
                &delivered.image,
                task.diagnostics,
                lumicraft_io::Background::KeepAlpha,
            ))
        } else {
            None
        };
        let (pixels, histogram, edr_pixels) = if let Some(fast) = fast {
            (
                lumicraft_io::Srgb8 {
                    width: fast.width,
                    height: fast.height,
                    rgba: fast.rgba,
                    opaque: fast.opaque,
                },
                Some(fast.histogram),
                None,
            )
        } else {
            // V3-08：在送显变换与释放浮点工作图之前累计直方图（有界采样，辅助数据）。
            // 统计失败不影响主帧交付；透明视口返回无有效样本由前端按 has_samples 判定。
            let histogram = Some(lumicraft_core::accumulate_histogram(&delivered.image));
            let edr_pixels = if task.snapshot.hdr.is_some() {
                headroom.and_then(|headroom| self.edr_pixels(&delivered.image, headroom))
            } else {
                None
            };
            if task.snapshot.hdr.is_some() {
                let color = match task.display_target {
                    crate::frame::DisplayTarget::DisplayP3 => lumicraft_io::OutputColor::DisplayP3,
                    crate::frame::DisplayTarget::Srgb => lumicraft_io::OutputColor::Srgb,
                };
                lumicraft_io::map_hdr_output(
                    &mut delivered.image,
                    lumicraft_io::HdrOutput::Sdr(color),
                );
            }
            let pixels = match task.display_target {
                crate::frame::DisplayTarget::DisplayP3 => {
                    to_display_p3_8(&delivered.image, lumicraft_io::AlphaHandling::Keep)
                }
                crate::frame::DisplayTarget::Srgb => {
                    to_srgb8(&delivered.image, lumicraft_io::AlphaHandling::Keep)
                }
            };
            (pixels, histogram, edr_pixels)
        };
        drop(encode_span);
        drop(delivered);
        if native.is_none() && u64::try_from(pixels.rgba.len()).unwrap_or(u64::MAX) != expected {
            return Err(ServiceError::Fault("frame_length"));
        }
        Ok(PreviewFrame {
            token: task.token,
            seq: task.seq,
            identity: task.identity.clone(),
            plan_id: task.plan_id.clone(),
            pixels,
            lease: Some(std::sync::Arc::new(lease)),
            lens_receipt,
            display_target: task.display_target,
            display_generation: task.display_generation,
            histogram,
            diagnostics,
            edr_pixels,
            native,
            edr_native,
        })
    }

    /// 把执行结果交回状态机。**只有当前在途票**能改变画布。
    #[must_use]
    pub fn complete_preview(
        &self,
        token: u64,
        outcome: Result<PreviewFrame, ServiceError>,
    ) -> PreviewCompletion {
        let generation = lock(&self.state).map_or(0, |state| state.analysis.generation);
        let mut completion = match lock(&self.preview) {
            Ok(mut gate) => gate.complete(token, outcome, generation),
            Err(_) => PreviewCompletion {
                events: vec![preview::PreviewEvent::Discarded {
                    token,
                    reason: preview::RejectReason::UnknownToken,
                }],
            },
        };
        // V4-05：手势候选完成时按账本核对冻结快照仍属活跃手势已接纳补丁；
        // 确认、取消、切换后旧候选严格作废（不改变画面或状态）。
        for event in &mut completion.events {
            if let preview::PreviewEvent::FrameAccepted(frame) = event
                && let Some(scope) = &frame.identity.gesture
            {
                let valid = lock(&self.state).is_ok_and(|state| {
                    state.ledger.as_ref().is_some_and(|ledger| {
                        ledger.gesture_accepts(scope.intent, scope.patch_seq, &scope.content_key)
                    })
                });
                if !valid {
                    *event = preview::PreviewEvent::Discarded {
                        token,
                        reason: preview::RejectReason::StaleEdit,
                    };
                }
            }
        }
        for event in &completion.events {
            if let preview::PreviewEvent::FrameAccepted(frame) = event
                && let Some(receipt) = &frame.lens_receipt
            {
                receipt.delivered(self.trace(), "lens-accepted");
            }
        }
        completion
    }
}

/// V4-05：按账本冻结手势候选身份。只有活跃显式手势且未处于试用旁路时成立。
fn freeze_gesture_scope(
    trial_active: bool,
    ledger: &crate::gesture::EditLedger,
    gesture_intent: Option<u64>,
) -> Result<Option<GestureScope>, ServiceError> {
    let Some(intent) = gesture_intent else {
        return Ok(None);
    };
    if trial_active {
        return Err(ServiceError::Stale("gesture"));
    }
    match ledger.active_gesture_snapshot() {
        Some((active_intent, patch_seq, content_key)) if active_intent == intent => {
            Ok(Some(GestureScope {
                intent,
                patch_seq,
                content_key,
            }))
        }
        _ => Err(ServiceError::Stale("gesture")),
    }
}
