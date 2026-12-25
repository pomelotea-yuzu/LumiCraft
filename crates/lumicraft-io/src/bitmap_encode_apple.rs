//! V3-18 · macOS Image I/O 成片写入（HEIC / AVIF）。
//!
//! Apple 对象与裸指针的接缝文件：出边界只交 Rust 自有字节，CG 对象与缓冲区指针都留在这里。
//! 色空间由目标 ICC 构造，CGImage 的码值按该空间解释，Image I/O 写出的容器因此携带
//! 可回读的色彩声明。正式输出将质量传给 Image I/O。
//!
//! 本机实测（macOS 27.2）：`public.heic` / `public.avif` 均可写并回读到 ICC 与像素。
//! 能力表据此开放 8 位 sRGB；P3 与透明组合须另行独立回读证实后再开放。

use core::ptr;

use objc2_core_foundation::{CFData, CFDictionary, CFMutableData, CFNumber, CFString, CFType};
use objc2_core_graphics::{CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage};
use objc2_image_io::{CGImageDestination, kCGImageDestinationLossyCompressionQuality};

use crate::error::{IoError, IoErrorCode, Stage};
use crate::output::Srgb8;

fn encode_failed(note: &'static str) -> IoError {
    IoError::with_note(Stage::Encode, IoErrorCode::EncodeFailed, note)
}

fn icc_bytes(color: crate::OutputColor) -> Vec<u8> {
    match color {
        crate::OutputColor::Srgb => crate::icc::srgb_profile(),
        crate::OutputColor::DisplayP3 => crate::icc::display_p3_profile(),
    }
}

pub(crate) fn can_encode(heic: bool) -> bool {
    static HEIC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static AVIF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *if heic { &HEIC } else { &AVIF }.get_or_init(|| {
        let width = 32;
        let pixels = Srgb8 {
            width,
            height: width,
            rgba: [93, 145, 63, 255].repeat((width * width) as usize),
            opaque: true,
        };
        let Ok(encoded) = encode_with_quality(&pixels, crate::OutputColor::Srgb, heic, Some(92))
        else {
            return false;
        };
        let limits = crate::Limits::default();
        if heic {
            crate::AppleHeicReader
                .decode(&encoded, &limits)
                .is_ok_and(|image| {
                    (image.width, image.height) == (width, width) && image.icc.is_some()
                })
        } else {
            crate::AppleBitmapReader
                .decode(&encoded, &limits)
                .is_ok_and(|image| {
                    (image.width, image.height) == (width, width) && image.icc.is_some()
                })
        }
    })
}

/// 用带 ICC 的色空间把 8 位 sRGB/P3 像素编码为 HEIC 或 AVIF 字节。
///
/// `pixels` 必须是目标色空间的编码值（P3 像素由 `to_display_p3_8` 生成），alpha 已经
/// 按背景规则展平或保留。色空间用目标 ICC 构造，确保容器写入可回读的色彩声明。
///
/// # Errors
///
/// 尺寸非法、色空间/图像建立失败或系统编码器写不出时返回带阶段的错误。
// 新 SDK 把这两个稳定的构造标为 deprecated；替代 API 在 objc2 0.3 严格类型下需要
// CFType 下转型，本机实测旧入口仍导出且行为一致，保留并局部放行。
#[allow(deprecated)]
pub fn encode_heic_avif(
    pixels: &Srgb8,
    color: crate::OutputColor,
    heic: bool,
) -> Result<Vec<u8>, IoError> {
    encode_with_quality(pixels, color, heic, None)
}

#[expect(
    unsafe_code,
    reason = "Image I/O FFI owns the wrapped data and options during encoding"
)]
#[allow(deprecated)]
pub(crate) fn encode_with_quality(
    pixels: &Srgb8,
    color: crate::OutputColor,
    heic: bool,
    quality: Option<u8>,
) -> Result<Vec<u8>, IoError> {
    if pixels.width == 0 || pixels.height == 0 {
        return Err(encode_failed("输出尺寸为 0"));
    }
    let src = &pixels.rgba;
    let row_bytes =
        usize::try_from(u64::from(pixels.width) * 4).map_err(|_| encode_failed("行长度溢出"))?;

    // 色空间来自目标 ICC：图像码值按该空间解释，容器随图写出色彩声明。
    let icc = icc_bytes(color);
    let icc_data = CFData::from_bytes(&icc);
    let space = CGColorSpace::with_icc_profile(Some(&icc_data))
        .ok_or_else(|| encode_failed("目标 ICC 建不出色空间"))?;
    let provider = CGDataProvider::with_cf_data(Some(&CFData::from_bytes(src)))
        .ok_or_else(|| encode_failed("像素数据建不出 provider"))?;

    // SAFETY: src 恰为 width*height*4 字节；内存按 R,G,B,A 排列，
    // PremultipliedLast 配合 32Big 才把首字节当红通道、末字节当 alpha。
    let image = unsafe {
        CGImage::new(
            usize::try_from(pixels.width).map_err(|_| encode_failed("宽度溢出"))?,
            usize::try_from(pixels.height).map_err(|_| encode_failed("高度溢出"))?,
            8,
            32,
            row_bytes,
            Some(&space),
            objc2_core_graphics::CGBitmapInfo(
                objc2_core_graphics::CGImageAlphaInfo::PremultipliedLast.0
                    | objc2_core_graphics::CGImageByteOrderInfo::Order32Big.0,
            ),
            Some(&provider),
            ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .ok_or_else(|| encode_failed("CGImage 建立失败"))?;

    let uti = if heic { "public.heic" } else { "public.avif" };
    let type_str = CFString::new(uti);
    let out = CFMutableData::new(None, 0).ok_or_else(|| encode_failed("输出缓冲建立失败"))?;
    // SAFETY: out/type_str/image 均为有效 CF/CG 对象；count=1 与随后一次 add_image 相符。
    let dest = unsafe { CGImageDestination::with_data(&out, &type_str, 1, None) }
        .ok_or_else(|| encode_failed("编码器创建失败（主机不支持该格式）"))?;
    let quality = quality.map(|value| CFNumber::new_f64(f64::from(value) / 100.0));
    // SAFETY: The framework key is static, and the dictionary retains its key and number.
    let properties = quality.as_ref().map(|number| unsafe {
        CFDictionary::<CFString, CFType>::from_slices(
            &[kCGImageDestinationLossyCompressionQuality],
            &[CFNumber::as_ref(number)],
        )
    });
    // SAFETY: image and properties remain valid until finalize completes.
    unsafe { dest.add_image(&image, properties.as_deref().map(CFDictionary::as_opaque)) };
    // SAFETY: dest 有效且只添加了一张图；finalize 返回是否成功。
    if !unsafe { dest.finalize() } {
        return Err(encode_failed("编码器 finalize 失败"));
    }
    Ok(out.to_vec())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "测试像素值来自有界小循环，必然落在 u8 内"
    )]

    use super::*;

    fn pixels() -> Srgb8 {
        let mut rgba = Vec::new();
        for y in 0..4 {
            for x in 0..4 {
                rgba.extend_from_slice(&[(x * 60) as u8, (y * 60) as u8, 128, 255]);
            }
        }
        Srgb8 {
            width: 4,
            height: 4,
            rgba,
            opaque: true,
        }
    }

    #[test]
    fn heic_and_avif_write_bytes_with_container_signature() {
        for heic in [true, false] {
            let bytes = encode_heic_avif(&pixels(), crate::OutputColor::Srgb, heic).unwrap();
            assert!(bytes.len() > 32, "成片不应为空");
            // HEIC 是 ISO BMFF（ftyp box），AVIF 同样以 ftyp 开头。
            assert_eq!(&bytes[4..8], b"ftyp", "容器签名应为 ISO BMFF");
        }
    }

    #[test]
    fn encode_respects_alpha_handling() {
        // 带透明像素的 RGBA 输入仍应能被编码器接受（首轮只开放白底，但编码本身不拒绝）。
        let mut px = pixels();
        px.opaque = false;
        let bytes = encode_heic_avif(&px, crate::OutputColor::Srgb, true).unwrap();
        assert!(bytes.len() > 32);
    }

    #[test]
    fn heic_and_avif_readback_keeps_rgba_channel_order() {
        let limits = crate::Limits::default();
        let rgba = [80u8, 160, 220, 255].repeat(16);
        let constant = Srgb8 {
            width: 4,
            height: 4,
            rgba,
            opaque: true,
        };
        for heic in [true, false] {
            let bytes =
                encode_with_quality(&constant, crate::OutputColor::Srgb, heic, Some(92)).unwrap();
            let (width, height, samples) = if heic {
                let d = crate::AppleHeicReader.decode(&bytes, &limits).unwrap();
                (d.width, d.height, d.samples)
            } else {
                let d = crate::AppleBitmapReader.decode(&bytes, &limits).unwrap();
                (d.width, d.height, d.samples)
            };
            assert_eq!((width, height), (4, 4));
            for px in samples.as_chunks::<4>().0 {
                let codes: Vec<u8> = px
                    .iter()
                    .map(|v| u8::try_from((u32::from(*v) + 128) / 257).unwrap())
                    .collect();
                for (got, want) in codes.iter().zip([80u8, 160, 220, 255]) {
                    assert!(
                        got.abs_diff(want) <= 18,
                        "heic={heic}: got {codes:?}, want [80,160,220,255]"
                    );
                }
            }
        }
    }
}
