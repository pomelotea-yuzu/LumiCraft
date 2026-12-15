//! macOS RAW 显影适配器：D18 选定的方案 B（Rust 直接调 `CIRAWFilter`）。
//!
//! **全仓库唯一**允许出现 Apple 对象与裸指针的文件。出边界只交 Rust 自有的
//! [`WorkingImage`]，`CIImage`／`CIContext`／`NSData` 与缓冲区指针都留在这里。
//!
//! 三条实测来的硬约束（见 `implementation/08-raw-backend-recommendation.md`）：
//! 1. hint 缺失或错误时 `CIRAWFilter` **静默**返回内嵌预览，且 `decoderVersion` 是真正的
//!    `ObjC` `nil` —— 所以"解码器是否真的工作"必须显式断言；
//! 2. `objc2` 把 `decoderVersion` 的 getter 声明成不可空 `Retained`，直接调用会在 Rust
//!    检查之前 panic —— 只对这一个 selector 做可空 `msg_send`，主判据改用 `nativeSize`；
//! 3. 平台整数缓冲会把 16-bit 塌成 8-bit，只有 `CIFormat.RGBAf` + `extendedLinearSRGB`
//!    保住相邻级差 —— 渲染目标固定为它，且不经 RGBA8。
//!
//! 渲染用同步的 `render:toBitmap:`，返回即完成，因此"渲染未完成不得交付像素"由调用形式
//! 本身保证；不引入 `CIRenderDestination`／task 这套异步接缝。

use core::ptr::NonNull;

use lumicraft_core::WorkingImage;
use lumicraft_core::grid::Orientation;
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_foundation::{CFString, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceExtendedLinearSRGB};
use objc2_core_image::{
    CIContext, CIContextOption, CIImage, CIRAWFilter, kCIContextWorkingColorSpace, kCIFormatRGBAf,
};
use objc2_foundation::{NSData, NSDictionary, NSNull, NSString};

use super::{
    RawAdapterInfo, RawDevelopOutput, RawDeveloper, RawNeutral, RawRequest, neutral_targets,
    require_uti,
};
use crate::decode::Limits;
use crate::error::{IoError, IoErrorCode, Stage};
use crate::source::AppliedBy;

/// 无状态入口；滤镜缓存按内容身份存在进程级 `FILTER_CACHE`，不在本结构里。
#[derive(Debug, Clone, Copy, Default)]
pub struct AppleRawDeveloper;

impl RawDeveloper for AppleRawDeveloper {
    fn has_backend(&self) -> bool {
        true
    }

    fn probe(&self, req: &RawRequest<'_>) -> Result<RawAdapterInfo, IoError> {
        let opened = Opened::open(req)?;
        Ok(opened.info())
    }

    fn develop(&self, req: &RawRequest<'_>) -> Result<RawDevelopOutput, IoError> {
        Self::develop_inner(req, 1.0)
    }

    fn develop_scaled(
        &self,
        req: &RawRequest<'_>,
        scale: f32,
    ) -> Result<RawDevelopOutput, IoError> {
        if !scale.is_finite() || scale <= 0.0 || scale > 1.0 {
            return Err(IoError::with_note(
                Stage::Param,
                IoErrorCode::InvalidValue,
                "显影尺度必须在 (0, 1]",
            ));
        }
        Self::develop_inner(req, scale)
    }
}

impl AppleRawDeveloper {
    /// 同一显影配方按 `scale` 出图。`scale = 1.0` 与旧 `develop` 逐位一致。
    fn develop_inner(req: &RawRequest<'_>, scale: f32) -> Result<RawDevelopOutput, IoError> {
        let opened = Opened::open(req)?;
        req.settings.validate()?;
        render_opened(&opened, req, scale)
    }
}

/// 在已打开的滤镜上按快照参数出图。抽成独立函数，供"每次新建"与"串行复用同一滤镜"
/// 两条路径共用同一份渲染语义——复用只省掉建滤镜，不改任何参数/几何判据。
#[allow(
    clippy::float_cmp,
    reason = "scale=1.0 是全尺寸哨兵，逐位相等是刻意的（与 CIRAWFilter 同语义）"
)]
#[expect(unsafe_code, reason = "Apple 框架与裸缓冲的唯一接缝")]
fn render_opened(
    opened: &Opened,
    req: &RawRequest<'_>,
    scale: f32,
) -> Result<RawDevelopOutput, IoError> {
    {
        // 映射版本 1（选型 §4）：曝光直进滤镜；两轴都从**刚建好时读到的中性基准**出发换算，
        // 所以单轴归零必然回到基准，不会连带改掉另一轴。
        unsafe { opened.filter.setExposure(req.settings.exposure_ev) };
        let (target_temperature, target_tint) = neutral_targets(opened.neutral, &req.settings)?;
        unsafe {
            opened.filter.setNeutralTemperature(target_temperature);
            opened.filter.setNeutralTint(target_tint);
        }
        // 回读实际生效值：请求值与滤镜值不等必须能被看见（V09 的单轴复位判据依赖它）
        let exposure_applied = unsafe { opened.filter.exposure() };
        let neutral_applied = RawNeutral {
            temperature: unsafe { opened.filter.neutralTemperature() },
            tint: unsafe { opened.filter.neutralTint() },
        };

        // V3-01：缩放只改取样尺度，不改曝光／白平衡配方；scale=1 时是 no-op。
        // 必须在 outputImage 之前设，滤镜按此尺度生成 CIImage。
        if scale != 1.0 {
            unsafe { opened.filter.setScaleFactor(scale) };
        }

        let output: Option<Retained<CIImage>> = unsafe { msg_send![&opened.filter, outputImage] };
        let output = output.ok_or_else(|| raw_failed("outputImage 为 nil"))?;

        let extent = unsafe { output.extent() };
        let (w, h) = integral_extent(&extent)?;
        // 几何判据：渲染尺寸必须等于"原生尺寸 × scale × IFD0 方向"。多转、漏转、被缩略图顶替
        // 都会在这里露出来，而不是留到像素层面靠肉眼比对。缩放路径单独核对预期尺寸，
        // 不放宽"解码器确实工作／原生尺寸合法"这道检查（Opened::open 已做）。
        let expected = if scale == 1.0 {
            opened.expected
        } else {
            let sw = scale_dimension(opened.native.0, scale)?;
            let sh = scale_dimension(opened.native.1, scale)?;
            let dir = match req.exif_orientation {
                None => Orientation::Normal,
                Some(v) => Orientation::from_exif(v)
                    .map_err(|_| IoError::new(Stage::Geometry, IoErrorCode::InvalidOrientation))?,
            };
            dir.oriented_size(sw, sh)
        };
        if (w, h) != expected {
            return Err(IoError::with_note(
                Stage::Decode,
                IoErrorCode::RawDecodeFailed,
                "显影尺寸与按方向/尺度换算的预期不符",
            ));
        }

        let row = row_samples(w)?;
        let total = row
            .checked_mul(usize::try_from(h).map_err(|_| overflow())?)
            .ok_or_else(overflow)?;
        // 分配前收账：预算不足要在拿到内存之前失败（V17）
        check_develop_dims(w, h, req.limits)?;
        let mut buffer = vec![0f32; total];

        let context = new_context();
        // SAFETY: 该 extern 常量由 CoreGraphics 提供，指向有效的 CFString。
        let space_name: &CFString = unsafe { kCGColorSpaceExtendedLinearSRGB };
        let space = CGColorSpace::with_name(Some(space_name))
            .ok_or_else(|| raw_failed("extendedLinearSRGB 配置空间不可用"))?;
        let bounds = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(f64::from(w), f64::from(h)),
        );
        let row_bytes = isize::try_from(
            row.checked_mul(core::mem::size_of::<f32>())
                .ok_or_else(overflow)?,
        )
        .map_err(|_| overflow())?;
        // SAFETY: `buffer` 至少 `row * h` 个 f32，行跨距按 64 字节对齐；`bounds` 完全落在
        // 该缓冲内；`format` 为 RGBAf（每像素 4×f32）与上面算出的跨距一致；`space` 是本函数
        // 刚取得的有效配置空间；`render:toBitmap:` 同步返回，返回后不再有对 `buffer` 的写入。
        unsafe {
            context.render_toBitmap_rowBytes_bounds_format_colorSpace(
                &output,
                NonNull::new(buffer.as_mut_ptr().cast::<core::ffi::c_void>())
                    .ok_or_else(|| raw_failed("缓冲指针为空"))?,
                row_bytes,
                bounds,
                kCIFormatRGBAf,
                Some(&space),
            );
        }

        let image =
            WorkingImage::from_samples(w, h, row, buffer).map_err(|e| map_work_error(&e))?;
        let mut info = opened.info();
        info.rendered_size = (w, h);
        Ok(RawDevelopOutput {
            image,
            info,
            exposure_applied,
            neutral_applied,
            applied_by: AppliedBy::Adapter,
        })
    }
}

/// 已建好、且确认解码器真的在工作的滤镜。
struct Opened {
    filter: Retained<CIRAWFilter>,
    uti: &'static str,
    decoder_version: String,
    native: (u32, u32),
    /// 按 IFD0 方向换算后的**预期**渲染尺寸。
    expected: (u32, u32),
    exif_orientation: Option<u16>,
    neutral: RawNeutral,
}

#[expect(
    unsafe_code,
    reason = "创建 CIRAWFilter 并读取 nativeSize/decoderVersion 需要 msg_send"
)]
impl Opened {
    fn open(req: &RawRequest<'_>) -> Result<Self, IoError> {
        Self::with_uti(req, require_uti(req.container)?)
    }

    /// `uti` 单独成参，好让"错误 hint 会静默回退内嵌预览"这条判据能被直接测到
    /// （正常路径的 hint 一律由内容推出，见 [`require_uti`]）。
    fn with_uti(req: &RawRequest<'_>, uti: &'static str) -> Result<Self, IoError> {
        let direction = match req.exif_orientation {
            None => Orientation::Normal,
            Some(v) => Orientation::from_exif(v)
                .map_err(|_| IoError::new(Stage::Geometry, IoErrorCode::InvalidOrientation))?,
        };

        let data = NSData::with_bytes(req.bytes.bytes());
        let hint = NSString::from_str(uti);
        let filter = unsafe { CIRAWFilter::filterWithImageData_identifierHint(&data, Some(&hint)) }
            .ok_or_else(|| raw_failed("CIRAWFilter 未能按该 UTI 创建"))?;

        let decoder_version = decoder_version(&filter)?;

        let size = unsafe { filter.nativeSize() };
        let native = integral_size(&size)?;
        check_develop_dims(native.0, native.1, req.limits)?;
        let expected = direction.oriented_size(native.0, native.1);

        let neutral = RawNeutral {
            temperature: unsafe { filter.neutralTemperature() },
            tint: unsafe { filter.neutralTint() },
        };
        Ok(Self {
            filter,
            uti,
            decoder_version,
            native,
            expected,
            exif_orientation: req.exif_orientation,
            neutral,
        })
    }

    fn info(&self) -> RawAdapterInfo {
        RawAdapterInfo {
            uti: self.uti.to_string(),
            decoder_version: self.decoder_version.clone(),
            native_size: self.native,
            rendered_size: self.expected,
            exif_orientation: self.exif_orientation,
            neutral: self.neutral,
        }
    }
}

/// `decoderVersion` 可空读取。
///
/// 绑定把它声明成不可空 `Retained<NSString>`，而实测回退态返回真 `nil`：直接走绑定会在
/// Rust 看到错误之前 panic。这里只用 `msg_send` 取 `Option<Retained<_>>`，`nil` 一律当成
/// "解码器没在工作"并报错——**绝不放行到内嵌预览**。
#[expect(
    unsafe_code,
    reason = "对 CIRAWFilter 的 decoderVersion 做可空 msg_send"
)]
fn decoder_version(filter: &Retained<CIRAWFilter>) -> Result<String, IoError> {
    let raw: Option<Retained<NSString>> = unsafe { msg_send![filter, decoderVersion] };
    let version = raw.ok_or_else(|| raw_failed("decoderVersion 为 nil：显影回退到内嵌预览"))?;
    let text = version.to_string();
    if text.trim().is_empty() {
        return Err(raw_failed("decoderVersion 为空字符串"));
    }
    Ok(text)
}

/// 工作色彩空间不受平台隐式配色影响：`NSNull` 关掉 matching，传递函数由我们登记。
#[expect(unsafe_code, reason = "构造 CIContext 选项字典并创建上下文")]
fn new_context() -> Retained<CIContext> {
    let null: Retained<NSNull> = NSNull::new();
    // SAFETY: 任何对象都可以按指针 reinterpret 成 AnyObject；NSNull 是有效对象。
    let value: Retained<AnyObject> = unsafe { Retained::cast_unchecked(null) };
    // SAFETY: 该 extern 常量由 CoreImage 框架提供，指向有效的 NSString 实例。
    let key: &'static CIContextOption = unsafe { kCIContextWorkingColorSpace };
    let dict: Retained<NSDictionary<CIContextOption, AnyObject>> =
        // SAFETY: key 是框架提供的 NSString 常量，NSString 实现 NSCopying；value 是有效对象。
        unsafe { NSDictionary::dictionaryWithObject_forKey(&value, ProtocolObject::from_ref(key)) };
    // SAFETY: dict 的键值类型与 CIContext 选项约定一致（键为 CIContextOption 常量，
    // 值为任意对象）；该构造方法不会返回 nil，Metal/CPU 渲染器的选择在首次渲染时才发生。
    unsafe { CIContext::contextWithOptions(Some(&dict)) }
}

/// 渲染缓冲每行的字节对齐要求。
///
/// 实测依据：`CIContext.render(toBitmap:rowBytes:)` 在 `rowBytes` 为 64 的倍数时可稳定读回
/// `RGBAf`（`scripts/probes/ci_float_path.swift` + 本机 3.1 e2e）；非对齐跨距不作为支持配置。
const ROW_ALIGN_BYTES: usize = 64;

/// 分配前的尺寸与预算校验（V17）：先算清字节数，再谈内存。
///
/// # Errors
///
/// 尺寸为 0、超出单边／像素上限或乘法溢出。
fn check_develop_dims(w: u32, h: u32, limits: &Limits) -> Result<(), IoError> {
    if w == 0 || h == 0 {
        return Err(IoError::with_note(
            Stage::Geometry,
            IoErrorCode::InvalidRegion,
            "显影尺寸为 0",
        ));
    }
    if w > limits.max_dimension || h > limits.max_dimension {
        return Err(IoError::with_note(
            Stage::Budget,
            IoErrorCode::MemoryBudget,
            "显影单边尺寸超出上限",
        ));
    }
    let pixels = u64::from(w)
        .checked_mul(u64::from(h))
        .ok_or_else(|| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?;
    if pixels > limits.max_pixels {
        return Err(IoError::with_note(
            Stage::Budget,
            IoErrorCode::MemoryBudget,
            "显影像素总数超出预算",
        ));
    }
    lumicraft_core::estimate_bytes(w, h)
        .map_err(|_| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?;
    Ok(())
}

/// `RGBAf` 每行的**样本**数（含尾部填充），满足 [`ROW_ALIGN_BYTES`] 对齐。
///
/// # Errors
///
/// 换算溢出时报 `geometry/dimension_overflow`。
fn row_samples(width: u32) -> Result<usize, IoError> {
    let bytes = u64::from(width)
        .checked_mul(lumicraft_core::work::SAMPLES_PER_PIXEL as u64)
        .and_then(|s| s.checked_mul(core::mem::size_of::<f32>() as u64))
        .ok_or_else(|| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?;
    let aligned = bytes
        .checked_add((ROW_ALIGN_BYTES - 1) as u64)
        .ok_or_else(|| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))?
        & !(ROW_ALIGN_BYTES - 1) as u64;
    usize::try_from(aligned / core::mem::size_of::<f32>() as u64)
        .map_err(|_| IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow))
}

fn raw_failed(note: &'static str) -> IoError {
    IoError::with_note(Stage::Decode, IoErrorCode::RawDecodeFailed, note)
}

fn overflow() -> IoError {
    IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow)
}

/// 按 `scale` 缩放一个原生维度：CIRAWFilter 的 scaleFactor 实测按**向上取整**输出
/// （5568×0.22988506→1280、3712×→854），这里对齐同一口径；至少 1、溢出判错。
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "与 CIRAWFilter 内部同用 f32 算尺度，范围已在入口与函数头校验"
)]
fn scale_dimension(native: u32, scale: f32) -> Result<u32, IoError> {
    if !scale.is_finite() || scale <= 0.0 || scale > 1.0 {
        return Err(IoError::new(Stage::Param, IoErrorCode::InvalidValue));
    }
    // 必须与 CIRAWFilter 内部同用 f32：f64 在边界（3712×0.2297952→853.0000001）
    // 会 ceil 成 854，而滤镜 f32 得 853.0→853，导致尺寸核对误判。
    let scaled = (native as f32 * scale).ceil();
    if scaled < 1.0 || scaled > u32::MAX as f32 {
        return Err(overflow());
    }
    Ok(scaled as u32)
}

fn map_work_error(err: &lumicraft_core::WorkError) -> IoError {
    match err {
        lumicraft_core::WorkError::EmptyDimension => {
            IoError::new(Stage::Geometry, IoErrorCode::InvalidRegion)
        }
        lumicraft_core::WorkError::SizeOverflow => {
            IoError::new(Stage::Geometry, IoErrorCode::DimensionOverflow)
        }
        lumicraft_core::WorkError::AllocationFailed
        | lumicraft_core::WorkError::OverBudget { .. } => {
            IoError::new(Stage::Budget, IoErrorCode::MemoryBudget)
        }
        lumicraft_core::WorkError::StrideMismatch { .. } => raw_failed("工作图行长与尺寸不符"),
    }
}

// 平台给的是 CGFloat（f64），要落到 u32 像素数。下面先把值域限死在
// `0 < v <= u32::MAX` 且取整，之后那次转换不会再截断或翻号。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "已由 is_finite、>0 与 <= u32::MAX 三重前置检查限定"
)]
fn integral_size(size: &CGSize) -> Result<(u32, u32), IoError> {
    let w = size.width;
    let h = size.height;
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Err(raw_failed("原生尺寸非法"));
    }
    let wr = w.round();
    let hr = h.round();
    if wr > f64::from(u32::MAX) || hr > f64::from(u32::MAX) {
        return Err(overflow());
    }
    let iw = wr as u32;
    let ih = hr as u32;
    if iw == 0 || ih == 0 {
        return Err(raw_failed("原生尺寸换算后为 0"));
    }
    Ok((iw, ih))
}

fn integral_extent(extent: &CGRect) -> Result<(u32, u32), IoError> {
    let size = extent.size;
    let (w, h) = integral_size(&size)?;
    if extent.origin.x != 0.0 || extent.origin.y != 0.0 {
        return Err(IoError::with_note(
            Stage::Geometry,
            IoErrorCode::InvalidRegion,
            "显影结果原点不在左上角",
        ));
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::decode::Limits;
    use crate::input::ReadOnlyInput;
    use crate::probe;
    use crate::raw::RawSettings;
    use crate::verify::VerifiedBytes;

    /// 真 NEF 的原生尺寸（本机 1.2 登记：Z fc 5568×3712）。
    const NEF: &str = "datasets/raw-samples/_DSC3505.NEF";

    fn real_nef() -> VerifiedBytes {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("repo root");
        let path = root.join(NEF);
        let input = ReadOnlyInput::open(&path, crate::input::DEFAULT_MAX_SOURCE_BYTES)
            .unwrap_or_else(|e| panic!("{NEF} 读不出去（{e}）——本机样片缺失，判据未执行"));
        VerifiedBytes::establish(input)
    }

    fn request<'a>(bytes: &'a VerifiedBytes, limits: &'a Limits) -> RawRequest<'a> {
        RawRequest {
            bytes,
            container: probe::probe(bytes.bytes()).container,
            settings: RawSettings::default(),
            limits,
            exif_orientation: Some(1),
        }
    }

    /// 1.4 实测的静默回退：错误 hint 时 `CIRAWFilter` 仍能建出对象，但只给内嵌预览，
    /// 且 `decoderVersion` 是真 `nil`。这条判据必须把它变成**错误**，而不是像素。
    #[test]
    #[ignore = "需要本机许可 NEF 样片（不入库）"]
    fn wrong_hint_fails_instead_of_delivery_preview_pixels() {
        let bytes = real_nef();
        let limits = Limits::default();
        let req = request(&bytes, &limits);
        for wrong in [
            "public.tiff",
            "com.canon.cr2-raw-image",
            "com.sony.arw-raw-image",
        ] {
            let Err(e) = Opened::with_uti(&req, wrong) else {
                panic!("{wrong} 竟然拿到了显影结论：静默回退未被拦住");
            };
            assert_eq!(e.stage(), Stage::Decode, "{wrong} 分类错位: {e}");
            assert_eq!(e.code(), IoErrorCode::RawDecodeFailed, "{wrong}: {e}");
            // 记录拦住它的是哪一道：创建失败 vs 解码器未工作
            println!("{wrong} → {e}");
        }
        // 正确 hint 必须通得过同一道判据，否则上面的"失败"只是因为压根没接上
        let ok = Opened::with_uti(&req, "com.nikon.raw-image").expect("正确 hint 应可显影");
        assert_eq!(ok.native, (5568, 3712), "原生尺寸应为传感器全尺寸");
        assert_ne!(ok.decoder_version, "");
    }

    #[test]
    #[expect(unsafe_code, reason = "对照绑定 getter 与可空 msg_send 的读数")]
    #[ignore = "需要本机许可 NEF 样片（不入库）"]
    fn nullable_read_agrees_with_the_binding_on_the_success_path() {
        // 可空 msg_send 与绑定 getter 在**成功**态必须同值：这样才说得上"只在回退态
        // 才需要可空封装"，而不是两套读数各说各话。
        let bytes = real_nef();
        let limits = Limits::default();
        let req = request(&bytes, &limits);
        let opened = Opened::with_uti(&req, "com.nikon.raw-image").unwrap();
        // SAFETY: 正确 hint 下该 getter 返回有效 NSString（回退态才会 nil，本用例已排除）。
        let via_binding = unsafe { opened.filter.decoderVersion() }.to_string();
        assert_eq!(via_binding, opened.decoder_version);
    }

    /// 回退态各判据分别能看见什么：这条不判对错，只**登记事实**，免得后人拿"nativeSize
    /// 一定能看出回退"当依据。
    #[test]
    #[expect(unsafe_code, reason = "直接读回退态滤镜的 nativeSize 以登记判据边界")]
    #[ignore = "需要本机许可 NEF 样片（不入库）"]
    fn records_which_guard_catches_the_silent_fallback() {
        let bytes = real_nef();
        let data = NSData::with_bytes(bytes.bytes());
        let mut seen = Vec::new();
        for wrong in ["public.tiff", "com.canon.cr2-raw-image"] {
            let hint = NSString::from_str(wrong);
            // SAFETY: 两个入参都是本函数刚建的有效对象，selector 由框架保证存在。
            let filter =
                unsafe { CIRAWFilter::filterWithImageData_identifierHint(&data, Some(&hint)) }
                    .unwrap_or_else(|| panic!("{wrong} 竟连滤镜都建不出来"));
            let nullable: Option<Retained<NSString>> =
                unsafe { msg_send![&filter, decoderVersion] };
            // SAFETY: filter 是有效对象；回退态该 getter 返回结构体而非 nil，无空指针风险。
            let size = unsafe { filter.nativeSize() };
            seen.push(format!(
                "{wrong}: decoderVersion 为 nil={} nativeSize={}x{}",
                nullable.is_none(),
                size.width,
                size.height
            ));
        }
        for line in &seen {
            println!("{line}");
        }
    }

    #[test]
    fn budget_is_checked_before_allocating() {
        let tight = Limits {
            max_pixels: 100,
            max_dimension: 20,
            ..Limits::default()
        };
        let e = check_develop_dims(6000, 4000, &tight).unwrap_err();
        assert_eq!(e.stage(), Stage::Budget);
        assert_eq!(e.code(), IoErrorCode::MemoryBudget);
        assert_eq!(
            check_develop_dims(0, 100, &tight).unwrap_err().code(),
            IoErrorCode::InvalidRegion
        );
        assert!(check_develop_dims(6000, 4000, &Limits::default()).is_ok());
    }

    /// V3-01：复用同一 `CIRAWFilter` 改 EV 的输出，必须与每次新建 filter 逐字节一致。
    /// 这是"复用不随参数变化的已核验输入"成立的前提；有隐藏状态则失败。
    #[test]
    #[ignore = "需要本机 RAW 样片"]
    fn reused_filter_matches_fresh_per_ev() {
        let limits = Limits::default();
        let bytes = real_nef();
        let rq = request(&bytes, &limits);
        let evs = [0.0_f32, 0.6, -0.4, 1.0];
        let reused = Opened::open(&rq).expect("open reused");
        let mut reused_outputs = Vec::new();
        for ev in evs {
            let settings = RawSettings {
                exposure_ev: ev,
                ..RawSettings::default()
            };
            let r =
                render_opened(&reused, &RawRequest { settings, ..rq }, 1.0).expect("render reused");
            reused_outputs.push(r.image.as_slice().to_vec());
        }
        for (i, ev) in evs.iter().enumerate() {
            let fresh = Opened::open(&rq).expect("open fresh");
            let settings = RawSettings {
                exposure_ev: *ev,
                ..RawSettings::default()
            };
            let f =
                render_opened(&fresh, &RawRequest { settings, ..rq }, 1.0).expect("render fresh");
            assert_eq!(
                reused_outputs[i],
                f.image.as_slice(),
                "EV={ev} 复用与新建输出不一致"
            );
        }
    }

    #[test]
    fn row_stride_is_sixty_four_byte_aligned() {
        // 6000 px × 4 通道 × 4 B = 96 000 B，已是 64 的倍数
        assert_eq!(row_samples(6000).unwrap() * 4, 96_000);
        // 6001 px 需要补到 64 的倍数：96 016 → 96 064
        let samples = row_samples(6001).unwrap();
        assert!(samples >= 6001 * 4, "不得小于紧凑行长");
        assert_eq!(samples * 4, 96_064);
    }
}
