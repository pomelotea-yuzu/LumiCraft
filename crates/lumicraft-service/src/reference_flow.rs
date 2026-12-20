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
    /// 上次渲染的完整工作图（线性 RGBA，未送显量化），供取色与匹配分析用。
    pub frame: Option<lumicraft_core::work::WorkingImage>,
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

impl EditorService {
    /// 打开一张外部参考图（只读）。不查档、不建版本、不改当前会话。
    ///
    /// # Errors
    /// 打开、身份、格式、解码或预算错误沿用 io 分类；已有参考时先由调用方关闭。
    pub fn reference_open(&self, path: &Path) -> Result<ReferenceOpen, ServiceError> {
        let prepared = self.prepare_source(path)?;
        let size = prepared.session.source.effective_size;
        let source_kind = format!("{:?}", prepared.session.source.source_kind());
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
        let state = ReferenceState {
            id,
            session: prepared.session,
            binding: prepared.binding,
            snapshot,
            frame: None,
            file_name: file_name.clone(),
            interpretation,
        };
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
        let bytes = session.verified()?;
        let _lease = self.budget.try_acquire(BudgetKind::Work, 4 * 1024 * 1024)?;
        let work = lumicraft_io::normalize(&session.source, &bytes).map_err(ServiceError::Io)?;
        let plan = RenderPlan::compile(&snapshot, target).map_err(ServiceError::Plan)?;
        let rendered =
            lumicraft_core::execute_plan(&plan, &work, u64::MAX).map_err(ServiceError::Exec)?;
        // 留完整工作图供取色/分析；适配目标索引用整图坐标。
        {
            let mut slot = lock(&self.reference)?;
            if let Some(state) = slot.as_mut().filter(|state| state.id == session_id) {
                state.frame = Some(work);
            }
        }
        let srgb = to_srgb8(&rendered, AlphaHandling::FlattenOnLinearWhite);
        lumicraft_io::encode_png(&srgb).map_err(ServiceError::Io)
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
        let frame = state
            .frame
            .as_ref()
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
    /// 目标侧取确认文档、去掉已有参考匹配（避免二次计入）后的整幅取景工作图；
    /// 参考侧取会话缓存的完整工作图。两侧都按工作亮度判定，结果与视口无关。
    ///
    /// # Errors
    /// 无编辑会话、参考会话失配或未渲染帧、解码/预算失败。
    pub fn reference_match_analyze(
        &self,
        session_id: u64,
    ) -> Result<lumicraft_core::MatchAnalysis, ServiceError> {
        // 目标侧：确认文档去掉已有匹配，取基线配方前的整幅工作图。
        let (target_session, target_doc, revision) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let mut doc = ledger.confirmed().clone();
            if let Some(style) = doc.creative_style.as_mut()
                && let Some(color) = style.color.as_mut()
            {
                color.reference_match = None;
                if color.gradient.is_none()
                    && color.duotone.is_none()
                    && color.selective.is_none()
                    && color.split_tone.is_none()
                    && color.film_tone.is_none()
                {
                    style.color = None;
                }
            }
            (session, doc, ledger.revision())
        };
        let target_bytes = target_session.verified()?;
        let target_snapshot =
            lumicraft_io::snapshot_with_document(&target_session.source, &target_doc, revision);
        let target_work = lumicraft_io::normalize(&target_session.source, &target_bytes)
            .map_err(ServiceError::Io)?;
        // 取到「参考匹配」之前的像素：用去掉匹配的快照编计划并执行到完整工作图。
        let plan = RenderPlan::compile(&target_snapshot, RenderTarget::Full)
            .map_err(ServiceError::Plan)?;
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
