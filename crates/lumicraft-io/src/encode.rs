//! V3-18 · 六格式成片编码的统一分派入口。
//!
//! 预览与出片共用这里：给定已按目标色与背景量化的像素与归一化规格，按格式选唯一的
//! 编码器。分派只发生在编码最后一步，不触碰成像配方（红线：不在格式分叉处改算法）。
//! 各格式能力由 [`crate::capability`] 表约束，调用方应在预检时已校验规格。

use crate::error::IoError;
#[cfg(not(target_os = "macos"))]
use crate::error::{IoErrorCode, Stage};
use crate::{EncodeFormat, EncodeSpec, Srgb8};

#[cfg(not(target_os = "macos"))]
fn unsupported(note: &'static str) -> IoError {
    IoError::with_note(Stage::Encode, IoErrorCode::UnsupportedFormat, note)
}

/// 用 8 位成片像素按规格编码为目标格式。
///
/// `pixels` 必须已按 `spec.color` 编码、`spec.background` 处理 alpha（P3 用
/// [`crate::to_display_p3_8`]），本函数只做容器编码与色彩标记。
///
/// # Errors
///
/// 格式在当前主机不可用、编码失败或规格不受支持。
#[must_use = "编码结果必须检查"]
pub fn encode_8bit(pixels: &Srgb8, spec: &EncodeSpec) -> Result<Vec<u8>, IoError> {
    match spec.format {
        EncodeFormat::Png => crate::encode_png_with(pixels, spec.color, spec.compression),
        EncodeFormat::Jpeg => crate::encode_jpeg_with(pixels, spec.color, spec.quality),
        EncodeFormat::Webp => crate::encode_webp(pixels, spec.color, spec.quality),
        EncodeFormat::Tiff => crate::encode_tiff_8(pixels, spec.color),
        #[cfg(target_os = "macos")]
        EncodeFormat::Heic => crate::bitmap_encode_apple::encode_with_quality(
            pixels,
            spec.color,
            true,
            Some(spec.quality),
        ),
        #[cfg(target_os = "macos")]
        EncodeFormat::Avif => crate::bitmap_encode_apple::encode_with_quality(
            pixels,
            spec.color,
            false,
            Some(spec.quality),
        ),
        #[cfg(not(target_os = "macos"))]
        EncodeFormat::Heic | EncodeFormat::Avif => {
            Err(unsupported("HEIC/AVIF 编码需要 macOS Image I/O"))
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::{Background, ColorDepth, OutputColor};

    fn pixels() -> Srgb8 {
        Srgb8 {
            width: 2,
            height: 2,
            rgba: vec![
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
            ],
            opaque: true,
        }
    }

    fn spec(format: EncodeFormat) -> EncodeSpec {
        EncodeSpec {
            format,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::LinearWhite,
            quality: 90,
            compression: 6,
        }
    }

    #[test]
    fn every_format_produces_nonempty_bytes() {
        for format in EncodeFormat::all() {
            let bytes = encode_8bit(&pixels(), &spec(format))
                .unwrap_or_else(|e| panic!("{format:?} 编码失败: {e}"));
            assert!(!bytes.is_empty(), "{format:?}");
        }
    }

    #[test]
    fn format_signatures_are_distinct() {
        let png = encode_8bit(&pixels(), &spec(EncodeFormat::Png)).unwrap();
        let jpg = encode_8bit(&pixels(), &spec(EncodeFormat::Jpeg)).unwrap();
        let webp = encode_8bit(&pixels(), &spec(EncodeFormat::Webp)).unwrap();
        assert_eq!(&png[1..4], b"PNG");
        assert_eq!(&jpg[0..2], &[0xFF, 0xD8]);
        assert_eq!(&webp[0..4], b"RIFF");
    }
}
