use crate::{Backend, EngineError, Frame, Op};

/// CPU 后端：作为基准实现与 GPU 不可用时的降级路径。
#[derive(Debug, Default)]
pub struct CpuBackend {
    executed: usize,
}

impl CpuBackend {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn executed(&self) -> usize {
        self.executed
    }
}

impl Backend for CpuBackend {
    fn name(&self) -> &'static str {
        "cpu"
    }

    fn run(&mut self, ops: &[Op], input: Frame) -> Result<Frame, EngineError> {
        // 骨架阶段：调色 op 先做直通，保证"导入→调色→导出"链路可跑；
        // 具体像素实现按里程碑补，先让 op 列表成为唯一事实来源。
        for op in ops {
            match op {
                Op::Grade { .. } => {}
                other => {
                    return Err(EngineError::Unsupported(match other {
                        Op::Convolve { .. } => "convolve",
                        Op::Gaussian { .. } => "gaussian",
                        Op::Median { .. } => "median",
                        Op::Hsl { .. } => "hsl",
                        Op::Mask { .. } => "mask",
                        Op::Warp { .. } => "warp",
                        Op::Composite { .. } => "composite",
                        Op::Resize { .. } => "resize",
                        Op::Grade { .. } => unreachable!(),
                    }));
                }
            }
        }
        self.executed += ops.len();
        Ok(input)
    }
}

#[cfg(test)]
mod tests {
    use super::CpuBackend;
    use crate::{Backend, Frame, Op};

    #[test]
    fn grade_is_passthrough_for_now() {
        let mut backend = CpuBackend::new();
        let input = Frame::empty(2, 2);
        let out = backend
            .run(
                &[Op::Grade {
                    curve: Some("exposure".into()),
                    lut: None,
                    strength: 1.0,
                }],
                input.clone(),
            )
            .expect("grade should run");
        assert_eq!(out, input);
        assert_eq!(backend.executed(), 1);
    }

    #[test]
    fn unsupported_op_is_reported() {
        let mut backend = CpuBackend::new();
        let err = backend
            .run(&[Op::Median { radius: 2 }], Frame::empty(2, 2))
            .expect_err("median not implemented yet");
        assert!(err.to_string().contains("median"));
    }
}
