//! V3-20 · 参考图会话：外部文件只读加载、独立取景与取色。
//!
//! 参考图不建编辑版本、不写档库、不改选片与当前会话；按内容身份 + 解释绑定本次读取。
//! 换参考先撤销旧候选，读失败保留原参考。帧按基线配方渲染，取色按已绘制帧的线性数据。

use std::path::Path;
use std::sync::Arc;

use lumicraft_core::{ParamSet, RenderPlan, RenderTarget};
use lumicraft_io::{AlphaHandling, to_srgb8};

use super::{BudgetKind, EditorService, ImagingSnapshot, ServiceError, SourceBinding, lock};

/// 一张只读参考会话。持有独立源与基线快照，不进入账本/历史/最近项目。
#[derive(Debug, Clone)]
pub struct ReferenceState {
    pub id: u64,
    /// 独立只读源（不共享当前会话的激活）。
    pub session: Arc<super::Session>,
    pub binding: SourceBinding,
    pub snapshot: ImagingSnapshot,
    /// 上次渲染的完整工作图（源尺寸线性 RGBA），供匹配分析用，与视口无关。
    pub frame: Option<lumicraft_core::work::WorkingImage>,
    /// 上次实际送显的呈现帧（与 PNG 同源），供按画面坐标取色；换帧即替换，不随平移积累。
    pub present_frame: Option<lumicraft_core::work::WorkingImage>,
    pub file_name: String,
    /// 本次读取绑定的内容解释（路径 + 解释版本），同路径内容变化需重选。
    pub interpretation: String,
}

/// 参考会话开场回执。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceOpen {
    pub session_id: u64,
    pub file_name: String,
    pub width: u32,
    pub height: u32,
    pub source_kind: String,
    /// 无声明 JPEG 的假定提示。
    pub interpretation_note: String,
}

/// V4-14/10：临时准备的只读参考（首帧解码成功前不替换当前会话）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferencePrepared {
    pub prepared_id: u64,
    pub file_name: String,
    pub width: u32,
    pub height: u32,
    pub source_kind: String,
    pub interpretation_note: String,
}

impl ReferencePrepared {
    fn from_state(state: &ReferenceState, note: String) -> Self {
        let size = state.session.source.effective_size;
        Self {
            prepared_id: state.id,
            file_name: state.file_name.clone(),
            width: size.0,
            height: size.1,
            source_kind: format!("{:?}", state.session.source.source_kind()),
            interpretation_note: note,
        }
    }
}

impl EditorService {
    /// 打开一张外部参考图（只读）。不查档、不建版本、不改当前会话。
    ///
    /// # Errors
    /// 打开、身份、格式、解码或预算错误沿用 io 分类；已有参考时先由调用方关闭。
    pub fn reference_open(&self, path: &Path) -> Result<ReferenceOpen, ServiceError> {
        let info = self.reference_prepare(path)?;
        self.reference_accept(info.prepared_id)
    }

    fn build_reference_state(&self, path: &Path) -> Result<(ReferenceState, String), ServiceError> {
        let prepared = self.prepare_source(path)?;
        let size = prepared.session.source.effective_size;
        let snapshot = lumicraft_io::snapshot_for(&prepared.session.source, ParamSet::default(), 0);
        let interpretation = format!("{}:{}", size.0, size.1);
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let id = self
            .reference_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let declared = prepared.session.source.color_info().declared.clone();
        let note = if declared.contains("无声明") || declared.is_empty() {
            "无色彩声明，按 sRGB 假定显示（可单独更正参考侧解释）".to_string()
        } else {
            String::new()
        };
        Ok((
            ReferenceState {
                id,
                session: prepared.session,
                binding: prepared.binding,
                snapshot,
                frame: None,
                present_frame: None,
                file_name,
                interpretation,
            },
            note,
        ))
    }

    /// V4-14/10：有界准备一张临时参考，不替换当前参考；新的准备释放旧的临时租约。
    ///
    /// # Errors
    /// 打开、身份、格式、解码或预算错误沿用 io 分类；失败时当前参考保持不变。
    pub fn reference_prepare(&self, path: &Path) -> Result<ReferencePrepared, ServiceError> {
        let (state, note) = self.build_reference_state(path)?;
        let info = ReferencePrepared::from_state(&state, note);
        *lock(&self.reference_pending)? = Some(state);
        Ok(info)
    }

    /// 渲染临时参考的一帧；失败/取消时当前参考不变。
    ///
    /// # Errors
    /// 临时会话失配、解码/计划/预算或编码失败。
    pub fn reference_prepared_frame(
        &self,
        prepared_id: u64,
        target: RenderTarget,
    ) -> Result<Vec<u8>, ServiceError> {
        let (session, snapshot) = {
            let slot = lock(&self.reference_pending)?;
            let state = slot
                .as_ref()
                .filter(|state| state.id == prepared_id)
                .ok_or(ServiceError::Stale("reference_prepared"))?;
            (Arc::clone(&state.session), state.snapshot.clone())
        };
        let (png, rendered, work) = self.render_reference_bytes(&session, &snapshot, target)?;
        let mut slot = lock(&self.reference_pending)?;
        if let Some(state) = slot.as_mut().filter(|state| state.id == prepared_id) {
            state.frame = Some(work);
            state.present_frame = Some(rendered);
        }
        Ok(png)
    }

    /// 首帧解码成功后按代次接纳临时参考；旧参考随替换释放。
    ///
    /// # Errors
    /// `prepared_id` 已失效或被更新的准备取代。
    pub fn reference_accept(&self, prepared_id: u64) -> Result<ReferenceOpen, ServiceError> {
        let mut pending = lock(&self.reference_pending)?;
        let state = pending
            .take()
            .filter(|state| state.id == prepared_id)
            .ok_or(ServiceError::Stale("reference_prepared"))?;
        let size = state.session.source.effective_size;
        let source_kind = format!("{:?}", state.session.source.source_kind());
        let file_name = state.file_name.clone();
        let declared = state.session.source.color_info().declared.clone();
        let note = if declared.contains("无声明") || declared.is_empty() {
            "无色彩声明，按 sRGB 假定显示（可单独更正参考侧解释）".to_string()
        } else {
            String::new()
        };
        let id = state.id;
        *lock(&self.reference)? = Some(state);
        Ok(ReferenceOpen {
            session_id: id,
            file_name,
            width: size.0,
            height: size.1,
            source_kind,
            interpretation_note: note,
        })
    }

    /// 放弃未接纳的临时参考并释放其租约。
    pub fn reference_discard(&self, prepared_id: u64) {
        if let Ok(mut pending) = lock(&self.reference_pending)
            && pending
                .as_ref()
                .is_some_and(|state| state.id == prepared_id)
        {
            *pending = None;
        }
    }

    /// 关闭当前参考会话，释放其独占源与缓存帧。
    pub fn reference_close(&self, session_id: u64) {
        let Ok(mut slot) = lock(&self.reference) else {
            return;
        };
        if slot.as_ref().is_some_and(|state| state.id == session_id) {
            *slot = None;
        }
    }

    /// 当前参考会话是否存在且仍是指定 id。
    pub fn reference_active(&self, session_id: u64) -> bool {
        lock(&self.reference)
            .ok()
            .and_then(|slot| {
                slot.as_ref()
                    .filter(|state| state.id == session_id)
                    .map(|_| ())
            })
            .is_some()
    }

    /// 渲染参考图一帧（fit 适窗或 100% 全带），封成 sRGB PNG。
    /// 同时把完整线性工作图留在会话里，供取色与分析复用。
    ///
    /// # Errors
    /// 会话失配、解码/计划/预算失败或编码失败。
    pub fn reference_frame(
        &self,
        session_id: u64,
        target: RenderTarget,
    ) -> Result<Vec<u8>, ServiceError> {
        let (session, snapshot) = {
            let slot = lock(&self.reference)?;
            let state = slot
                .as_ref()
                .filter(|state| state.id == session_id)
                .ok_or(ServiceError::Stale("reference_session"))?;
            (Arc::clone(&state.session), state.snapshot.clone())
        };
        let (png, rendered, work) = self.render_reference_bytes(&session, &snapshot, target)?;
        let mut slot = lock(&self.reference)?;
        if let Some(state) = slot.as_mut().filter(|state| state.id == session_id) {
            state.frame = Some(work);
            state.present_frame = Some(rendered);
        }
        Ok(png)
    }

    fn render_reference_bytes(
        &self,
        session: &Arc<super::Session>,
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
    ) -> Result<
        (
            Vec<u8>,
            lumicraft_core::work::WorkingImage,
            lumicraft_core::work::WorkingImage,
        ),
        ServiceError,
    > {
        let bytes = session.verified()?;
        let _lease = self.budget.try_acquire(BudgetKind::Work, 4 * 1024 * 1024)?;
        let work = lumicraft_io::normalize(&session.source, &bytes).map_err(ServiceError::Io)?;
        let plan = RenderPlan::compile(snapshot, target).map_err(ServiceError::Plan)?;
        let rendered =
            lumicraft_core::execute_plan(&plan, &work, u64::MAX).map_err(ServiceError::Exec)?;
        let srgb = to_srgb8(&rendered, AlphaHandling::FlattenOnLinearWhite);
        let png = lumicraft_io::encode_png(&srgb).map_err(ServiceError::Io)?;
        Ok((png, rendered, work))
    }

    /// 从参考侧上次渲染的线性工作图按坐标取一个 sRGB 色样。
    ///
    /// # Errors
    /// 会话失配或尚未渲染帧。
    pub fn reference_sample(
        &self,
        session_id: u64,
        x: u32,
        y: u32,
        radius: u32,
    ) -> Result<Option<lumicraft_core::ColorSample>, ServiceError> {
        let slot = lock(&self.reference)?;
        let state = slot
            .as_ref()
            .filter(|state| state.id == session_id)
            .ok_or(ServiceError::Stale("reference_session"))?;
        // V4-14/11：按实际呈现帧坐标取样；呈现帧与送显 PNG 同源，透明点由 sample_color 判空。
        let frame = state
            .present_frame
            .as_ref()
            .or(state.frame.as_ref())
            .ok_or(ServiceError::Fault("reference.no_frame"))?;
        Ok(lumicraft_core::sample_color(
            frame.as_slice(),
            (frame.width(), frame.height()),
            x,
            y,
            radius,
        ))
    }

    /// 本机分析当前照片与参考图，给出明暗/色调/饱和度三项建议。
    ///
    /// V4-14/13：按真实配方与已核验附件，在 `color_order` 的 `style.color.match` 槽之前
    /// 截断：匹配前的光色、曲线、LUT 与调色参与统计，匹配及其后的创意调色与构图后光效
    /// 只参与最终候选与出片。目标侧取完整 O 格（有效裁后足迹，与查看倍率无关），
    /// 参考侧取会话整幅有效工作图；生效附件失联直接报错，不静默旁路。
    ///
    /// # Errors
    /// 无编辑会话、参考会话失配或未渲染帧、生效 LUT/范围附件失联、解码/预算失败。
    pub fn reference_match_analyze(
        &self,
        session_id: u64,
    ) -> Result<lumicraft_core::MatchAnalysis, ServiceError> {
        use lumicraft_core::{
            COLOR_DUOTONE_KEY, COLOR_FILM_TONE_KEY, COLOR_GRADIENT_KEY, COLOR_MATCH_KEY,
            COLOR_SELECTIVE_KEY, COLOR_SPLIT_TONE_KEY,
        };
        let (target_session, mut doc, revision) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            (session, ledger.confirmed().clone(), ledger.revision())
        };
        if let Some(style) = doc.creative_style.as_mut() {
            style.effects = None; // 构图后光效只参与候选与出片
            if let Some(pos) = style.color_order.iter().position(|k| k == COLOR_MATCH_KEY) {
                let after = style.color_order[pos + 1..].to_vec();
                if let Some(color) = style.color.as_mut() {
                    color.reference_match = None;
                    for key in after {
                        match key.as_str() {
                            COLOR_GRADIENT_KEY => color.gradient = None,
                            COLOR_DUOTONE_KEY => color.duotone = None,
                            COLOR_SELECTIVE_KEY => color.selective = None,
                            COLOR_SPLIT_TONE_KEY => color.split_tone = None,
                            COLOR_FILM_TONE_KEY => color.film_tone = None,
                            _ => {}
                        }
                    }
                }
                style.color_order.truncate(pos + 1);
            }
        }
        let mut target_snapshot =
            lumicraft_io::snapshot_with_document(&target_session.source, &doc, revision);
        let (view_snapshot, local_lut, recovery) = self.prepare_lut_for_view(&target_snapshot)?;
        if recovery {
            return Err(ServiceError::Fault("reference.match.lut_missing"));
        }
        target_snapshot = view_snapshot;
        let range_objects = crate::manual_mask_range::resolve_range_attachments(
            self,
            &target_snapshot,
            target_session.source.effective_size,
        )?;
        let range_bindings: Vec<_> = range_objects
            .iter()
            .map(lumicraft_core::range_binding)
            .collect();
        let plan = RenderPlan::compile_with_ranges(
            &target_snapshot,
            RenderTarget::Full,
            &[],
            None,
            Some(local_lut.as_slice()),
            None,
            None,
            None,
            &[],
            None,
            None,
            &range_bindings,
        )
        .map_err(ServiceError::Plan)?;
        let target_bytes = target_session.verified()?;
        let target_work = lumicraft_io::normalize(&target_session.source, &target_bytes)
            .map_err(ServiceError::Io)?;
        let target_rendered = lumicraft_core::execute_plan(&plan, &target_work, u64::MAX)
            .map_err(ServiceError::Exec)?;

        let reference_frame = {
            let slot = lock(&self.reference)?;
            let reference = slot
                .as_ref()
                .filter(|state| state.id == session_id)
                .ok_or(ServiceError::Stale("reference_session"))?;
            reference
                .frame
                .clone()
                .ok_or(ServiceError::Fault("reference.no_frame"))?
        };

        Ok(lumicraft_core::analyze_reference_match(
            target_rendered.as_slice(),
            (target_rendered.width(), target_rendered.height()),
            reference_frame.as_slice(),
            (reference_frame.width(), reference_frame.height()),
        ))
    }
}
