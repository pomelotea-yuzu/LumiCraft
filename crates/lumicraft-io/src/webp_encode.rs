//! V3-18 · WebP 成片编码（有损质量 + ICCP 色彩声明）。
//!
//! 系统 Image I/O 只读 WebP，故用许可兼容的 `webp` crate（MIT OR Apache-2.0，
//! 底层 libwebp 为 BSD-3-Clause，均可随离线应用分发）写入。该 crate 不写 ICCP，
//! 这里在 RIFF 容器里插入 `ICCP` 块并置位 VP8X 的 ICC 标志，使独立解码器能读回
//! 目标色彩配置（审阅 R1：WebP 未带 ICCP 只是在应用内"假定 sRGB"，不算完成验证）。
//!
//! 透明边缘用 webp crate 的 RGBA 路径（非预乘输入）保留；首轮仅开放 sRGB（能力表）。

use crate::OutputColor;
use crate::error::{IoError, IoErrorCode, Stage};
use crate::output::Srgb8;

fn encode_failed(note: &'static str) -> IoError {
    IoError::with_note(Stage::Encode, IoErrorCode::EncodeFailed, note)
}

/// 在编码后的 WebP RIFF 中插入 ICCP 块并更新 VP8X/RIFF 头。
///
/// # Errors
///
/// RIFF 结构异常或 VP8X 标志位无法定位时返回编码错误。
fn insert_iccp(mut webp: Vec<u8>, icc: &[u8], width: u32, height: u32) -> Result<Vec<u8>, IoError> {
    if webp.len() < 12 || &webp[0..4] != b"RIFF" || &webp[8..12] != b"WEBP" {
        return Err(encode_failed("不是有效的 WebP RIFF"));
    }
    // VP8X 是扩展格式头，其 data[0] 的 bit 5 表示存在 ICCP。
    let mut offset = 12usize;
    let mut vp8x_flags_at = None;
    let mut insert_at = None;
    while offset + 8 <= webp.len() {
        let kind = [
            webp[offset],
            webp[offset + 1],
            webp[offset + 2],
            webp[offset + 3],
        ];
        let size = u32::from_le_bytes([
            webp[offset + 4],
            webp[offset + 5],
            webp[offset + 6],
            webp[offset + 7],
        ]) as usize;
        let data_at = offset + 8;
        let end = data_at
            .checked_add(size)
            .ok_or_else(|| encode_failed("WebP 块长度溢出"))?;
        let padded_end = end
            .checked_add(size % 2)
            .ok_or_else(|| encode_failed("WebP 块对齐溢出"))?;
        if padded_end > webp.len() {
            return Err(encode_failed("WebP 块越界"));
        }
        if kind == *b"VP8X" {
            if size < 1 {
                return Err(encode_failed("VP8X 块过短"));
            }
            vp8x_flags_at = Some(data_at);
        }
        if kind == *b"ICCP" {
            // 编码器不应写 ICCP；已有则视为异常，不重复插入。
            return Err(encode_failed("WebP 已含 ICCP 块"));
        }
        // ICCP 放在第一个图像块（VP8 / VP8L / VP8X 之后）之前；VP8X 之后插入即可。
        if insert_at.is_none() && kind != *b"VP8X" {
            insert_at = Some(offset);
        }
        offset = padded_end;
    }
    // 决定 VP8X 标志位地址与 ICCP 插入点。不透明简单格式（VP8）没有 VP8X，
    // 需要构造一个 10 字节扩展头把容器升级为扩展格式，再置 ICC 位。
    let (flags_at, insert_point) = if let Some(at) = vp8x_flags_at {
        (
            at,
            insert_at.ok_or_else(|| encode_failed("WebP 缺少图像块"))?,
        )
    } else {
        // VP8X data = flags(1) + reserved(3) + canvasWidth-1(3) + canvasHeight-1(3)。
        let w = width
            .checked_sub(1)
            .ok_or_else(|| encode_failed("宽度非法"))?;
        let h = height
            .checked_sub(1)
            .ok_or_else(|| encode_failed("高度非法"))?;
        let mut vp8x = Vec::with_capacity(18);
        vp8x.extend_from_slice(b"VP8X");
        vp8x.extend_from_slice(&10u32.to_le_bytes());
        vp8x.push(0x00); // flags，随后统一置 ICC 位
        vp8x.extend_from_slice(&[0, 0, 0]); // reserved
        vp8x.extend_from_slice(&w.to_le_bytes()[..3]);
        vp8x.extend_from_slice(&h.to_le_bytes()[..3]);
        webp.splice(12..12, vp8x);
        // VP8X 块占 8 头 + 10 数据 = 18 字节；原图像块整体后移 18，
        // ICCP 仍插入图像块之前。flags data 起始 = 12 + 8。
        (
            20usize,
            insert_at.ok_or_else(|| encode_failed("WebP 缺少图像块"))? + 18,
        )
    };
    webp[flags_at] |= 0x20;

    let mut chunk = Vec::with_capacity(8 + icc.len() + icc.len() % 2);
    chunk.extend_from_slice(b"ICCP");
    let icc_len = u32::try_from(icc.len()).map_err(|_| encode_failed("ICCP 过长"))?;
    chunk.extend_from_slice(&icc_len.to_le_bytes());
    chunk.extend_from_slice(icc);
    if icc.len() % 2 == 1 {
        chunk.push(0);
    }
    webp.splice(insert_point..insert_point, chunk);
    let riff_size = u32::try_from(webp.len() - 8).map_err(|_| encode_failed("WebP 过大"))?;
    webp[4..8].copy_from_slice(&riff_size.to_le_bytes());
    Ok(webp)
}

/// 把 8 位 sRGB/P3 像素编码为带 ICCP 的 WebP（有损质量）。
///
/// `pixels.opaque` 决定 RGB 还是 RGBA（透明边缘保留）。质量为 0..=100 的画质取舍。
///
/// # Errors
///
/// 尺寸非法、质量越界、编码失败或 ICCP 插入失败。
pub fn encode_webp(pixels: &Srgb8, color: OutputColor, quality: u8) -> Result<Vec<u8>, IoError> {
    if pixels.width == 0 || pixels.height == 0 {
        return Err(encode_failed("输出尺寸为 0"));
    }
    if quality > 100 {
        return Err(encode_failed("质量越界"));
    }
    let layout = if pixels.opaque {
        webp::PixelLayout::Rgb
    } else {
        webp::PixelLayout::Rgba
    };
    let src = if pixels.opaque {
        pixels.rgb()
    } else {
        pixels.rgba.clone()
    };
    let encoded =
        webp::Encoder::new(&src, layout, pixels.width, pixels.height).encode(f32::from(quality));
    let bytes = encoded.to_vec();
    let icc = match color {
        OutputColor::Srgb => crate::icc::srgb_profile(),
        OutputColor::DisplayP3 => crate::icc::display_p3_profile(),
    };
    insert_iccp(bytes, &icc, pixels.width, pixels.height)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "测试像素来自有界小循环，必然落在 u8 内"
    )]

    use super::*;

    fn pixels(opaque: bool) -> Srgb8 {
        let mut rgba = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                rgba.extend_from_slice(&[
                    (x * 60) as u8,
                    (y * 60) as u8,
                    128,
                    if opaque { 255 } else { (x * 60) as u8 },
                ]);
            }
        }
        Srgb8 {
            width: 4,
            height: 4,
            rgba,
            opaque,
        }
    }

    fn has_chunk(bytes: &[u8], want: [u8; 4]) -> Option<usize> {
        let mut off = 12usize;
        while off + 8 <= bytes.len() {
            let kind = [bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]];
            let size = u32::from_le_bytes([
                bytes[off + 4],
                bytes[off + 5],
                bytes[off + 6],
                bytes[off + 7],
            ]) as usize;
            if kind == want {
                return Some(size);
            }
            off += 8 + size + size % 2;
        }
        None
    }

    #[test]
    fn webp_carries_iccp_and_riff_header_is_consistent() {
        for color in [OutputColor::Srgb, OutputColor::DisplayP3] {
            let bytes = encode_webp(&pixels(true), color, 80).unwrap();
            assert_eq!(&bytes[0..4], b"RIFF");
            assert_eq!(&bytes[8..12], b"WEBP");
            let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
            assert_eq!(riff_size + 8, bytes.len());
            let icc_size = has_chunk(&bytes, *b"ICCP").expect("ICCP 块");
            assert!(icc_size > 100, "ICCP 应是完整 profile: {icc_size}");
        }
    }

    #[test]
    fn alpha_pixels_keep_vp8x_and_iccp() {
        let bytes = encode_webp(&pixels(false), OutputColor::Srgb, 75).unwrap();
        assert!(has_chunk(&bytes, *b"VP8X").is_some(), "透明 WebP 用 VP8X");
        assert!(has_chunk(&bytes, *b"ICCP").is_some());
        // webp crate 独立解码应成功，尺寸正确。
        let decoded = webp::Decoder::new(&bytes).decode().expect("独立解码");
        assert_eq!((decoded.width(), decoded.height()), (4, 4));
    }

    #[test]
    fn invalid_quality_rejected() {
        assert!(encode_webp(&pixels(true), OutputColor::Srgb, 101).is_err());
    }
}
