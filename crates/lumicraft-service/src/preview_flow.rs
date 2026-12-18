// FIX04 D4 · 视口发布与预览编排。PreviewGate / PublishedView 与账本联动仍在根模块。
// V3-09：预览请求在既有附件解析链上加了 LUT 恢复判定，顺序展开略超百行。
#![allow(
    clippy::too_many_lines,
    reason = "预览请求按附件解析顺序展开，恢复判定插入其中"
)]
use super::{
    Arc, BoundInput, BudgetKind, CompositionWire, EditorService, Extent, FaultPoint, FrameGeometry,
    FrameMeta, FramePacket, ImagingSnapshot, Observation, PreviewCompletion, PreviewDecision,
    PreviewFrame, PreviewIdentity, PreviewTask, PublishedView, RenderPlan, RenderTarget,
    ServiceError, TaskClass, TaskPriority, ViewportSignature, lock, observed_document, preview,
    to_display_p3_8, to_srgb8,
};
use crate::{lens::LensTrace, trace::TraceContext};
use std::sync::atomic::Ordering;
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

    /// V3-03/4.1：导出目标预览——取当前确认文档按成片目标（原尺寸或长边 2048）
    /// 离屏渲染成固定 sRGB SDR 的 8-bit 像素，不写真文件、不改主画布帧代次。
    ///
    /// 复用 [`Self::execute_preview`] 的成像管线：预览与成片共用同一浮点配方，
    /// 只是末端固定 sRGB 变换（即使编辑画布在 P3 模式）。用独立的高位 seq 段避免
    /// 与主画布预览的序号空间冲突；渲染完即释放像素租约。
    ///
    /// # Errors
    ///
    /// 没有会话、成片目标非法、计划／预算／解码失败。
    pub fn export_preview(&self, original_size: bool) -> Result<lumicraft_io::Srgb8, ServiceError> {
        let (generation, viewport) = {
            let state = lock(&self.state)?;
            state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            // R2：导出预览只反映已确认文档；有未提交草稿时先确认，不拿草稿冒充成片。
            if ledger.has_draft() {
                return Err(ServiceError::Fault("export_preview_unconfirmed"));
            }
            let viewport = state
                .published_viewport
                .ok_or(ServiceError::Fault("no_viewport"))?;
            (state.view_generation, viewport)
        };
        // 高位 seq 段 + 单调递增：导出预览不与主画布预览共用序号，多次调用也不撞号。
        let seq = u64::MAX - 1_000_000 + self.export_preview_seq.fetch_add(1, Ordering::SeqCst);
        let published = PublishedView {
            intent: 0,
            generation,
            viewport,
        };
        let target = if original_size {
            RenderTarget::Full
        } else {
            RenderTarget::Fit {
                width: 2048,
                height: 2048,
            }
        };
        // 导出预览不能抢占主画布在途票：有在途时明确拒绝，调用方可重试。
        if lock(&self.preview)?.has_in_flight() {
            return Err(ServiceError::Busy("preview"));
        }
        let task =
            match self.request_preview_published(seq, published, target, Observation::After)? {
                PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
            };
        let frame = self.execute_preview(&task)?;
        // 立即结算并归还 gate 的票与像素租约；导出预览的高位 seq 不会被主画布认作新帧。
        let pixels = frame.pixels.clone();
        let _ = self.complete_preview(frame.token, Ok(frame));
        Ok(pixels)
    }

    /// 按已发布视图登记一次预览请求：预览本身**不写视图**。
    ///
    /// # Errors
    ///
    /// 没有会话；所引用的代次／视口已被更新的发布取代（`stale_context`）。
    pub fn request_preview_published(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
    ) -> Result<PreviewDecision, ServiceError> {
        let (session, mut snapshot, view, edit, observed_warp) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            if state.view_generation != published.generation
                || state.published_viewport != Some(published.viewport)
            {
                return Err(ServiceError::Stale("stale_context"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let candidate = state.trial.as_ref().map_or_else(
                || ledger.candidate().clone(),
                |trial| trial.document.clone(),
            );
            let observed = observed_document(&candidate, observation);
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &observed, ledger.revision());
            (
                session,
                snapshot,
                published.generation,
                ledger.render_generation(),
                observed.warp,
            )
        };
        let identity = PreviewIdentity {
            source_id: session.source.log_label(),
            view_generation: view,
            viewport: published.viewport,
            edit_generation: edit,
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
        let document = self.document();
        // C17：滑杆草稿随候选文档进入预览，确认头不动但照片像素必须变。
        let makeup_document = self.candidate_document();
        let skin = crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            document.as_ref().and_then(|doc| doc.skin.as_ref()),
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
            makeup_document.as_ref().and_then(|doc| doc.makeup.as_ref()),
            person.as_ref(),
        )?;
        // 最终入队复核：慢准备／编译期间代次若已推进，旧准备一律作废。
        self.verify_preview_context(&identity)?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        // C21：深度附件随确切方案从档库解析；与执行端共用同一份绑定编 plan_id。
        let lens = self.resolve_lens_attachment(&snapshot)?;
        // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同一份绑定编身份。
        let range_objects = crate::manual_mask_range::resolve_range_attachments(
            self,
            &snapshot,
            session.source.effective_size,
        )?;
        let range_bindings: Vec<lumicraft_core::RangeBinding> = range_objects
            .iter()
            .map(lumicraft_core::range_binding)
            .collect();
        let plan = RenderPlan::compile_with_ranges(
            &snapshot,
            target,
            &inputs,
            person.as_ref().map(|attachment| &attachment.binding),
            local_lut.as_ref(),
            skin.as_ref().map(|attachment| &attachment.binding),
            warp.as_ref().map(|attachment| &attachment.binding),
            makeup.as_ref().map(|attachment| &attachment.binding),
            auto.as_ref()
                .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
            None,
            lens.as_ref().map(|attachment| &attachment.ops),
            &range_bindings,
        )?;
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
    pub fn composition(&self, observation: Observation) -> Result<CompositionWire, ServiceError> {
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
        if ledger.render_generation() != identity.edit_generation {
            return Err(ServiceError::Stale("edit"));
        }
        Ok(())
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
    pub fn request_preview_observed(
        &self,
        seq: u64,
        viewport: ViewportSignature,
        target: RenderTarget,
        observation: Observation,
    ) -> Result<PreviewDecision, ServiceError> {
        let (session, mut snapshot, view, edit, observed_warp) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let candidate = state.trial.as_ref().map_or_else(
                || ledger.candidate().clone(),
                |trial| trial.document.clone(),
            );
            let observed = observed_document(&candidate, observation);
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &observed, ledger.revision());
            (
                session,
                snapshot,
                state.view_generation,
                ledger.render_generation(),
                observed.warp,
            )
        };
        let identity = PreviewIdentity {
            source_id: session.source.log_label(),
            view_generation: view,
            viewport,
            edit_generation: edit,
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
        let document = self.document();
        // C17：滑杆草稿随候选文档进入预览，确认头不动但照片像素必须变。
        let makeup_document = self.candidate_document();
        let skin = crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            document.as_ref().and_then(|doc| doc.skin.as_ref()),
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
            makeup_document.as_ref().and_then(|doc| doc.makeup.as_ref()),
            person.as_ref(),
        )?;
        // 最终入队复核：慢准备／编译期间代次若已推进，旧准备一律作废。
        self.verify_preview_context(&identity)?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        // C21：深度附件随确切方案从档库解析；与执行端共用同一份绑定编 plan_id。
        let lens = self.resolve_lens_attachment(&snapshot)?;
        // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同一份绑定编身份。
        let range_objects = crate::manual_mask_range::resolve_range_attachments(
            self,
            &snapshot,
            session.source.effective_size,
        )?;
        let range_bindings: Vec<lumicraft_core::RangeBinding> = range_objects
            .iter()
            .map(lumicraft_core::range_binding)
            .collect();
        let plan = RenderPlan::compile_with_ranges(
            &snapshot,
            target,
            &inputs,
            person.as_ref().map(|attachment| &attachment.binding),
            local_lut.as_ref(),
            skin.as_ref().map(|attachment| &attachment.binding),
            warp.as_ref().map(|attachment| &attachment.binding),
            makeup.as_ref().map(|attachment| &attachment.binding),
            auto.as_ref()
                .map_or(&[][..], |attachment| attachment.bindings.as_slice()),
            None,
            lens.as_ref().map(|attachment| &attachment.ops),
            &range_bindings,
        )?;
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
        let current = self.composition(observation)?;
        if current.composition_id != composition_id || current.edit_generation != edit_generation {
            return Err(ServiceError::Stale("composition"));
        }
        self.request_preview_published(seq, published, target, observation)
    }

    /// 执行一张预览票。可由调用方放到后台线程；不持状态锁。
    ///
    /// # Errors
    ///
    /// 上下文已变、计划身份不符、解码／执行／预算失败。
    pub fn execute_preview(&self, task: &PreviewTask) -> Result<PreviewFrame, ServiceError> {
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
        // 被新请求取代时不再白算：块之间与修补候选之间都可中止。
        let superseded = || lock(&self.preview).is_ok_and(|gate| gate.is_superseded(task));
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
                task.local_lut.as_ref(),
                task.person.as_ref().map(|attachment| &attachment.binding),
                task.skin.as_ref().map(|attachment| &attachment.binding),
                task.warp.as_ref().map(|attachment| &attachment.binding),
                task.makeup.as_ref().map(|attachment| &attachment.binding),
                task.auto.as_ref(),
                task.lens.as_ref(),
                &task.ranges,
            )
        });
        let delivered = delivered?;
        let lens_receipt = trace.map(|trace| {
            trace.finish(
                self.trace(),
                task.lens
                    .as_ref()
                    .is_some_and(|lens| lens.ops.is_effective()),
                (delivered.image.width(), delivered.image.height()),
                core,
            )
        });
        // V3-08：在送显变换与释放浮点工作图之前累计直方图（有界采样，辅助数据）。
        // 统计失败不影响主帧交付；透明视口返回无有效样本由前端按 has_samples 判定。
        let histogram = Some(lumicraft_core::accumulate_histogram(&delivered.image));
        // 先在**分配之前**按实际交付尺寸申请帧租约，再转 sRGB8；
        // 租约放进帧里，随最后一个持有者释放。
        let expected = u64::from(delivered.image.width())
            .checked_mul(u64::from(delivered.image.height()))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        let lease = self
            .budget
            .try_acquire(BudgetKind::PreviewFrame, expected)?;
        // V3-01 诊断：把送显变换从 render 分开计时，定位帧耗时大头（默认关闭零开销）。
        // V3-03/3.4：按发起时冻结的送显目标选末端变换；两目标共用同一浮点工作图和
        // encode_rgba8 路径，只是 RGB 目标不同。sRGB 仍是默认/回退目标。
        let encode_ctx = TraceContext::source(task.identity.source_id.clone()).with_seq(task.seq);
        let encode_span = self.trace().timed("to_display", encode_ctx);
        let pixels = match task.display_target {
            crate::frame::DisplayTarget::DisplayP3 => {
                to_display_p3_8(&delivered.image, lumicraft_io::AlphaHandling::Keep)
            }
            crate::frame::DisplayTarget::Srgb => {
                to_srgb8(&delivered.image, lumicraft_io::AlphaHandling::Keep)
            }
        };
        drop(encode_span);
        drop(delivered);
        if u64::try_from(pixels.rgba.len()).unwrap_or(u64::MAX) != expected {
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
        let completion = match lock(&self.preview) {
            Ok(mut gate) => gate.complete(token, outcome, generation),
            Err(_) => PreviewCompletion {
                events: vec![preview::PreviewEvent::Discarded {
                    token,
                    reason: preview::RejectReason::UnknownToken,
                }],
            },
        };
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
