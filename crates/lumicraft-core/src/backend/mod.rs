pub mod cpu;

use crate::Op;

/// 一帧图像。骨架阶段只带尺寸与像素缓冲，后续换成 GPU 纹理句柄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl Frame {
    #[must_use]
    pub fn new(width: u32, height: u32, data: Vec<u8>) -> Self {
        Self {
            width,
            height,
            data,
        }
    }

    #[must_use]
    pub fn empty(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; width as usize * height as usize * 4],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    Unsupported(&'static str),
    InvalidParam(String),
    Backend(String),
}

impl core::fmt::Display for EngineError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unsupported(what) => write!(f, "unsupported: {what}"),
            Self::InvalidParam(what) => write!(f, "invalid param: {what}"),
            Self::Backend(what) => write!(f, "backend error: {what}"),
        }
    }
}

impl std::error::Error for EngineError {}

/// 后端：同一份 op 列表，CPU 与 GPU 两种实现。
pub trait Backend {
    fn name(&self) -> &'static str;

    /// 执行 op 列表。
    ///
    /// # Errors
    ///
    /// 当 op 未实现、输入非法或后端资源不足时返回 [`EngineError`]。
    fn run(&mut self, ops: &[Op], input: Frame) -> Result<Frame, EngineError>;
}
