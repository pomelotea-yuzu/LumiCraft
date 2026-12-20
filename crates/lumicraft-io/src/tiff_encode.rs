//! V3-18 · 单页 TIFF 成片编码。
//!
//! 无压缩、分条、chunky 排布的无符号 RGB(A)：8/16 位，sRGB 或 Display P3 ICC。
//! 位深与通道数由调用方提供的已量化缓冲决定，像素量化在 `output` 层完成，与
//! 8 位 PNG/JPEG 共用同一量化口径（红线：预览与出片同源）。
//!
//! 写出后必须由 [crate::decode] 的 `inspect_tiff` / `striped_rgb16_tiff` 重开，
//! 并由独立解码器核对位深、透明边缘与 ICC——应用内重开与独立验真两条路径都要过。

use std::io::Cursor;

use tiff::encoder::{TiffEncoder, colortype};
use tiff::tags::{ExtraSamples, Tag};

use crate::output::{Rgba16, Srgb8};
use crate::{
    ColorDepth, EncodeFormat, IoError, IoErrorCode, OutputColor, Stage, display_p3_profile,
};

fn encode_failed(note: &'static str) -> IoError {
    IoError::with_note(Stage::Encode, IoErrorCode::EncodeFailed, note)
}

/// 目标色的 ICC profile 字节。sRGB 与 P3 都是自撰公开标准常量，可随包分发。
fn icc_for(color: OutputColor, depth: ColorDepth) -> Vec<u8> {
    let _ = depth;
    match color {
        OutputColor::Srgb => crate::icc::srgb_profile(),
        OutputColor::DisplayP3 => display_p3_profile(),
    }
}

/// 编码 8 位 TIFF。`Srgb8` 的 `opaque` 决定 RGB 还是 RGBA。
///
/// # Errors
///
/// 尺寸非法、缓冲长度不符或编码器失败。
pub fn encode_tiff_8(pixels: &Srgb8, color: OutputColor) -> Result<Vec<u8>, IoError> {
    if pixels.width == 0 || pixels.height == 0 {
        return Err(encode_failed("输出尺寸为 0"));
    }
    let src = if pixels.opaque {
        pixels.rgb()
    } else {
        pixels.rgba.clone()
    };
    let mut cursor = Cursor::new(Vec::new());
    let icc = icc_for(color, ColorDepth::Eight);
    {
        let mut encoder =
            TiffEncoder::new(&mut cursor).map_err(|_| encode_failed("TIFF 编码器创建失败"))?;
        if pixels.opaque {
            let mut image = encoder
                .new_image::<colortype::RGB8>(pixels.width, pixels.height)
                .map_err(|_| encode_failed("TIFF RGB 图像创建失败"))?;
            image
                .encoder()
                .write_tag(Tag::IccProfile, icc.as_slice())
                .map_err(|_| encode_failed("TIFF ICC 标签写入失败"))?;
            image
                .write_data(&src)
                .map_err(|_| encode_failed("TIFF RGB 数据写入失败"))?;
        } else {
            // RGB8 基色 + 一个 UnassociatedAlpha 额外样本 = 4 通道 RGBA，并写出
            // ExtraSamples 标签供独立解码器识别透明通道。直接选 RGBA8 不会写该标签。
            let mut image = encoder
                .new_image::<colortype::RGB8>(pixels.width, pixels.height)
                .map_err(|_| encode_failed("TIFF RGBA 图像创建失败"))?;
            image
                .encoder()
                .write_tag(Tag::IccProfile, icc.as_slice())
                .map_err(|_| encode_failed("TIFF ICC 标签写入失败"))?;
            image
                .extra_samples(&[ExtraSamples::UnassociatedAlpha])
                .map_err(|_| encode_failed("TIFF ExtraSamples 标签写入失败"))?;
            image
                .write_data(&src)
                .map_err(|_| encode_failed("TIFF RGBA 数据写入失败"))?;
        }
    }
    let bytes = cursor.into_inner();
    if bytes.len() < 8 {
        return Err(encode_failed("TIFF 输出过短"));
    }
    Ok(bytes)
}

/// 编码 16 位 TIFF。`Rgba16` 的 `opaque` 决定 RGB 还是 RGBA。
///
/// # Errors
///
/// 尺寸非法、缓冲长度不符或编码器失败。
pub fn encode_tiff_16(pixels: &Rgba16, color: OutputColor) -> Result<Vec<u8>, IoError> {
    if pixels.width == 0 || pixels.height == 0 {
        return Err(encode_failed("输出尺寸为 0"));
    }
    let icc = icc_for(color, ColorDepth::Sixteen);
    let expected = usize::try_from(u64::from(pixels.width) * u64::from(pixels.height) * 4)
        .map_err(|_| encode_failed("缓冲长度溢出"))?;
    if pixels.rgba.len() != expected {
        return Err(encode_failed("RGBA16 缓冲与尺寸不符"));
    }
    // tiff crate 按原生字节序写 u16；小端机器写出小端 TIFF，解码器按头字节序读回。
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut encoder =
            TiffEncoder::new(&mut cursor).map_err(|_| encode_failed("TIFF 编码器创建失败"))?;
        if pixels.opaque {
            let rgb: Vec<u16> = pixels
                .rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|px| [px[0], px[1], px[2]])
                .collect();
            let mut image = encoder
                .new_image::<colortype::RGB16>(pixels.width, pixels.height)
                .map_err(|_| encode_failed("TIFF RGB16 图像创建失败"))?;
            image
                .encoder()
                .write_tag(Tag::IccProfile, icc.as_slice())
                .map_err(|_| encode_failed("TIFF ICC 标签写入失败"))?;
            image
                .write_data(&rgb)
                .map_err(|_| encode_failed("TIFF RGB16 数据写入失败"))?;
        } else {
            // 同 8 位：RGB16 基色 + 一个非预乘 alpha 额外样本，写出 ExtraSamples 标签。
            let mut image = encoder
                .new_image::<colortype::RGB16>(pixels.width, pixels.height)
                .map_err(|_| encode_failed("TIFF RGBA16 图像创建失败"))?;
            image
                .encoder()
                .write_tag(Tag::IccProfile, icc.as_slice())
                .map_err(|_| encode_failed("TIFF ICC 标签写入失败"))?;
            image
                .extra_samples(&[ExtraSamples::UnassociatedAlpha])
                .map_err(|_| encode_failed("TIFF ExtraSamples 标签写入失败"))?;
            image
                .write_data(&pixels.rgba)
                .map_err(|_| encode_failed("TIFF RGBA16 数据写入失败"))?;
        }
    }
    let bytes = cursor.into_inner();
    if bytes.len() < 8 {
        return Err(encode_failed("TIFF 输出过短"));
    }
    Ok(bytes)
}

/// 本模块只服务 TIFF 格式；供上层按格式分派时核对，避免静默换格式。
#[must_use]
pub const fn format() -> EncodeFormat {
    EncodeFormat::Tiff
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn srgb8(opaque: bool) -> Srgb8 {
        let rgba = vec![
            255, 0, 0, 255, // 红
            0, 255, 0, 255, // 绿
            0, 0, 255, 128, // 半透明蓝
            255, 255, 255, 255, // 白
        ];
        Srgb8 {
            width: 2,
            height: 2,
            rgba,
            opaque,
        }
    }

    #[test]
    fn tiff8_has_header_and_roundtrips_through_tiff_decoder() {
        use tiff::decoder::{Decoder, DecodingResult};
        for opaque in [true, false] {
            let bytes = encode_tiff_8(&srgb8(opaque), OutputColor::Srgb).unwrap();
            assert_eq!(
                &bytes[0..2],
                if cfg!(target_endian = "little") {
                    b"II"
                } else {
                    b"MM"
                }
            );
            let mut decoder = Decoder::new(Cursor::new(bytes)).unwrap();
            assert_eq!(decoder.dimensions().unwrap(), (2, 2));
            let img = decoder.read_image().unwrap();
            match (opaque, img) {
                (true, DecodingResult::U8(v)) => {
                    assert_eq!(v, vec![255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
                }
                (false, DecodingResult::U8(v)) => {
                    assert_eq!(v.len(), 16);
                    // 第 3 个像素是半透明蓝，alpha 必须逐字节保留（非预乘）。
                    assert_eq!(&v[8..12], &[0, 0, 255, 128]);
                }
                _ => panic!("意外的位深或通道数"),
            }
        }
    }

    #[test]
    fn tiff16_roundtrips_exact_samples() {
        use tiff::decoder::{Decoder, DecodingResult};
        let mut px = Rgba16 {
            width: 2,
            height: 1,
            rgba: vec![65535, 0, 0, 65535, 0, 65535, 0, 32768],
            opaque: false,
        };
        let bytes = encode_tiff_16(&px, OutputColor::Srgb).unwrap();
        let mut decoder = Decoder::new(Cursor::new(bytes)).unwrap();
        let DecodingResult::U16(v) = decoder.read_image().unwrap() else {
            panic!("16 位样本");
        };
        assert_eq!(v, px.rgba);
        px.opaque = true;
        let bytes = encode_tiff_16(&px, OutputColor::DisplayP3).unwrap();
        let mut decoder = Decoder::new(Cursor::new(bytes)).unwrap();
        let DecodingResult::U16(v) = decoder.read_image().unwrap() else {
            panic!("16 位样本");
        };
        assert_eq!(v, vec![65535, 0, 0, 0, 65535, 0]);
    }

    #[test]
    fn p3_and_srgb_embed_different_icc() {
        let s = encode_tiff_8(&srgb8(true), OutputColor::Srgb).unwrap();
        let p = encode_tiff_8(&srgb8(true), OutputColor::DisplayP3).unwrap();
        assert_ne!(s, p, "两种目标色的 ICC 标签必须不同");
    }

    #[test]
    fn zero_dimension_rejected() {
        let px = Srgb8 {
            width: 0,
            height: 0,
            rgba: Vec::new(),
            opaque: true,
        };
        assert!(encode_tiff_8(&px, OutputColor::Srgb).is_err());
    }
}
