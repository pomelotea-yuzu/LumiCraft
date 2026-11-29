//! 图像 I/O：解码、编码、色彩空间与元数据。
//!
//! 骨架阶段只定义接口；具体格式实现按里程碑补（PNG/JPEG 优先）。

use lumicraft_core::Frame;
use std::path::Path;

/// 支持的输出格式。PNG 已纳入 P0。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    WebP,
    Tiff,
}

impl ImageFormat {
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::WebP => "webp",
            Self::Tiff => "tiff",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IoError {
    UnsupportedFormat(String),
    NotFound(String),
    Decode(String),
    Encode(String),
}

impl core::fmt::Display for IoError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedFormat(what) => write!(f, "unsupported format: {what}"),
            Self::NotFound(what) => write!(f, "not found: {what}"),
            Self::Decode(what) => write!(f, "decode error: {what}"),
            Self::Encode(what) => write!(f, "encode error: {what}"),
        }
    }
}

impl std::error::Error for IoError {}

pub trait Codec {
    /// 探测文件格式。
    ///
    /// # Errors
    ///
    /// 文件不存在或格式无法识别时返回 [`IoError`]。
    fn probe(path: &Path) -> Result<ImageFormat, IoError>;

    /// 解码为帧。
    ///
    /// # Errors
    ///
    /// 文件不存在、格式不支持或数据损坏时返回 [`IoError`]。
    fn decode(path: &Path) -> Result<Frame, IoError>;

    /// 编码并写出。
    ///
    /// # Errors
    ///
    /// 格式不支持或写入失败时返回 [`IoError`]。
    fn encode(frame: &Frame, format: ImageFormat, out: &Path) -> Result<(), IoError>;
}
