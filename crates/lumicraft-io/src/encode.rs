//! V3-18 · 六格式成片编码的统一分派入口。
//!
//! 预览与出片共用这里：给定已按目标色与背景量化的像素与归一化规格，按格式选唯一的
//! 编码器。分派只发生在编码最后一步，不触碰成像配方（红线：不在格式分叉处改算法）。
//! 各格式能力由 [`crate::capability`] 表约束，调用方应在预检时已校验规格。

use crate::error::IoError;
use crate::error::{IoErrorCode, Stage};
use crate::{EncodeFormat, EncodeSpec, Srgb8};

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
        // V3-19：HEIF10 需要扩展线性浮点像素，不能从 8-bit 缓冲编码；
        // 走 [`encode_hdr`] 从工作图直接编码。
        EncodeFormat::Heif10 => Err(unsupported("HDR HEIF10 需从工作图编码（encode_hdr）")),
    }
}

/// V3-19：从扩展线性工作图编码 HDR 成片（首轮 BT.2020 PQ HEIC）。
///
/// 只有 [`EncodeFormat::Heif10`] 走这里；SDR 格式仍走 [`encode_8bit`] 逐字节不变。
/// 工作白以上的亮度与负通道原样交给平台做 PQ 映射，不先量化到 8 位。
///
/// # Errors
/// 非 HDR 格式、当前主机不支持 HEIF10 或编码失败时返回带阶段的错误。
#[must_use = "编码结果必须检查"]
pub fn encode_hdr(
    working: &lumicraft_core::WorkingImage,
    spec: &EncodeSpec,
) -> Result<Vec<u8>, IoError> {
    if !spec.format.is_hdr() {
        return Err(unsupported("encode_hdr 只接 HDR 目标"));
    }
    match spec.format {
        EncodeFormat::Heif10 => {
            #[cfg(target_os = "macos")]
            {
                let pixels = crate::HdrFloatPixels {
                    width: working.width(),
                    height: working.height(),
                    // 工作图 stride 可能大于 width*4；逐行取有效样本成紧凑缓冲。
                    samples: compact_rgba(working),
                };
                crate::encode_heif10(&pixels)
            }
            #[cfg(not(target_os = "macos"))]
            {
                Err(unsupported("HDR HEIF10 编码需要 macOS Core Image"))
            }
        }
        _ => Err(unsupported("未知 HDR 目标")),
    }
}

/// 把带 stride 的工作图压成紧凑 RGBA（每行只取 width*4 个有效样本）。
fn compact_rgba(working: &lumicraft_core::WorkingImage) -> Vec<f32> {
    let width = working.width() as usize;
    let stride = working.stride();
    let data = working.as_slice();
    let mut out = Vec::with_capacity(width * 4 * working.height() as usize);
    for y in 0..working.height() as usize {
        let row = &data[y * stride..y * stride + width * 4];
        for pixel in row.as_chunks::<4>().0 {
            let alpha = pixel[3].clamp(0.0, 1.0);
            let white = 1.0 - alpha;
            out.extend([
                pixel[0] * alpha + white,
                pixel[1] * alpha + white,
                pixel[2] * alpha + white,
                1.0,
            ]);
        }
    }
    out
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
            // V3-19：HDR 目标从工作图走 encode_hdr，不走 8-bit 分派（见 v319_hdr_encode_tests）。
            if format.is_hdr() {
                continue;
            }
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

#[cfg(all(test, target_os = "macos"))]
mod v319_hdr_encode_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{Background, ColorDepth, OutputColor};
    use lumicraft_core::WorkingImage;

    #[test]
    fn encode_hdr_rejects_sdr_formats() {
        let img = WorkingImage::zeros(4, 4).unwrap();
        let spec = EncodeSpec {
            format: EncodeFormat::Png,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::LinearWhite,
            quality: 90,
            compression: 0,
        };
        assert!(encode_hdr(&img, &spec).is_err());
    }

    #[test]
    #[ignore = "需要 macOS HEIF10 编码器"]
    fn encode_hdr_from_working_image_keeps_superwhite() {
        if !crate::can_encode_heif10() {
            return;
        }
        let mut img = WorkingImage::zeros(8, 1).unwrap();
        let levels = [0.0f32, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 0.25];
        for (x, &v) in levels.iter().enumerate() {
            img.set_pixel(u32::try_from(x).unwrap(), 0, [v, v, v, 1.0]);
        }
        let spec = EncodeSpec {
            format: EncodeFormat::Heif10,
            depth: ColorDepth::Eight,
            color: OutputColor::Srgb,
            background: Background::LinearWhite,
            quality: 90,
            compression: 0,
        };
        let bytes = encode_hdr(&img, &spec).unwrap();
        assert!(bytes.len() > 64);
        let info = crate::AppleHeicReader
            .probe(&bytes, &crate::Limits::default())
            .unwrap();
        assert_eq!(info.native_size, (8, 1));
        assert!(
            info.color_space_name
                .as_deref()
                .is_some_and(|n| n.contains("PQ"))
        );
    }
}
