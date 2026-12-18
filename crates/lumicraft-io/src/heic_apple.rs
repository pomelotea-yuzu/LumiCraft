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

use objc2::msg_send;
use objc2::runtime::AnyObject;
use objc2_core_foundation::{
    CFData, CFMutableDictionary, CFNumber, CFNumberType, CFRetained, CFString, CGPoint, CGRect,
    CGSize,
};
use objc2_core_graphics::{CGColorSpace, CGColorSpaceModel, CGContext, CGImage, CGImageAlphaInfo};
use objc2_image_io::{
    CGImageSource, kCGImagePropertyOrientation, kCGImagePropertyPixelHeight,
    kCGImagePropertyPixelWidth, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceThumbnailMaxPixelSize,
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
    /// 主项色彩空间的 ICC 字节；`None` ＝ 平台没有给出可核实的 ICC。
    pub icc: Option<Vec<u8>>,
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
        Ok(HeicProbeInfo {
            primary_index: primary,
            native_size: dims,
            orientation,
            icc,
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
        let source = open_source(bytes)?;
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

#[expect(unsafe_code, reason = "CGImageSource::with_data 是 Apple 框架接缝")]
// SAFETY: data 是刚建立的有效 CFData，生命周期覆盖调用。
fn open_source(bytes: &[u8]) -> Result<CFRetained<CGImageSource>, IoError> {
    let data = CFData::from_bytes(bytes);
    unsafe { CGImageSource::with_data(&data, None) }.ok_or_else(|| corrupt("源建立失败"))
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
}
