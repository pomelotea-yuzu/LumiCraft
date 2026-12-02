use crate::{Backend, EngineError, Frame, Op, ParamSet};

/// 渲染上下文：尺寸与后续扩展的精度、色彩空间。
#[derive(Debug, Clone, Copy)]
pub struct RenderCtx {
    pub width: u32,
    pub height: u32,
}

/// 效果：把参数翻译成 op 列表，无状态、可单测。
pub trait Effect: Send + Sync {
    fn name(&self) -> &'static str;

    /// 生成该效果的 op。
    ///
    /// # Errors
    ///
    /// 参数缺失或非法时返回 [`EngineError`]。
    fn build_ops(&self, ctx: &RenderCtx, params: &ParamSet) -> Result<Vec<Op>, EngineError>;
}

/// 管线：按顺序组合效果，产出唯一一份 op 列表。
#[derive(Default)]
pub struct Pipeline {
    steps: Vec<Box<dyn Effect>>,
}

impl Pipeline {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, effect: impl Effect + 'static) {
        self.steps.push(Box::new(effect));
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// 生成完整 op 列表；预览与导出共用。
    ///
    /// # Errors
    ///
    /// 任一效果构建失败时返回 [`EngineError`]。
    pub fn build_ops(&self, ctx: &RenderCtx, params: &ParamSet) -> Result<Vec<Op>, EngineError> {
        let mut ops = Vec::new();
        for step in &self.steps {
            ops.extend(step.build_ops(ctx, params)?);
        }
        Ok(ops)
    }

    /// 在指定后端执行。
    ///
    /// # Errors
    ///
    /// op 构建或后端执行失败时返回 [`EngineError`]。
    pub fn run(
        &self,
        backend: &mut dyn Backend,
        ctx: &RenderCtx,
        params: &ParamSet,
        input: Frame,
    ) -> Result<Frame, EngineError> {
        let ops = self.build_ops(ctx, params)?;
        backend.run(&ops, input)
    }
}

/// 曝光效果：把 EV 翻译成调色 op。
pub struct ExposureEffect;

impl Effect for ExposureEffect {
    fn name(&self) -> &'static str {
        "exposure"
    }

    fn build_ops(&self, _ctx: &RenderCtx, params: &ParamSet) -> Result<Vec<Op>, EngineError> {
        // 用冻结的稳定 key（选型 §3），不再自造 "exposure.exposure"
        let ev = params.f32(&crate::ParamKey::new(crate::Domain::Exposure, "ev"));
        Ok(vec![Op::Grade {
            curve: Some("exposure".to_owned()),
            lut: None,
            strength: ev,
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::{ExposureEffect, Pipeline, RenderCtx};
    use crate::{Domain, ParamKey, ParamSet, ParamValue};

    #[test]
    fn builds_ops_from_params() {
        let mut pipeline = Pipeline::new();
        pipeline.push(ExposureEffect);

        let mut params = ParamSet::new();
        params
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(1.5),
                crate::SourceKind::Ordinary,
            )
            .expect("合法曝光值应通过校验");

        let ops = pipeline
            .build_ops(
                &RenderCtx {
                    width: 64,
                    height: 64,
                },
                &params,
            )
            .expect("build ops");
        assert_eq!(ops.len(), 1);
    }

    #[test]
    fn empty_pipeline_builds_nothing() {
        let pipeline = Pipeline::new();
        let ops = pipeline
            .build_ops(
                &RenderCtx {
                    width: 8,
                    height: 8,
                },
                &ParamSet::new(),
            )
            .expect("build ops");
        assert_eq!(ops.len(), 0);
        assert!(pipeline.is_empty());
    }
}
