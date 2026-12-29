//! macOS HEIC 静态主项读片适配器（C25 T03／D2）。
//!
//! Apple 对象与裸指针的接缝文件之一（与 `raw/apple.rs` 同等约束）：出边界只交
//! Rust 自有的结论与样本，`CGImageSource`／`CGImage`／`CGContext` 与缓冲区指针
//! 都留在这里。
//!
//! 实测约束（T01 登记 + 适配层验证）：
//! 1. 主项必须用 `CGImageSourceGetPrimaryImageIndex` 定位，并用**同一索引**取属性
//!    与解码；不以索引 0、辅助项或视频帧兜底；
//! 2. 方向是**属性声明**：`kCGImagePropertyOrientation` 只报告不应用；像素由
//!    规范化层按既有"至多一次"语义转向（`AppliedBy::Pending`）；
//! 3. 色彩转换由本仓库的 ICC 机制完成：位图上下文用**图像自身的色彩空间**建立，
//!    码值与存储样本一一对应，随后按 ICC 转扩展线性 sRGB——不重贴 sRGB 标签；
//! 4. 元数据探测用**有界小图**取色彩空间（不构造全像素缓冲）；正式解码才做全尺寸。

use core::ffi::c_void;
use core::ptr::NonNull;

use objc2::ClassType;
use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{
    CFData, CFMutableDictionary, CFNumber, CFNumberType, CFRetained, CFString, CGPoint, CGRect,
    CGSize,
};
use objc2_core_graphics::{
    CGColorSpace, CGColorSpaceModel, CGContext, CGImage, CGImageAlphaInfo, CGImageByteOrderInfo,
    CGImageComponentInfo,
};
use objc2_core_image::{CIContext, CIImage, kCIFormatRGBAf, kCIImageExpandToHDR};
use objc2_foundation::NSData;
use objc2_image_io::{
    CGImageSource, kCGImageAuxiliaryDataTypeHDRGainMap, kCGImageAuxiliaryDataTypeISOGainMap,
    kCGImagePropertyDepth, kCGImagePropertyOrientation, kCGImagePropertyPixelHeight,
    kCGImagePropertyPixelWidth, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
    kCGImageSourceTypeIdentifierHint,
};

use crate::decode::Limits;
use crate::error::{IoError, IoErrorCode, Stage};

/// 元数据探测用的有界小图边长：只需拿到色彩空间，不需要像素内容。
const PROBE_THUMBNAIL_PIXELS: i32 = 32;

/// 主项探测结论（属性与色彩空间均取自同一主项索引）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeicProbeInfo {
    pub primary_index: usize,
    /// 未应用方向的存储尺寸。
    pub native_size: (u32, u32),
    pub orientation: Option<u16>,
    pub depth: Option<i64>,
    /// 主项色彩空间的 ICC 字节；`None` ＝ 平台没有给出可核实的 ICC。
    pub icc: Option<Vec<u8>>,
    /// V3-19：主项色彩空间名称（诊断串，如 `kCGColorSpaceDisplayP3`）。
    pub color_space_name: Option<String>,
    /// V3-19：Apple HDR 增益图辅助项是否存在。
    pub has_apple_gain_map: bool,
    /// V3-19：ISO 增益图辅助项是否存在。
    pub has_iso_gain_map: bool,
}

/// 主项解码结论：样本是**源色彩空间码值**，转换由规范化层完成。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeicDecodeOutput {
    pub width: u32,
    pub height: u32,
    /// RGBA16，通道序 R-G-B-A，字节序已转为主机序。
    pub samples: Vec<u16>,
    /// 主项色彩空间的 ICC 字节（与探测时同一来源）。
    pub icc: Option<Vec<u8>>,
}

/// V3-19：HDR 展开后的浮点主图结论。样本是**扩展线性 sRGB** 的非预乘 f32 RGBA，
/// 允许 `>1`（超白）与负通道（广色域转换副产物），alpha 独立。
#[derive(Debug, Clone, PartialEq)]
pub struct HdrFloatOutput {
    pub width: u32,
    pub height: u32,
    /// RGBA f32，行 0 为顶行，四通道一串。
    pub samples: Vec<f32>,
}

/// V3-05/1.3：通用静态位图探测结论（WebP/AVIF 复用 Apple 图像适配层）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitmapProbeInfo {
    pub native_size: (u32, u32),
    pub orientation: Option<u16>,
    /// 色彩空间 ICC 字节；`None` 表示平台只给出通用色彩空间（如无声明 WebP）。
    pub icc: Option<Vec<u8>>,
}

/// V3-05/1.3：通用静态位图解码结论。样本为**源色彩空间码值**、预乘 alpha。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitmapDecodeOutput {
    pub width: u32,
    pub height: u32,
    pub samples: Vec<u16>,
    pub icc: Option<Vec<u8>>,
}

/// 平台读片器。无状态：每次调用独立建源。
#[derive(Debug, Clone, Copy, Default)]
pub struct AppleHeicReader;

pub(crate) fn macos_at_least(major: isize) -> bool {
    use objc2_foundation::{NSOperatingSystemVersion, NSProcessInfo};
    NSProcessInfo::processInfo().isOperatingSystemAtLeastVersion(NSOperatingSystemVersion {
        majorVersion: major,
        minorVersion: 0,
        patchVersion: 0,
    })
}

pub(crate) fn hdr_context() -> Result<objc2::rc::Retained<CIContext>, IoError> {
    #[expect(
        unsafe_code,
        reason = "Apple can return nil from this factory without a graphics session"
    )]
    let context: Option<objc2::rc::Retained<CIContext>> =
        unsafe { msg_send![CIContext::class(), context] };
    context.ok_or_else(|| corrupt("Core Image 图形上下文不可用"))
}

impl AppleHeicReader {
    /// 只读属性探测：不构造全像素缓冲。
    ///
    /// # Errors
    ///
    /// 源建立失败、主项越界、属性缺失或色彩空间不可核时报对应错误。
    #[expect(unsafe_code, reason = "CGImageSource 属性读取是 Apple 框架接缝")]
    // SAFETY: 每个调用都只消费刚建立的有效 CF 对象；值指针仅按 CFNumber 读取。
    pub fn probe(&self, bytes: &[u8], _limits: &Limits) -> Result<HeicProbeInfo, IoError> {
        let source = open_source(bytes)?;
        let count = unsafe { source.count() };
        if count == 0 {
            return Err(corrupt("ImageIO 未识别出任何图像项"));
        }
        let primary = unsafe { source.primary_image_index() };
        if primary >= count {
            return Err(corrupt("主项索引越界"));
        }
        let dims = read_dims(&source, primary)?;
        let orientation = read_orientation(&source, primary)?;
        let icc = read_icc_via_bounded_thumbnail(&source, primary)?;
        // V3-19：只读属性判定增益图与主项色彩声明，不构造全像素缓冲。
        let color_space_name = read_color_space_name(&source, primary);
        let has_apple_gain_map = has_auxiliary(&source, primary, unsafe {
            kCGImageAuxiliaryDataTypeHDRGainMap
        });
        let has_iso_gain_map = macos_at_least(15)
            && has_auxiliary(&source, primary, unsafe {
                kCGImageAuxiliaryDataTypeISOGainMap
            });
        let depth = unsafe { source.properties_at_index(primary, None) }
            .and_then(|properties| dict_number(&properties, unsafe { kCGImagePropertyDepth }));
        Ok(HeicProbeInfo {
            primary_index: primary,
            native_size: dims,
            orientation,
            depth,
            icc,
            color_space_name,
            has_apple_gain_map,
            has_iso_gain_map,
        })
    }

    /// 解码主项到 RGBA16（**源色彩空间码值**，不做色彩转换）。
    ///
    /// # Errors
    ///
    /// 主项建立失败、尺寸与探测不符或超预算时报对应错误。
    #[expect(unsafe_code, reason = "CGImageSource 解码与位图渲染是 Apple 框架接缝")]
    // SAFETY: image/渲染缓冲由本函数建立并独占使用；跨距与格式声明一致。
    pub fn decode(&self, bytes: &[u8], limits: &Limits) -> Result<HeicDecodeOutput, IoError> {
        let source = open_source(bytes)?;
        let count = unsafe { source.count() };
        if count == 0 {
            return Err(corrupt("ImageIO 未识别出任何图像项"));
        }
        let primary = unsafe { source.primary_image_index() };
        if primary >= count {
            return Err(corrupt("主项索引越界"));
        }
        let image: CFRetained<CGImage> = unsafe { source.image_at_index(primary, None) }
            .ok_or_else(|| corrupt("主项解码失败"))?;
        let w = u32::try_from(CGImage::width(Some(&image))).map_err(|_| overflow())?;
        let h = u32::try_from(CGImage::height(Some(&image))).map_err(|_| overflow())?;
        check_dims(w, h, limits)?;
        let samples = render_rgba16(&image, w, h)?;
        let icc = match CGImage::color_space(Some(&image)) {
            Some(space) if CGColorSpace::model(Some(&space)) == CGColorSpaceModel::RGB => {
                copy_icc_profile(&space)
            }
            _ => None,
        };
        Ok(HeicDecodeOutput {
            width: w,
            height: h,
            samples,
            icc,
        })
    }

    /// V3-19：按系统 HDR 路径展开主项为扩展线性 sRGB 浮点图。
    ///
    /// 对 Apple/ISO 增益图与 PQ 主项都使用 `kCIImageExpandToHDR`：
    /// 平台按文件参数展开增益图或解释 PQ，输出已归一到工作白；随后以
    /// `kCIFormatRGBAf` + 扩展线性 sRGB 渲染，超白与负通道原样保留。
    /// 屏幕能力**不参与**这里——送显压缩在呈现层另做。
    ///
    /// # Errors
    /// 源/主项失败、色彩空间不可得、展开或浮点渲染失败时返回带阶段的错误。
    #[expect(
        unsafe_code,
        reason = "Core Image / Core Graphics 展开与浮点渲染是 Apple 框架接缝"
    )]
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::borrow_as_ptr,
        reason = "CGRect 的 f64 尺寸经 round 与范围校验后转 u32；toll-free 桥接按引用取指针"
    )]
    // SAFETY: 所有 CF/CI 对象在此函数内建立并独占；浮点缓冲尺寸由 w×h×4 严格核定。
    pub fn decode_hdr_float(
        &self,
        bytes: &[u8],
        limits: &Limits,
    ) -> Result<HdrFloatOutput, IoError> {
        let source = open_source(bytes)?;
        let count = unsafe { source.count() };
        if count == 0 {
            return Err(corrupt("ImageIO 未识别出任何图像项"));
        }
        let primary = unsafe { source.primary_image_index() };
        if primary >= count {
            return Err(corrupt("主项索引越界"));
        }
        // 展开选项：kCIImageExpandToHDR = true（toll-free bridged 的 CFDictionary）。
        let options = macos_at_least(14).then(hdr_expand_options).transpose()?;
        let ci = if let Some(options) = &options {
            let options_ref: &objc2_foundation::NSDictionary<
                objc2_core_image::CIImageOption,
                AnyObject,
            > = unsafe { &*(core::ptr::from_ref(&**options).cast()) };
            let data = NSData::with_bytes(bytes);
            unsafe { CIImage::imageWithData_options(&data, Some(options_ref)) }
                .ok_or_else(|| corrupt("HDR 文件无法展开"))?
        } else {
            unsafe { CIImage::imageWithCGImageSource_index_options(&source, primary, None) }
        };
        let extent = unsafe { ci.extent() };
        let w = u32::try_from(extent.size.width.round() as i64).map_err(|_| overflow())?;
        let h = u32::try_from(extent.size.height.round() as i64).map_err(|_| overflow())?;
        if w == 0 || h == 0 {
            return Err(corrupt("展开后的 HDR 图尺寸为 0"));
        }
        check_dims(w, h, limits)?;
        let context = hdr_context()?;
        let linear = unsafe {
            CGColorSpace::with_name(Some(objc2_core_graphics::kCGColorSpaceExtendedLinearSRGB))
        }
        .ok_or_else(|| corrupt("扩展线性 sRGB 色彩空间不可用"))?;
        let cg = unsafe {
            context.createCGImage_fromRect_format_colorSpace(
                &ci,
                extent,
                kCIFormatRGBAf,
                Some(&linear),
            )
        }
        .ok_or_else(|| corrupt("HDR 展开浮点渲染失败"))?;
        let samples = render_rgba_f32(&cg, w, h)?;
        Ok(HdrFloatOutput {
            width: w,
            height: h,
            samples,
        })
    }
}

/// Probe JPEG auxiliary images without using the HEIC primary-index API.
#[expect(
    unsafe_code,
    reason = "Image I/O auxiliary type is an OS-gated framework static"
)]
pub(crate) fn jpeg_has_iso_gain_map(bytes: &[u8]) -> bool {
    macos_at_least(15)
        && open_source(bytes).is_ok_and(|source| {
            has_auxiliary(&source, 0, unsafe { kCGImageAuxiliaryDataTypeISOGainMap })
        })
}

/// V3-05/1.3：通用静态位图读片器（`WebP`/`AVIF`）。与 HEIC 共用同一套 `CGImageSource`
/// 接缝，区别只在：不强制主项 ICC（无声明 WebP 走假定 sRGB）。
#[derive(Debug, Clone, Copy, Default)]
pub struct AppleBitmapReader;

impl AppleBitmapReader {
    /// 只读属性探测：尺寸、方向与色彩空间 ICC。
    ///
    /// # Errors
    ///
    /// 源建立失败、主项越界或属性缺失时返回带阶段的错误。
    #[expect(unsafe_code, reason = "CGImageSource 属性读取是 Apple 框架接缝")]
    // SAFETY: 每个调用只消费刚建立的有效 CF 对象；值指针仅按 CFNumber 读取。
    pub fn probe(&self, bytes: &[u8], _limits: &Limits) -> Result<BitmapProbeInfo, IoError> {
        let source = open_source(bytes)?;
        let count = unsafe { source.count() };
        if count == 0 {
            return Err(corrupt("ImageIO 未识别出任何图像项"));
        }
        let primary = unsafe { source.primary_image_index() };
        if primary >= count {
            return Err(corrupt("主项索引越界"));
        }
        let dims = read_dims(&source, primary)?;
        let orientation = read_orientation(&source, primary)?;
        // 主图自身的色彩空间 ICC；没有可核实 ICC 时返回 None，交由上层按声明分流。
        let icc = (unsafe { source.image_at_index(primary, None) })
            .and_then(|image| CGImage::color_space(Some(&image)))
            .filter(|space| CGColorSpace::model(Some(space)) == CGColorSpaceModel::RGB)
            .and_then(|space| copy_icc_profile(&space));
        Ok(BitmapProbeInfo {
            native_size: dims,
            orientation,
            icc,
        })
    }

    /// 解码主项到 RGBA16（**源色彩空间码值**，预乘 alpha，与 HEIC 同一约定）。
    ///
    /// # Errors
    ///
    /// 源建立失败、主项越界、尺寸超预算或渲染失败时返回带阶段的错误。
    #[expect(unsafe_code, reason = "CGImageSource 解码与位图渲染是 Apple 框架接缝")]
    // SAFETY: image/渲染缓冲由本函数建立并独占使用；跨距与格式声明一致。
    pub fn decode(&self, bytes: &[u8], limits: &Limits) -> Result<BitmapDecodeOutput, IoError> {
        let source = open_source(bytes)?;
        let count = unsafe { source.count() };
        if count == 0 {
            return Err(corrupt("ImageIO 未识别出任何图像项"));
        }
        let primary = unsafe { source.primary_image_index() };
        if primary >= count {
            return Err(corrupt("主项索引越界"));
        }
        let image: CFRetained<CGImage> = unsafe { source.image_at_index(primary, None) }
            .ok_or_else(|| corrupt("主项解码失败"))?;
        let w = u32::try_from(CGImage::width(Some(&image))).map_err(|_| overflow())?;
        let h = u32::try_from(CGImage::height(Some(&image))).map_err(|_| overflow())?;
        check_dims(w, h, limits)?;
        let samples = render_rgba16(&image, w, h)?;
        let icc = CGImage::color_space(Some(&image))
            .filter(|space| CGColorSpace::model(Some(space)) == CGColorSpaceModel::RGB)
            .and_then(|space| copy_icc_profile(&space));
        Ok(BitmapDecodeOutput {
            width: w,
            height: h,
            samples,
            icc,
        })
    }

    /// V3-05/1.3：生成有界缩略图（供浏览）。复用 `ImageIO` 的缩略图选项，输出
    /// RGBA16 样本，由上层编码为 PNG。尺寸受 `THUMBNAIL_MAX_EDGE` 约束。
    ///
    /// # Errors
    ///
    /// 源建立失败、主项越界或缩略图渲染失败时返回带阶段的错误。
    pub fn thumbnail_rgba16(
        &self,
        bytes: &[u8],
        max_edge: u32,
    ) -> Result<(u32, u32, Vec<u16>), IoError> {
        let _ = self;
        Self::browse_thumbnail_rgba16(bytes, max_edge, false)
    }

    /// # Errors
    /// 没有可用的小图时返回有阶段的读取错误。
    #[allow(unsafe_code, reason = "ImageIO 缩略图与位图转换")]
    pub(crate) fn browse_thumbnail_rgba16(
        bytes: &[u8],
        max_edge: u32,
        embedded_only: bool,
    ) -> Result<(u32, u32, Vec<u16>), IoError> {
        // RAW 必须带内容 UTI 提示：索尼 ARW 的 TIFF 变体只给内存数据时会被 ImageIO
        // 误判成普通 TIFF，查不到任何图像项或建不出缩略图。
        let type_hint = if embedded_only {
            crate::probe::probe(bytes).container.ciraw_uti()
        } else {
            None
        };
        let source = open_source_with_hint(bytes, type_hint)?;
        let count = unsafe { source.count() };
        if count == 0 {
            return Err(corrupt("ImageIO 未识别出任何图像项"));
        }
        let primary = unsafe { source.primary_image_index() };
        if primary >= count {
            return Err(corrupt("主项索引越界"));
        }
        let options = bounded_thumbnail_options(max_edge, embedded_only)?;
        let image: CFRetained<CGImage> =
            (unsafe { source.thumbnail_at_index(primary, Some(&options)) })
                .ok_or_else(|| corrupt("缩略图建立失败"))?;
        let w = u32::try_from(CGImage::width(Some(&image))).map_err(|_| overflow())?;
        let h = u32::try_from(CGImage::height(Some(&image))).map_err(|_| overflow())?;
        let samples = render_rgba16(&image, w, h)?;
        Ok((w, h, samples))
    }
}

/// 按给定最长边构造 `ImageIO` 缩略图选项（与探测用的 32px 选项分开）。
#[expect(unsafe_code, reason = "CF 回调结构与 CFRetained 原始指针接缝")]
#[allow(clippy::borrow_as_ptr, reason = "CF 回调结构必须按引用传入静态常量")]
fn bounded_thumbnail_options(
    max_edge: u32,
    embedded_only: bool,
) -> Result<CFRetained<CFMutableDictionary>, IoError> {
    let dict = unsafe {
        CFMutableDictionary::new(
            None,
            2,
            core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryKeyCallBacks),
            core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryValueCallBacks),
        )
    }
    .ok_or_else(|| corrupt("缩略图选项字典建立失败"))?;
    let size = i32::try_from(max_edge).unwrap_or(256);
    let number = unsafe {
        CFNumber::new(
            None,
            CFNumberType::IntType,
            core::ptr::from_ref(&size).cast::<c_void>(),
        )
    }
    .ok_or_else(|| corrupt("缩略图尺寸数值建立失败"))?;
    let Some(truth) = (unsafe { objc2_core_foundation::kCFBooleanTrue }) else {
        return Err(corrupt("kCFBooleanTrue 不可用"));
    };
    unsafe {
        CFMutableDictionary::set_value(
            Some(&dict),
            core::ptr::from_ref(kCGImageSourceThumbnailMaxPixelSize).cast::<c_void>(),
            core::ptr::from_ref(&*number).cast::<c_void>(),
        );
        CFMutableDictionary::set_value(
            Some(&dict),
            core::ptr::from_ref(kCGImageSourceCreateThumbnailWithTransform).cast::<c_void>(),
            core::ptr::from_ref(truth).cast::<c_void>(),
        );
        if !embedded_only {
            CFMutableDictionary::set_value(
                Some(&dict),
                core::ptr::from_ref(kCGImageSourceCreateThumbnailFromImageAlways).cast::<c_void>(),
                core::ptr::from_ref(truth).cast::<c_void>(),
            );
        }
    }
    Ok(dict)
}

fn open_source(bytes: &[u8]) -> Result<CFRetained<CGImageSource>, IoError> {
    open_source_with_hint(bytes, None)
}

#[expect(unsafe_code, reason = "ImageIO 选项字典与 CF 指针接缝")]
// SAFETY: data 是刚建立的有效 CFData；选项字典在调用期间有效并由 ImageIO 保留。
fn open_source_with_hint(
    bytes: &[u8],
    type_hint: Option<&str>,
) -> Result<CFRetained<CGImageSource>, IoError> {
    let data = CFData::from_bytes(bytes);
    let options = match type_hint {
        Some(hint) => {
            let dict = unsafe {
                CFMutableDictionary::new(
                    None,
                    1,
                    core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryKeyCallBacks),
                    core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryValueCallBacks),
                )
            }
            .ok_or_else(|| corrupt("源选项建立失败"))?;
            let type_str = CFString::from_str(hint);
            unsafe {
                CFMutableDictionary::set_value(
                    Some(&dict),
                    core::ptr::from_ref(kCGImageSourceTypeIdentifierHint).cast::<c_void>(),
                    core::ptr::from_ref(&*type_str).cast::<c_void>(),
                );
            }
            Some(dict)
        }
        None => None,
    };
    let source = unsafe {
        match &options {
            Some(dict) => CGImageSource::with_data(&data, Some(dict)),
            None => CGImageSource::with_data(&data, None),
        }
    };
    source.ok_or_else(|| corrupt("源建立失败"))
}

/// 从属性字典读主项尺寸（同一主项索引）。
#[expect(unsafe_code, reason = "属性字典的 C 指针读取")]
// SAFETY: value_if_present 只写回字典内部的有效指针。
fn read_dims(source: &CGImageSource, index: usize) -> Result<(u32, u32), IoError> {
    let props = unsafe { source.properties_at_index(index, None) }
        .ok_or_else(|| corrupt("主项属性缺失"))?;
    let w = dict_number(&props, unsafe { kCGImagePropertyPixelWidth })
        .ok_or_else(|| corrupt("主项缺少 PixelWidth"))?;
    let h = dict_number(&props, unsafe { kCGImagePropertyPixelHeight })
        .ok_or_else(|| corrupt("主项缺少 PixelHeight"))?;
    if w == 0 || h == 0 {
        return Err(corrupt("主项尺寸为 0"));
    }
    Ok((
        u32::try_from(w).map_err(|_| overflow())?,
        u32::try_from(h).map_err(|_| overflow())?,
    ))
}

/// 方向：只读不应用（`AppliedBy::Pending`），值域由上层校验。
#[expect(unsafe_code, reason = "属性字典的 C 指针读取")]
// SAFETY: 同 read_dims。
fn read_orientation(source: &CGImageSource, index: usize) -> Result<Option<u16>, IoError> {
    let props = unsafe { source.properties_at_index(index, None) }
        .ok_or_else(|| corrupt("主项属性缺失"))?;
    Ok(dict_number(&props, unsafe { kCGImagePropertyOrientation })
        .map(|v| u16::try_from(v).unwrap_or(0)))
}

/// 用有界小图取主项色彩空间的 ICC 字节。
///
/// 小图只用于拿到 `CGColorSpace`（与主图同源），不做全像素解码。
/// 非 RGB 模型或拿不到 ICC → `None`，由上层按"不能独立解释"拒绝。
#[expect(unsafe_code, reason = "缩略图与 ICC 拷贝是 Apple 框架接缝")]
// SAFETY: options/source 都刚建立；CGColorSpaceCopyICCProfile 返回 +1 引用。
fn read_icc_via_bounded_thumbnail(
    source: &CGImageSource,
    index: usize,
) -> Result<Option<Vec<u8>>, IoError> {
    let options = thumbnail_options()?;
    let Some(image) = (unsafe { source.thumbnail_at_index(index, Some(&options)) }) else {
        return Err(corrupt("有界小图建立失败"));
    };
    let Some(space) = CGImage::color_space(Some(&image)) else {
        return Ok(None);
    };
    if CGColorSpace::model(Some(&space)) != CGColorSpaceModel::RGB {
        return Ok(None);
    }
    Ok(copy_icc_profile(&space))
}

/// V3-19：`kCIImageExpandToHDR` 置 `true` 的选项字典（toll-free bridged 的 `CFDictionary`）。
#[expect(unsafe_code, reason = "CF 回调结构与 CFRetained 原始指针接缝")]
#[allow(clippy::borrow_as_ptr, reason = "CF 回调结构必须按引用传入静态常量")]
fn hdr_expand_options() -> Result<CFRetained<CFMutableDictionary>, IoError> {
    let dict = unsafe {
        CFMutableDictionary::new(
            None,
            1,
            core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryKeyCallBacks),
            core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryValueCallBacks),
        )
    }
    .ok_or_else(|| corrupt("HDR 选项字典建立失败"))?;
    let Some(truth) = (unsafe { objc2_core_foundation::kCFBooleanTrue }) else {
        return Err(corrupt("kCFBooleanTrue 不可用"));
    };
    unsafe {
        CFMutableDictionary::set_value(
            Some(&dict),
            core::ptr::from_ref(kCIImageExpandToHDR).cast::<c_void>(),
            core::ptr::from_ref(truth).cast::<c_void>(),
        );
    }
    Ok(dict)
}

/// V3-19：把浮点 `CGImage` 读成扩展线性 f32 RGBA（顶行优先，非预乘由工作图负责）。
///
/// 32-bit 浮点位图上下文以 `FloatComponents | PremultipliedLast | Order32Little`
/// 读入，`kCIFormatRGBAf` 的 `CGImage` 每组件 32 位。
#[expect(unsafe_code, reason = "浮点位图上下文与裸缓冲是 Apple 框架接缝")]
// SAFETY: buffer 恰好覆盖 row_bytes × h；format 与跨距声明一致；渲染同步完成后不再写缓冲。
fn render_rgba_f32(image: &CGImage, w: u32, h: u32) -> Result<Vec<f32>, IoError> {
    let linear = unsafe {
        CGColorSpace::with_name(Some(objc2_core_graphics::kCGColorSpaceExtendedLinearSRGB))
    }
    .ok_or_else(|| corrupt("扩展线性 sRGB 色彩空间不可用"))?;
    let row_bytes = usize::try_from(u64::from(w) * 16).map_err(|_| overflow())?;
    let total = row_bytes
        .checked_mul(usize::try_from(h).map_err(|_| overflow())?)
        .ok_or_else(overflow)?;
    let mut buffer: Vec<f32> = vec![0.0; total / 4];
    let bitmap_info = objc2_core_graphics::CGBitmapInfo(
        CGImageAlphaInfo::PremultipliedLast.0
            | CGImageByteOrderInfo::Order32Little.0
            | CGImageComponentInfo::Float.0,
    );
    let context = unsafe {
        let ptr = CGBitmapContextCreate(
            buffer.as_mut_ptr().cast::<c_void>(),
            usize::try_from(w).map_err(|_| overflow())?,
            usize::try_from(h).map_err(|_| overflow())?,
            32,
            row_bytes,
            core::ptr::from_ref(&linear),
            bitmap_info.0,
        );
        NonNull::new(ptr).map(|p| CFRetained::from_raw(p))
    }
    .ok_or_else(|| corrupt("浮点位图上下文建立失败"))?;
    CGContext::draw_image(
        Some(&context),
        CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(f64::from(w), f64::from(h)),
        ),
        Some(image),
    );
    Ok(buffer)
}

/// V3-19：从有界小图读主项色彩空间名称（诊断串），不构造全像素缓冲。
#[expect(unsafe_code, reason = "CGColorSpace 名称读取是 Apple 框架接缝")]
fn read_color_space_name(source: &CGImageSource, index: usize) -> Option<String> {
    let options = thumbnail_options().ok()?;
    let image = unsafe { source.thumbnail_at_index(index, Some(&options)) }?;
    let space = CGImage::color_space(Some(&image))?;
    let name = CGColorSpace::name(Some(&space))?;
    Some(name.to_string())
}

/// V3-19：只读判定某辅助项是否存在（增益图探测；不读取辅助项像素内容）。
#[expect(unsafe_code, reason = "CGImageSource 辅助项属性读取是 Apple 框架接缝")]
fn has_auxiliary(source: &CGImageSource, index: usize, kind: &'static CFString) -> bool {
    unsafe { source.auxiliary_data_info_at_index(index, kind) }.is_some()
}

#[expect(
    unsafe_code,
    reason = "CF 回调结构与 CFRetained 原始指针接缝；clippy 对该接缝的误报在此豁免"
)]
#[allow(
    clippy::borrow_as_ptr,
    reason = "CF 回调结构必须按引用传入静态常量；CFRetained::from_raw 是 unsafe fn，无法作为函数值"
)]
fn thumbnail_options() -> Result<CFRetained<CFMutableDictionary>, IoError> {
    let dict = unsafe {
        CFMutableDictionary::new(
            None,
            2,
            core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryKeyCallBacks),
            core::ptr::from_ref(&objc2_core_foundation::kCFTypeDictionaryValueCallBacks),
        )
    }
    .ok_or_else(|| corrupt("缩略图选项字典建立失败"))?;
    let size = unsafe {
        CFNumber::new(
            None,
            CFNumberType::IntType,
            core::ptr::from_ref(&PROBE_THUMBNAIL_PIXELS).cast::<c_void>(),
        )
    }
    .ok_or_else(|| corrupt("缩略图尺寸数值建立失败"))?;
    let Some(truth) = (unsafe { objc2_core_foundation::kCFBooleanTrue }) else {
        return Err(corrupt("kCFBooleanTrue 不可用"));
    };
    unsafe {
        // 键常量本身就是 &'static CFString：from_ref 直接取其指向的字符串，
        // 不能再加 `&`（那会变成静态槽地址，CFDictionarySetValue 按对象 retain 会崩）。
        // 值同理：CFRetained 必须先解引用到 CFNumber/CFBoolean 本体。
        CFMutableDictionary::set_value(
            Some(&dict),
            core::ptr::from_ref(kCGImageSourceThumbnailMaxPixelSize).cast::<c_void>(),
            core::ptr::from_ref(&*size).cast::<c_void>(),
        );
        CFMutableDictionary::set_value(
            Some(&dict),
            core::ptr::from_ref(kCGImageSourceCreateThumbnailFromImageAlways).cast::<c_void>(),
            core::ptr::from_ref(truth).cast::<c_void>(),
        );
    }
    Ok(dict)
}

/// 属性字典里的数值项（`CFNumber`，与 `NSNumber` 同源）。
#[expect(unsafe_code, reason = "字典值指针按 CFNumber 对象读取")]
// SAFETY: value_if_present 返回字典内部持有的有效对象指针，仅做只读 intValue。
fn dict_number(dict: &objc2_core_foundation::CFDictionary, key: &'static CFString) -> Option<i64> {
    let mut value: *const c_void = core::ptr::null();
    let key_ptr: *const CFString = core::ptr::from_ref(key);
    // SAFETY: value_if_present 的 value 参数是 *mut *const c_void 槽位；
    // &mut value 按 clippy::borrow_as_ptr 的建议本应 from_mut，但槽位类型是
    // 指针的指针，直接传引用由编译器强制到目标类型更不易错。
    #[allow(
        clippy::borrow_as_ptr,
        reason = "槽位类型为 *mut *const c_void，引用强制最不易错"
    )]
    let found = unsafe { dict.value_if_present(key_ptr.cast::<c_void>(), &mut value) };
    if !found || value.is_null() {
        return None;
    }
    let obj = unsafe { value.cast::<AnyObject>().as_ref() }?;
    let n: i32 = unsafe { msg_send![obj, intValue] };
    Some(i64::from(n))
}

/// 把主项渲染成 RGBA16，色彩空间用主图自身的：码值与存储样本一致，转换交给规范化层。
/// 16-bit 上下文在 macOS 只接受预乘 alpha（`kCGImageAlphaPremultipliedLast`）；
/// 透明边缘的 RGB 由 CoreGraphics 预乘给出，与 HEIC 静态主项同一约定。
#[expect(unsafe_code, reason = "位图上下文与裸缓冲是 Apple 框架接缝")]
// SAFETY: buffer 恰好覆盖 row_bytes × h；format 与跨距声明一致；渲染同步完成后不再写缓冲。
fn render_rgba16(image: &CGImage, w: u32, h: u32) -> Result<Vec<u16>, IoError> {
    let Some(space) = CGImage::color_space(Some(image)) else {
        return Err(corrupt("主项没有可核实的色彩空间"));
    };
    let row_bytes = usize::try_from(u64::from(w) * 8).map_err(|_| overflow())?;
    let total = row_bytes
        .checked_mul(usize::try_from(h).map_err(|_| overflow())?)
        .ok_or_else(overflow)?;
    let mut buffer: Vec<u16> = vec![0; total / 2];
    // SAFETY: extern 由 CoreGraphics 头保证存在；buffer 生命周期覆盖渲染。
    let context = unsafe {
        let ptr = CGBitmapContextCreate(
            buffer.as_mut_ptr().cast::<c_void>(),
            usize::try_from(u64::from(w)).map_err(|_| overflow())?,
            usize::try_from(u64::from(h)).map_err(|_| overflow())?,
            16,
            row_bytes,
            core::ptr::from_ref(&space),
            CGImageAlphaInfo::PremultipliedLast.0
                | objc2_core_graphics::CGImageByteOrderInfo::Order16Little.0,
        );
        NonNull::new(ptr).map(|p| CFRetained::from_raw(p))
    }
    .ok_or_else(|| corrupt("位图上下文建立失败"))?;
    // 经验校准（T03 实测，与 fixtures/tools/gen_c25_heic.swift 的 readback 同约定）：
    // 不翻转时缓冲行序即为图像的显示行序（行 0 = 顶行）——由夹具 e2e 的角点对照固定。
    CGContext::draw_image(
        Some(&context),
        CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(f64::from(w), f64::from(h)),
        ),
        Some(image),
    );
    // 字节序已按 16Little 请求：主机 arm64 是小端，u16 原样读回
    Ok(buffer)
}

/// `CGColorSpaceCopyICCProfile` 包装。
#[expect(unsafe_code, reason = "CF 指针接缝")]
// SAFETY: 该 extern 由 CoreGraphics 提供；space 是有效对象，返回 +1 引用。
fn copy_icc_profile(space: &CGColorSpace) -> Option<Vec<u8>> {
    // SAFETY: 返回的 CFData 由 CFRetained 接管释放。
    let data = unsafe {
        unsafe extern "C-unwind" {
            fn CGColorSpaceCopyICCProfile(space: Option<&CGColorSpace>) -> Option<NonNull<CFData>>;
        }
        CGColorSpaceCopyICCProfile(Some(space))
    };
    // CFRetained::from_raw 是 unsafe fn：闭包内显式 unsafe（2024 版闭包不继承外层语境）
    #[allow(
        clippy::redundant_closure,
        reason = "from_raw 是 unsafe fn，无法作为函数值"
    )]
    data.map(|p| unsafe { CFRetained::from_raw(p) })
        .map(|d| d.to_vec())
}

// `CGBitmapContextCreate` 的绑定缺失，直接声明（签名与 CoreGraphics 头一致）。
#[expect(
    unsafe_code,
    reason = "FFI 声明接缝：绑定生成器未覆盖该符号，头文件确认其仍然导出"
)]
unsafe extern "C-unwind" {
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: *const CGColorSpace,
        bitmap_info: u32,
    ) -> *mut CGContext;
}

fn check_dims(w: u32, h: u32, limits: &Limits) -> Result<(), IoError> {
    if w == 0 || h == 0 {
        return Err(IoError::with_note(
            Stage::Geometry,
            IoErrorCode::InvalidRegion,
            "HEIC 主项尺寸为 0",
        ));
    }
    if w > limits.max_dimension || h > limits.max_dimension {
        return Err(IoError::with_note(
            Stage::Budget,
            IoErrorCode::MemoryBudget,
            "HEIC 主项单边尺寸超出上限",
        ));
    }
    let pixels = u64::from(w)
        .checked_mul(u64::from(h))
        .ok_or_else(|| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?;
    if pixels > limits.max_pixels {
        return Err(IoError::with_note(
            Stage::Budget,
            IoErrorCode::MemoryBudget,
            "HEIC 主项像素总数超出预算",
        ));
    }
    Ok(())
}

fn corrupt(note: &'static str) -> IoError {
    IoError::with_note(Stage::Decode, IoErrorCode::Corrupt, note)
}

fn overflow() -> IoError {
    IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真机 HEIC 的探测与解码（本机登记样片，不入库）。
    const HEIC: &str = "datasets/heic-samples/IMG_1054.HEIC";

    fn real_heic() -> Vec<u8> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("repo root");
        std::fs::read(root.join(HEIC))
            .unwrap_or_else(|e| panic!("{HEIC} 读不出去（{e}）——本机样片缺失，判据未执行"))
    }

    #[test]
    #[ignore = "需要本机许可 HEIC 样片（不入库）"]
    fn probe_reads_primary_properties_and_icc() {
        let bytes = real_heic();
        let info = AppleHeicReader
            .probe(&bytes, &Limits::default())
            .expect("探测失败");
        assert_eq!(info.native_size, (4032, 3024), "T01 登记尺寸");
        assert_eq!(info.orientation, Some(1), "T01 登记方向");
        let icc = info.icc.expect("iPhone HEIC 必须带 ICC");
        assert!(icc.len() > 128, "ICC 至少是完整头: {}", icc.len());
        assert_eq!(&icc[36..40], b"acsp");
        assert_eq!(&icc[16..20], b"RGB ", "必须可按 RGB 解释");
    }

    #[test]
    #[ignore = "需要本机许可 HEIC 样片（不入库）"]
    fn decode_matches_probe_dims() {
        let bytes = real_heic();
        let limits = Limits::default();
        let info = AppleHeicReader.probe(&bytes, &limits).unwrap();
        let out = AppleHeicReader.decode(&bytes, &limits).unwrap();
        assert_eq!((out.width, out.height), info.native_size);
        assert_eq!(
            out.samples.len(),
            usize::try_from(u64::from(out.width) * u64::from(out.height)).unwrap() * 4
        );
        // alpha 通道：静态主项不透明，预乘后应全为 65535
        assert!(out.samples.iter().skip(3).step_by(4).all(|a| *a == 65535));
    }

    #[test]
    fn garbage_bytes_fail_cleanly() {
        let e = AppleHeicReader
            .probe(b"not a heic at all", &Limits::default())
            .unwrap_err();
        assert_eq!(e.stage(), Stage::Decode);
    }

    #[test]
    #[ignore = "需要本机许可 HDR HEIC 样片（不入库）"]
    fn v319_probe_detects_apple_gain_map() {
        let bytes = real_heic();
        let info = AppleHeicReader
            .probe(&bytes, &Limits::default())
            .expect("探测失败");
        assert!(info.has_apple_gain_map, "本机样片带 Apple HDR 增益图");
        // 主项基底是 SDR（Display P3），增益图分支；不是 PQ 主项。
        assert!(
            info.color_space_name
                .as_deref()
                .is_some_and(|n| !n.contains("PQ")),
            "基底应为 SDR 色彩空间: {:?}",
            info.color_space_name
        );
        let detected = crate::source::HdrDetection::select(
            info.color_space_name.as_deref(),
            info.has_apple_gain_map,
            info.has_iso_gain_map,
        )
        .expect("应探到 HDR 分支");
        assert_eq!(detected.branch, lumicraft_core::HdrBranch::AppleGainMap);
    }

    #[test]
    #[ignore = "需要本机许可 HDR HEIC 样片（不入库）"]
    fn v319_hdr_float_decode_preserves_superwhite_and_negative_channels() {
        let bytes = real_heic();
        let limits = Limits::default();
        let out = AppleHeicReader
            .decode_hdr_float(&bytes, &limits)
            .expect("HDR 展开失败");
        assert_eq!((out.width, out.height), (4032, 3024));
        assert_eq!(out.samples.len(), 4032 * 3024 * 4);
        let mut max_v = f32::NEG_INFINITY;
        let mut min_v = f32::INFINITY;
        let mut over1 = 0usize;
        let mut nan = 0usize;
        for px in out.samples.as_chunks::<4>().0 {
            for &v in &px[..3] {
                if v.is_nan() {
                    nan += 1;
                    continue;
                }
                max_v = max_v.max(v);
                min_v = min_v.min(v);
                if v > 1.0 {
                    over1 += 1;
                }
            }
        }
        assert_eq!(nan, 0, "不得有 NaN");
        assert!(max_v > 1.0, "必须保留超白: max={max_v}");
        assert!(over1 > 0, "应有可区分的超白样本");
        assert!(min_v < 0.0, "广色域转换应保留负通道: min={min_v}");
    }
}
