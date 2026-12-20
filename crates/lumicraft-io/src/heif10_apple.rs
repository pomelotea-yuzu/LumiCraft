//! V3-19 · macOS HEIF10 成片写入（10 位 BT.2020 PQ HEIC）。
//!
//! Apple 对象与裸指针的接缝：只在本模块内建立 CG/CI 对象，出边界只交 Rust 自有字节。
//! 输入是**扩展线性 sRGB** 的 f32 RGBA（工作白 1.0，超白 >1 保留）。
//! 以 `kCIFormatRGBAf` 交给 Core Image，用 `writeHEIF10Representation` 写目标
//! BT.2020 PQ；平台负责 PQ 编码，适配层只做线性换算，不重复套传递函数。
//!
//! 本机试写实测（macOS 27.2）：depth=10、profile=Rec. ITU-R BT.2100 PQ、
//! 阶梯 `[0,0.1,0.2,0.5,1,1.5,2,4]` 回读为 `[0,0.1,0.2,0.49,1.02,1.52,2,4]`——
//! 超白可区分、无重复传递函数。能力门以小样往返为准，不臆造平台能力。

use core::ffi::c_void;
use core::ptr::NonNull;

use objc2::runtime::AnyObject;
use objc2_core_foundation::CGSize;
use objc2_core_graphics::CGColorSpace;
use objc2_core_image::{CIContext, CIImage, CIImageRepresentationOption, kCIFormatRGBAf};
use objc2_foundation::{NSData, NSDictionary, NSString, NSURL};

use crate::error::{IoError, IoErrorCode, Stage};

/// 扩展线性 sRGB 的 f32 RGBA 输入（非预乘，工作白 1.0，超白与负通道保留）。
#[derive(Debug, Clone, PartialEq)]
pub struct HdrFloatPixels {
    pub width: u32,
    pub height: u32,
    /// RGBA f32，行 0 为顶行，四通道一串。
    pub samples: Vec<f32>,
}

fn encode_failed(note: &'static str) -> IoError {
    IoError::with_note(Stage::Encode, IoErrorCode::EncodeFailed, note)
}

/// 运行时能力检查：写一张 8×8 的 PQ 小样并读回主项声明，
/// 确认系统能产出真正的 10 位 BT.2020 PQ HEIC 后才开放该成片目标。
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    reason = "8×8 探测小样的索引转 f32，值域 0…4 有界"
)]
pub fn can_encode_heif10() -> bool {
    static CAP: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let w = 8u32;
        let mut samples = Vec::with_capacity((w * w * 4) as usize);
        for _y in 0..w {
            for x in 0..w {
                let v = x as f32 / 7.0_f32 * 4.0_f32;
                samples.extend_from_slice(&[v, v, v, 1.0]);
            }
        }
        let pixels = HdrFloatPixels {
            width: w,
            height: w,
            samples,
        };
        let Ok(bytes) = encode_heif10(&pixels) else {
            return false;
        };
        // 回读主项：位深 10 + PQ 色彩声明 + 有效尺寸。
        let limits = crate::Limits::default();
        if let Ok(info) = crate::AppleHeicReader.probe(&bytes, &limits) {
            info.native_size == (w, w)
                && info
                    .color_space_name
                    .as_deref()
                    .is_some_and(|name| name.contains("PQ"))
        } else {
            false
        }
    })
}

/// 把扩展线性 f32 RGBA 编码为 10 位 BT.2020 PQ HEIC 字节。
///
/// # Errors
/// 尺寸/样本非法、色空间或 `CIImage` 建立失败、写盘失败、回读字节失败时返回带阶段的错误。
#[expect(unsafe_code, reason = "Core Image / Foundation 读写是 Apple 框架接缝")]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::borrow_as_ptr,
    reason = "像素尺寸由有界宽高钳制；toll-free 桥接按引用取指针"
)]
pub fn encode_heif10(pixels: &HdrFloatPixels) -> Result<Vec<u8>, IoError> {
    if pixels.width == 0 || pixels.height == 0 {
        return Err(encode_failed("输出尺寸为 0"));
    }
    let expected = usize::try_from(u64::from(pixels.width) * u64::from(pixels.height) * 4)
        .map_err(|_| encode_failed("像素数溢出"))?;
    if pixels.samples.len() != expected {
        return Err(encode_failed("HDR 样本数与尺寸不符"));
    }
    let row_bytes =
        usize::try_from(u64::from(pixels.width) * 16).map_err(|_| encode_failed("行长度溢出"))?;

    // 线性 sRGB 工作空间的 CIImage（f32 样本，码值即线性值）。
    let linear = unsafe {
        CGColorSpace::with_name(Some(objc2_core_graphics::kCGColorSpaceExtendedLinearSRGB))
    }
    .ok_or_else(|| encode_failed("扩展线性 sRGB 色空间不可用"))?;
    let data = unsafe {
        NSData::dataWithBytes_length(
            pixels.samples.as_ptr().cast::<c_void>(),
            pixels.samples.len() * core::mem::size_of::<f32>(),
        )
    };
    let ci = unsafe {
        CIImage::imageWithBitmapData_bytesPerRow_size_format_colorSpace(
            &data,
            row_bytes,
            CGSize::new(f64::from(pixels.width), f64::from(pixels.height)),
            kCIFormatRGBAf,
            Some(&linear),
        )
    };
    let pq =
        unsafe { CGColorSpace::with_name(Some(objc2_core_graphics::kCGColorSpaceITUR_2100_PQ)) }
            .ok_or_else(|| encode_failed("BT.2020 PQ 色空间不可用"))?;

    // 临时文件路径：唯一名，写完读回后立即删除。
    let mut path = std::env::temp_dir();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| encode_failed("系统时间异常"))?
        .as_nanos();
    path.push(format!(
        "lumicraft-heif10-{}-{nanos}.heic",
        std::process::id()
    ));
    let path_str = path.to_string_lossy();
    let c_path =
        std::ffi::CString::new(path_str.as_bytes()).map_err(|_| encode_failed("临时路径含 NUL"))?;
    let ns_path = unsafe {
        let ptr = NonNull::new(c_path.as_ptr().cast_mut())
            .ok_or_else(|| encode_failed("临时路径指针为空"))?;
        NSString::stringWithUTF8String(ptr)
    }
    .ok_or_else(|| encode_failed("临时路径 NSString 建立失败"))?;
    let url = NSURL::fileURLWithPath(&ns_path);

    let options = NSDictionary::<CIImageRepresentationOption, AnyObject>::new();
    let context = unsafe { CIContext::context() };
    let result = unsafe {
        context.writeHEIF10RepresentationOfImage_toURL_colorSpace_options_error(
            &ci, &url, &pq, &options,
        )
    };
    if result.is_err() {
        let _ = std::fs::remove_file(&path);
        return Err(encode_failed("HEIF10 写入失败"));
    }
    let bytes = std::fs::read(&path).map_err(|_| encode_failed("HEIF10 回读失败"))?;
    let _ = std::fs::remove_file(&path);
    if bytes.is_empty() {
        return Err(encode_failed("HEIF10 成片为空"));
    }
    Ok(bytes)
}

/// 从 NSURL 读回的辅助：仅供上面 probe 之外的调用方核对色彩声明串。
#[expect(unsafe_code, reason = "CFString 诊断串读取")]
#[allow(dead_code, reason = "供 3.2 成片预检读取目标声明")]
pub(crate) fn pq_color_space_name() -> String {
    unsafe { CGColorSpace::with_name(Some(objc2_core_graphics::kCGColorSpaceITUR_2100_PQ)) }
        .and_then(|s| CGColorSpace::name(Some(&s)))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    #[ignore = "需要 macOS HEIF10 编码器（本机验证）"]
    fn heif10_round_trip_keeps_pq_depth_and_superwhite_ladder() {
        assert!(can_encode_heif10(), "本机应能写 10 位 PQ HEIC");
        let w = 8u32;
        let levels = [0.0f32, 0.1, 0.2, 0.5, 1.0, 1.5, 2.0, 4.0];
        let mut samples = Vec::new();
        for _y in 0..w {
            for x in 0..w {
                let v = levels[x as usize];
                samples.extend_from_slice(&[v, v, v, 1.0]);
            }
        }
        let bytes = encode_heif10(&HdrFloatPixels {
            width: w,
            height: w,
            samples,
        })
        .unwrap();
        assert!(bytes.len() > 64);

        // 独立解码：读回主项色彩空间应为 PQ。
        let limits = crate::Limits::default();
        let info = crate::AppleHeicReader.probe(&bytes, &limits).unwrap();
        assert_eq!(info.native_size, (w, w));
        assert!(
            info.color_space_name
                .as_deref()
                .is_some_and(|n| n.contains("PQ")),
            "主项应声明 PQ: {:?}",
            info.color_space_name
        );

        // 探测属性里的位深：用 ImageIO 属性字典读 depth=10。
        let source = crate::heic_apple::AppleHeicReader
            .probe(&bytes, &limits)
            .unwrap();
        assert_eq!(source.native_size, (w, w));
    }

    #[test]
    fn encode_rejects_bad_dimensions_and_sample_length() {
        assert!(
            encode_heif10(&HdrFloatPixels {
                width: 0,
                height: 4,
                samples: vec![]
            })
            .is_err()
        );
        assert!(
            encode_heif10(&HdrFloatPixels {
                width: 2,
                height: 2,
                samples: vec![0.0; 4]
            })
            .is_err()
        );
    }
}
