//! C13-03 · 供组合效果消费的测试提交入口。
//!
//! 辅助图与覆盖度由夹具提供，不从本机索引或当前会话猜；正式准备与 C30 共享接缝
//! 只用这里交来的有类型、已验证依赖。产品路径没有复合风格 UI，因此入口只在
//! `cfg(test)` 打开，正式预览与出片共用的仍是同一份确认快照与目标编译。

use std::sync::Arc;

use lumicraft_core::{
    AnalysisRequestKey, CompositeBinding, ImagingSnapshot, RenderPlan, RenderTarget, WorkingImage,
    execute_plan,
};

use crate::error::ServiceError;
use crate::{EditorService, lock};

/// 一份测试提交：每个必需附件都是显式交来的，不允许“缺一个也算完整”。
#[derive(Debug, Clone)]
pub struct CompositeSubmission {
    pub snapshot: ImagingSnapshot,
    pub binding: CompositeBinding,
    pub expected: AnalysisRequestKey,
    pub target: RenderTarget,
    pub local_lut: Vec<lumicraft_core::VerifiedLut>,
}

impl EditorService {
    /// 从同一确认快照与一份测试提交准备／执行准确目标。
    ///
    /// 先核对快照仍是当前确认值，再按 C30 的复合+单 LUT 接缝编译；任一必需绑定缺失
    /// 或期望键不符都明确失败，不落到“只有单 LUT”的降级计划。
    ///
    /// # Errors
    ///
    /// 没有会话、确认快照不符、附件与期望键不符或目标几何／数值错误。
    #[doc(hidden)]
    pub fn execute_composite_submission_for_test(
        &self,
        submission: &CompositeSubmission,
    ) -> Result<WorkingImage, ServiceError> {
        let confirmed = self.committed().ok_or(ServiceError::NotCommitted)?;
        if confirmed != submission.snapshot {
            return Err(ServiceError::Stale("composite.snapshot"));
        }
        if submission.binding.coverage.request() != &submission.expected {
            return Err(ServiceError::Stale("composite.expected"));
        }
        let session = {
            let state = lock(&self.state)?;
            Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?)
        };
        let bytes = session.verified()?;
        let plan = RenderPlan::compile_with_composite_and_local_lut(
            &submission.snapshot,
            submission.target,
            &[],
            &submission.binding,
            &submission.expected,
            Some(submission.local_lut.as_slice()),
        )?;
        if !plan.stages().contains(&"working.composite") {
            return Err(ServiceError::Fault("composite.stage"));
        }
        let working = self.working_for(&session.source, &bytes, &plan)?;
        execute_plan(&plan, &working.image, 1_000_000).map_err(Into::into)
    }
}
