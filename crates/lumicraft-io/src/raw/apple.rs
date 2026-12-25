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
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_core_foundation::{CFString, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{CGColorSpace, kCGColorSpaceExtendedLinearSRGB};
use objc2_core_image::{
    CIContext, CIContextOption, CIImage, CIRAWFilter, kCIContextWorkingColorSpace, kCIFormatRGBAf,
};
use objc2_foundation::{NSData, NSDictionary, NSNull, NSString};

use super::{
    RawAdapterInfo, RawDevelopOutput, RawDeveloper, RawNeutral, RawRequest, RawSettings,
    neutral_targets, require_uti,
};
use crate::decode::Limits;
use crate::error::{IoError, IoErrorCode, Stage};
use crate::source::AppliedBy;

/// 无状态入口；预览用的滤镜与 `CIContext` 缓存放在常驻 worker 线程（见 `session` 模块）。
#[derive(Debug, Clone, Copy, Default)]
pub struct AppleRawDeveloper;

/// V3-01：RAW 预览的串行复用会话。
///
/// `CIRAWFilter` / `CIContext` 都是非 `Send` 的 Objective-C 对象，放不进全局 `static`，
/// 也不能跨线程共享。这里用一个**常驻 worker 线程**持有它们：所有预览显影都经 channel
/// 串行送到该线程，对象从创建到使用都在同一线程内，既不违反 `Send`，也天然满足
/// design 的"不共享并发可变滤镜状态"（根本没有并发访问）。
///
/// 实测（见 `gpu_context_reuse_diagnostic`）：每次新建 filter+context 约 95ms，复用后
/// 单帧渲染约 1ms。首帧按内容身份建 filter 后常驻，后续改 EV 只改滤镜参数。
mod session {
    use super::{
        CIContext, IoError, IoErrorCode, Limits, Opened, RawDevelopOutput, RawRequest, RawSettings,
        Retained, Stage, new_context, render_opened_with_context,
        render_region_opened_with_context,
    };
    use crate::input::{ContentIdentity, ReadOnlyInput};
    use crate::probe::Container;
    use crate::verify::VerifiedBytes;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::{Arc, Mutex, OnceLock};

    /// worker 滤镜缓存上限。每个缓存项含一份解码器持有的 RAW 字节（约 24MB），
    /// 必须有界，避免连续切图内存无界增长。超限整体淘汰（下次首帧重建，成本可接受）。
    const MAX_CACHED_FRAMES: usize = 4;

    /// 字节池单槽内容：内容身份 + 该身份的 RAW 字节（约 24MB）。
    type ByteSlot = Option<(ContentIdentity, Arc<[u8]>)>;

    /// 字节池单槽：只保留最近一张图的 RAW 字节（约 24MB，必须有界）。
    /// 同一 identity 的后续帧命中此槽、clone `Arc`（指针级）不复制字节；切图时替换。
    /// worker 一旦为该 identity 建好 filter，字节就不再被需要（filter 自带 `NSData`）。
    static BYTES: OnceLock<Mutex<ByteSlot>> = OnceLock::new();
    /// 到 worker 的发送端。首次使用时惰性启动常驻线程。
    static SENDER: OnceLock<Sender<Job>> = OnceLock::new();

    struct Job {
        identity: ContentIdentity,
        /// 首帧带字节供建 filter；缓存命中帧为 `None`。
        bytes: Option<Arc<[u8]>>,
        container: Container,
        settings: RawSettings,
        scale: f32,
        /// V4-05：全尺寸源网格区域 `(x, y, width, height)`；`Some` 时走区域显影。
        region: Option<(u32, u32, u32, u32)>,
        limits: Limits,
        exif_orientation: Option<u16>,
        reply: Sender<Result<RawDevelopOutput, IoError>>,
    }

    fn bytes_pool() -> &'static Mutex<ByteSlot> {
        BYTES.get_or_init(|| Mutex::new(None))
    }

    fn sender() -> &'static Sender<Job> {
        SENDER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            std::thread::Builder::new()
                .name("lumicraft-raw-preview".to_string())
                .spawn(move || worker(rx))
                .expect("RAW 预览 worker 线程启动失败");
            tx
        })
    }

    // 线程内状态：一个共享 `CIContext` + 按内容身份缓存的已打开滤镜。
    // 这些 ObjC 对象只在本线程创建/使用，`thread_local` 保证不跨线程。
    thread_local! {
        static STATE: RefCell<WorkerState> = RefCell::new(WorkerState::new());
    }

    /// 一个共享渲染上下文 + 按内容身份缓存的滤镜。ObjC 对象只在 worker 线程内出现。
    struct WorkerState {
        context: Retained<CIContext>,
        opened: HashMap<ContentIdentity, Opened>,
    }

    impl WorkerState {
        fn new() -> Self {
            Self {
                context: new_context(),
                opened: HashMap::new(),
            }
        }
    }

    fn worker(rx: Receiver<Job>) {
        for job in rx {
            let result = STATE.with(|cell| {
                let mut state = cell.borrow_mut();
                // 有界：新 identity 且缓存已满时整体淘汰，避免连续切图让 filter
                // （每个含一份 NSData）无界增长。淘汰后本帧新建的 filter 会重新插入。
                if !state.opened.contains_key(&job.identity)
                    && state.opened.len() >= MAX_CACHED_FRAMES
                {
                    state.opened.clear();
                }
                // 缓存未命中时用首帧字节建 filter；命中帧不需要字节（滤镜已持有 NSData）。
                if let std::collections::hash_map::Entry::Vacant(vacant) =
                    state.opened.entry(job.identity)
                {
                    let Some(bytes) = job.bytes.as_ref() else {
                        return Err(IoError::with_note(
                            Stage::Decode,
                            IoErrorCode::RawDecodeFailed,
                            "预览会话未建立且本帧无字节",
                        ));
                    };
                    let input = ReadOnlyInput::from_bytes(bytes.to_vec());
                    let verified = VerifiedBytes::new(input, job.identity).map_err(|_| {
                        IoError::with_note(
                            Stage::Identity,
                            IoErrorCode::SourceChanged,
                            "预览会话字节身份不符",
                        )
                    })?;
                    let req = RawRequest {
                        bytes: &verified,
                        container: job.container,
                        settings: job.settings,
                        limits: &job.limits,
                        exif_orientation: job.exif_orientation,
                    };
                    let opened = Opened::open(&req)?;
                    vacant.insert(opened);
                }
                let opened = state.opened.get(&job.identity).expect("刚确保过缓存存在");
                if let Some(region) = job.region {
                    render_region_opened_with_context(
                        opened,
                        &job.settings,
                        job.exif_orientation,
                        &job.limits,
                        region,
                        &state.context,
                    )
                } else {
                    render_opened_with_context(
                        opened,
                        &job.settings,
                        job.exif_orientation,
                        &job.limits,
                        job.scale,
                        &state.context,
                    )
                }
            });
            let _ = job.reply.send(result);
        }
    }

    /// 提交一次预览显影。首帧把字节 copy 进字节池；后续帧从池 clone `Arc`。
    ///
    /// # Errors
    /// worker 建 filter / 渲染失败时返回对应的 `IoError`，调用方按既有语义回退。
    pub(super) fn develop(
        identity: ContentIdentity,
        bytes: &[u8],
        container: Container,
        settings: RawSettings,
        scale: f32,
        limits: Limits,
        exif_orientation: Option<u16>,
    ) -> Result<RawDevelopOutput, IoError> {
        if !scale.is_finite() || scale <= 0.0 || scale > 1.0 {
            return Err(IoError::with_note(
                Stage::Param,
                IoErrorCode::InvalidValue,
                "显影尺度必须在 (0, 1]",
            ));
        }
        submit(
            identity,
            bytes,
            container,
            settings,
            scale,
            None,
            limits,
            exif_orientation,
        )
    }

    /// V4-05：按全尺寸源网格区域显影（100% 交互预览）。与 `develop` 共用同一常驻
    /// worker、滤镜与上下文；区域裁剪在输出 `CIImage` 上完成，像素与整幅显影后裁同块
    /// 逐位一致。
    pub(super) fn develop_region(
        identity: ContentIdentity,
        bytes: &[u8],
        container: Container,
        settings: RawSettings,
        limits: Limits,
        exif_orientation: Option<u16>,
        region: (u32, u32, u32, u32),
    ) -> Result<RawDevelopOutput, IoError> {
        if region.2 == 0 || region.3 == 0 {
            return Err(IoError::new(Stage::Geometry, IoErrorCode::InvalidRegion));
        }
        submit(
            identity,
            bytes,
            container,
            settings,
            1.0,
            Some(region),
            limits,
            exif_orientation,
        )
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "预览显影提交字段与 worker Job 一一对应"
    )]
    fn submit(
        identity: ContentIdentity,
        bytes: &[u8],
        container: Container,
        settings: RawSettings,
        scale: f32,
        region: Option<(u32, u32, u32, u32)>,
        limits: Limits,
        exif_orientation: Option<u16>,
    ) -> Result<RawDevelopOutput, IoError> {
        settings.validate()?;

        // 字节池单槽：命中同一 identity 时 clone Arc（指针级，不复制字节）；
        // 换图时只 copy 一次新字节。filter 建好后 worker 自带 NSData，不再依赖此槽。
        let mut pool = bytes_pool().lock().map_err(|_| {
            IoError::with_note(Stage::Decode, IoErrorCode::RawDecodeFailed, "字节池锁失效")
        })?;
        let shared = match pool.as_ref() {
            Some((cached_id, cached_bytes)) if *cached_id == identity => cached_bytes.clone(),
            _ => {
                let fresh: Arc<[u8]> = Arc::from(bytes);
                *pool = Some((identity, fresh.clone()));
                fresh
            }
        };
        drop(pool);

        let (tx, rx) = mpsc::channel();
        sender()
            .send(Job {
                identity,
                bytes: Some(shared),
                container,
                settings,
                scale,
                region,
                limits,
                exif_orientation,
                reply: tx,
            })
            .map_err(|_| {
                IoError::with_note(
                    Stage::Decode,
                    IoErrorCode::RawDecodeFailed,
                    "预览 worker 已退出",
                )
            })?;
        rx.recv().map_err(|_| {
            IoError::with_note(
                Stage::Decode,
                IoErrorCode::RawDecodeFailed,
                "预览 worker 无应答",
            )
        })?
    }
}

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
        session::develop(
            req.bytes.identity(),
            req.bytes.bytes(),
            req.container,
            req.settings,
            scale,
            *req.limits,
            req.exif_orientation,
        )
    }

    fn develop_region(
        &self,
        req: &RawRequest<'_>,
        region: (u32, u32, u32, u32),
    ) -> Result<RawDevelopOutput, IoError> {
        session::develop_region(
            req.bytes.identity(),
            req.bytes.bytes(),
            req.container,
            req.settings,
            *req.limits,
            req.exif_orientation,
            region,
        )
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
fn render_opened(
    opened: &Opened,
    req: &RawRequest<'_>,
    scale: f32,
) -> Result<RawDevelopOutput, IoError> {
    let context = new_context();
    render_opened_with_context(
        opened,
        &req.settings,
        req.exif_orientation,
        req.limits,
        scale,
        &context,
    )
}

/// V3-04：把基础显影旋钮写到 `CIRAWFilter`。百分比线性映射到 Apple 的 0…1 量纲；
/// 每项先看系统是否声明支持，不支持就不写（不制造"滑杆能动却无效"的假象）。
/// 任一项写入失败都不渲染错误——旋钮是可选增强，失败时其余配方仍然有效。
#[expect(unsafe_code, reason = "对 CIRAWFilter 的调用只在 Apple 适配器内")]
fn apply_develop_knobs(opened: &Opened, develop: super::RawDevelopSpec) {
    let filter = &opened.filter;
    let unit = |percent: u8| f32::from(percent) / f32::from(lumicraft_core::RAW_STRENGTH_MAX);
    unsafe {
        if filter.isHighlightRecoverySupported() {
            filter.setHighlightRecoveryEnabled(develop.highlight_recovery);
        }
        if filter.isLuminanceNoiseReductionSupported() {
            filter.setLuminanceNoiseReductionAmount(unit(develop.luminance_denoise));
        }
        if filter.isColorNoiseReductionSupported() {
            filter.setColorNoiseReductionAmount(unit(develop.color_denoise));
        }
        if filter.isSharpnessSupported() {
            filter.setSharpnessAmount(unit(develop.sharpen));
        }
        // V3-04/2.4：畸变用系统校正开关，按文件可用性核对；不支持时不写，
        // 避免声称完成了没有依据的校正（横向色差无可靠分通道数据，不在这里套用）。
        if filter.isLensCorrectionSupported() {
            filter.setLensCorrectionEnabled(develop.distortion_correction);
        }
    }
}

/// 把一份显影设置写到已打开的滤镜并回读实际生效值（全尺寸/缩放/区域共用）。
#[expect(unsafe_code, reason = "对 CIRAWFilter 的设置与回读只在 Apple 适配器内")]
fn apply_preview_settings(
    opened: &Opened,
    settings: &RawSettings,
) -> Result<(f32, RawNeutral), IoError> {
    // 映射版本 1（选型 §4）：曝光直进滤镜；两轴都从**刚建好时读到的中性基准**出发换算，
    // 所以单轴归零必然回到基准，不会连带改掉另一轴。
    unsafe { opened.filter.setExposure(settings.exposure_ev) };
    let (target_temperature, target_tint) = neutral_targets(opened.neutral, settings)?;
    unsafe {
        opened.filter.setNeutralTemperature(target_temperature);
        opened.filter.setNeutralTint(target_tint);
    }
    // 回读实际生效值：请求值与滤镜值不等必须能被看见（V09 的单轴复位判据依赖它）
    // V3-04：基础显影旋钮。只在 develop 给出时施加；可用性由后端逐项核对，
    // 不支持的项不写（避免用无效设置污染滤镜），其余项照常生效。
    if let Some(develop) = settings.develop {
        apply_develop_knobs(opened, develop);
    }
    let exposure_applied = unsafe { opened.filter.exposure() };
    let neutral_applied = RawNeutral {
        temperature: unsafe { opened.filter.neutralTemperature() },
        tint: unsafe { opened.filter.neutralTint() },
    };
    Ok((exposure_applied, neutral_applied))
}

/// 与 `render_opened` 同一份渲染语义，但复用调用方传入的 `CIContext`，且只接收
/// 渲染真正需要的参数（不碰 `VerifiedBytes`——字节已随滤镜进入 `Opened`）。
/// 供串行复用 worker 与\"复用收益\"诊断共用。
fn render_opened_with_context(
    opened: &Opened,
    settings: &RawSettings,
    exif_orientation: Option<u16>,
    limits: &Limits,
    scale: f32,
    context: &CIContext,
) -> Result<RawDevelopOutput, IoError> {
    autoreleasepool(|_| {
        render_opened_with_context_inner(opened, settings, exif_orientation, limits, scale, context)
    })
}

#[expect(unsafe_code, reason = "Apple 框架与裸缓冲的唯一接缝")]
#[allow(
    clippy::float_cmp,
    reason = "scale=1.0 是全尺寸哨兵，逐位相等是刻意的（与 CIRAWFilter 同语义）"
)]
fn render_opened_with_context_inner(
    opened: &Opened,
    settings: &RawSettings,
    exif_orientation: Option<u16>,
    limits: &Limits,
    scale: f32,
    context: &CIContext,
) -> Result<RawDevelopOutput, IoError> {
    {
        let (exposure_applied, neutral_applied) = apply_preview_settings(opened, settings)?;

        // V3-01：缩放只改取样尺度，不改曝光／白平衡配方。必须在 outputImage 之前设，
        // 滤镜按此尺度生成 CIImage；复用滤镜可能在缩放出图后再次按整幅/区域出图，
        // 故每次都显式写入当前尺度（scale=1 时把旧缩放复位）。
        unsafe { opened.filter.setScaleFactor(scale) };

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
            let dir = match exif_orientation {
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
        check_develop_dims(w, h, limits)?;
        let mut buffer = vec![0f32; total];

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

/// V4-05：按全尺寸源网格区域显影。与 `render_opened_with_context` 同一份设置与同一
/// 全尺寸输出管线，只在输出 `CIImage` 上裁出 `region` 再渲染：像素与整幅显影后裁同块
/// 逐位一致，但 GPU 只处理该区域（实测 5568×3712 整幅 137ms → 1820×1084 区域 15ms）。
///
/// `region` 为 `(x, y, width, height)`，坐标在方向校正后的 `opened.expected` 网格上，
/// 原点在左上角；CIImage 坐标原点在左下角，故 y 轴换算。
fn render_region_opened_with_context(
    opened: &Opened,
    settings: &RawSettings,
    exif_orientation: Option<u16>,
    limits: &Limits,
    region: (u32, u32, u32, u32),
    context: &CIContext,
) -> Result<RawDevelopOutput, IoError> {
    autoreleasepool(|_| {
        render_region_opened_with_context_inner(
            opened,
            settings,
            exif_orientation,
            limits,
            region,
            context,
        )
    })
}

#[expect(unsafe_code, reason = "Apple 框架与裸缓冲的唯一接缝")]
#[allow(
    clippy::too_many_lines,
    reason = "与整幅渲染共用同一套设置/几何/输出缓冲校验，单独拆开会重复账目"
)]
fn render_region_opened_with_context_inner(
    opened: &Opened,
    settings: &RawSettings,
    _exif_orientation: Option<u16>,
    limits: &Limits,
    region: (u32, u32, u32, u32),
    context: &CIContext,
) -> Result<RawDevelopOutput, IoError> {
    let (exposure_applied, neutral_applied) = apply_preview_settings(opened, settings)?;
    // 区域显影固定在完整显影尺度：复用滤镜若上次按缩放出图，必须显式复位。
    unsafe { opened.filter.setScaleFactor(1.0) };
    let output: Option<Retained<CIImage>> = unsafe { msg_send![&opened.filter, outputImage] };
    let output = output.ok_or_else(|| raw_failed("outputImage 为 nil"))?;
    let extent = unsafe { output.extent() };
    let (w, h) = integral_extent(&extent)?;
    if (w, h) != opened.expected {
        return Err(IoError::with_note(
            Stage::Decode,
            IoErrorCode::RawDecodeFailed,
            "显影尺寸与按方向/尺度换算的预期不符",
        ));
    }
    let (rx, ry, rw, rh) = region;
    let in_bounds = rx.checked_add(rw).is_some_and(|right| right <= w)
        && ry.checked_add(rh).is_some_and(|bottom| bottom <= h);
    if rw == 0 || rh == 0 || !in_bounds {
        return Err(IoError::new(Stage::Geometry, IoErrorCode::InvalidRegion));
    }
    let crop = CGRect::new(
        CGPoint::new(f64::from(rx), f64::from(h - ry - rh)),
        CGSize::new(f64::from(rw), f64::from(rh)),
    );
    let cropped = unsafe { output.imageByCroppingToRect(crop) };

    let row = row_samples(rw)?;
    let total = row
        .checked_mul(usize::try_from(rh).map_err(|_| overflow())?)
        .ok_or_else(overflow)?;
    check_develop_dims(rw, rh, limits)?;
    let mut buffer = vec![0f32; total];
    // SAFETY: 该 extern 常量由 CoreGraphics 提供，指向有效的 CFString。
    let space_name: &CFString = unsafe { kCGColorSpaceExtendedLinearSRGB };
    let space = CGColorSpace::with_name(Some(space_name))
        .ok_or_else(|| raw_failed("extendedLinearSRGB 配置空间不可用"))?;
    let row_bytes = isize::try_from(
        row.checked_mul(core::mem::size_of::<f32>())
            .ok_or_else(overflow)?,
    )
    .map_err(|_| overflow())?;
    // SAFETY: `buffer` 至少 `row * rh` 个 f32；`bounds` 为裁剪区域且落在输出范围内；
    // RGBAf 与行跨距一致；同步返回后不再写 `buffer`。
    unsafe {
        context.render_toBitmap_rowBytes_bounds_format_colorSpace(
            &cropped,
            NonNull::new(buffer.as_mut_ptr().cast::<core::ffi::c_void>())
                .ok_or_else(|| raw_failed("缓冲指针为空"))?,
            row_bytes,
            crop,
            kCIFormatRGBAf,
            Some(&space),
        );
    }
    let image = WorkingImage::from_samples(rw, rh, row, buffer).map_err(|e| map_work_error(&e))?;
    let mut info = opened.info();
    info.rendered_size = (rw, rh);
    Ok(RawDevelopOutput {
        image,
        info,
        exposure_applied,
        neutral_applied,
        applied_by: AppliedBy::Adapter,
    })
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
    /// 滤镜刚建好、未施加用户设置时的能力/初值（不能被后续旋钮写入污染）。
    develop_caps: super::RawDevelopCaps,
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
        autoreleasepool(|_| Self::with_uti_inner(req, uti))
    }

    fn with_uti_inner(req: &RawRequest<'_>, uti: &'static str) -> Result<Self, IoError> {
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
        // V3-04：在施加任何用户设置之前回读能力与系统初值。
        let develop_caps = unsafe {
            super::RawDevelopCaps {
                highlight_recovery_supported: filter.isHighlightRecoverySupported(),
                luminance_denoise_supported: filter.isLuminanceNoiseReductionSupported(),
                color_denoise_supported: filter.isColorNoiseReductionSupported(),
                sharpen_supported: filter.isSharpnessSupported(),
                lens_correction_supported: filter.isLensCorrectionSupported(),
                // V4-12：Apple 只暴露开关是否受支持，不能据此推断独立/联动/已处理。
                lens_correction_state: lumicraft_core::LensCorrectionState::Unknown,
                highlight_recovery_default: filter.isHighlightRecoveryEnabled(),
                luminance_denoise_default: super::amount_to_percent(
                    filter.luminanceNoiseReductionAmount(),
                ),
                color_denoise_default: super::amount_to_percent(filter.colorNoiseReductionAmount()),
                sharpen_default: super::amount_to_percent(filter.sharpnessAmount()),
            }
        };
        Ok(Self {
            filter,
            uti,
            decoder_version,
            native,
            expected,
            exif_orientation: req.exif_orientation,
            neutral,
            develop_caps,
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
            develop_caps: self.develop_caps,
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
fn new_context() -> Retained<CIContext> {
    autoreleasepool(|_| new_context_inner())
}

#[expect(unsafe_code, reason = "构造 CIContext 选项字典并创建上下文")]
fn new_context_inner() -> Retained<CIContext> {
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

    /// V4-05：区域显影必须与整幅显影后裁同一块逐像素一致；先按缩放显影过的复用
    /// 滤镜切回区域显影时也不得被旧 scaleFactor 污染。
    #[test]
    #[ignore = "需要本机 RAW 样片（不入库）"]
    fn region_render_matches_full_develop_crop() {
        let limits = Limits::default();
        let bytes = real_nef();
        let rq = request(&bytes, &limits);
        let settings = RawSettings {
            exposure_ev: 0.4,
            temperature_offset: 0.25,
            tint_offset: -0.1,
            develop: None,
        };
        let context = new_context();
        let opened = Opened::open(&rq).expect("open");
        // 先按缩放出图，模拟“适窗 → 100%”复用同一滤镜。
        render_opened_with_context(
            &opened,
            &settings,
            rq.exif_orientation,
            rq.limits,
            0.3,
            &context,
        )
        .expect("scaled render");
        let full = render_opened_with_context(
            &opened,
            &settings,
            rq.exif_orientation,
            rq.limits,
            1.0,
            &context,
        )
        .expect("full render");
        let (rx, ry, rw, rh) = (946u32, 900u32, 1820u32, 1084u32);
        let region = render_region_opened_with_context(
            &opened,
            &settings,
            rq.exif_orientation,
            rq.limits,
            (rx, ry, rw, rh),
            &context,
        )
        .expect("region render");
        assert_eq!((region.image.width(), region.image.height()), (rw, rh));
        let full_slice = full.image.as_slice();
        let full_stride = full.image.stride();
        let region_slice = region.image.as_slice();
        let region_stride = region.image.stride();
        for y in 0..rh as usize {
            let frow = (ry as usize + y) * full_stride + rx as usize * 4;
            let rrow = y * region_stride;
            for x in 0..rw as usize * 4 {
                assert_eq!(
                    full_slice[frow + x],
                    region_slice[rrow + x],
                    "region 像素({},{}) 与整幅不一致",
                    x / 4,
                    y
                );
            }
        }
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

    /// V3-01 诊断：量化"复用 `CIContext` / 复用 filter"各自的收益，决定 RAW 能否压到一帧预算。
    /// 三种策略对同一真实 NEF 在适窗尺度下连续改 EV，比较中位耗时。
    #[test]
    #[ignore = "需要本机 RAW 样片，且量化结果受机器影响"]
    fn gpu_context_reuse_diagnostic() {
        use std::time::Instant;
        let limits = Limits::default();
        let bytes = real_nef();
        let scale = 1280.0_f32 / 5568.0_f32;
        let evs = [0.10_f32, 0.20, 0.30, -0.10, -0.20, 0.0];

        let req_for = |ev: f32| RawRequest {
            bytes: &bytes,
            container: probe::probe(bytes.bytes()).container,
            settings: RawSettings {
                exposure_ev: ev,
                ..RawSettings::default()
            },
            limits: &limits,
            exif_orientation: Some(1),
        };
        let median = |v: &mut Vec<u128>| -> u128 {
            v.sort_unstable();
            v[v.len() / 2]
        };

        // 策略 1：每次新建 filter + 每次新建 context（当前产品路径）。
        let mut fresh_all = Vec::new();
        for ev in evs {
            let r = req_for(ev);
            let t = Instant::now();
            let o = Opened::open(&r).unwrap();
            render_opened(&o, &r, scale).unwrap();
            fresh_all.push(t.elapsed().as_millis());
        }

        // 策略 2：复用一个 filter，每次新建 context。
        let reused = Opened::open(&req_for(0.0)).unwrap();
        let mut reused_filter_fresh_ctx = Vec::new();
        for ev in evs {
            let r = req_for(ev);
            let t = Instant::now();
            render_opened(&reused, &r, scale).unwrap();
            reused_filter_fresh_ctx.push(t.elapsed().as_millis());
        }

        // 策略 3：复用一个 filter + 一个 context。
        let context = new_context();
        let mut reused_all = Vec::new();
        for ev in evs {
            let r = req_for(ev);
            let t = Instant::now();
            render_opened_with_context(
                &reused,
                &r.settings,
                r.exif_orientation,
                r.limits,
                scale,
                &context,
            )
            .unwrap();
            reused_all.push(t.elapsed().as_millis());
        }

        println!(
            "V3-01 GPU/context reuse @scale={scale:.4}: fresh filter+ctx={}ms, reused filter/fresh ctx={}ms, reused filter+ctx={}ms",
            median(&mut fresh_all),
            median(&mut reused_filter_fresh_ctx),
            median(&mut reused_all)
        );
        println!(
            "  fresh samples={fresh_all:?}, reused-filter samples={reused_filter_fresh_ctx:?}, reused-all samples={reused_all:?}"
        );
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

    /// V3-04/1.3+2.3 真机诊断：登记本机 NEF 的基础显影旋钮可用性与初值，
    /// 并验证设置非零旋钮后出帧确实改变像素（证明不是"滑杆能拖却无效"）。
    #[test]
    #[allow(clippy::float_cmp)]
    #[expect(unsafe_code, reason = "直接读 CIRAWFilter 能力/初值并渲染对照")]
    #[ignore = "需要本机 RAW 样片，且登记值受解码器版本影响"]
    fn v304_develop_knobs_probe_and_change_pixels() {
        use super::super::RawDevelopSpec;
        let limits = Limits::default();
        let bytes = real_nef();
        let rq = request(&bytes, &limits);
        let opened = Opened::open(&rq).expect("open NEF");
        let f = &opened.filter;
        unsafe {
            println!(
                "decoder={} highlight_supported={} lum_nr_supported={} color_nr_supported={} sharp_supported={} lens_supported={}",
                opened.decoder_version,
                f.isHighlightRecoverySupported(),
                f.isLuminanceNoiseReductionSupported(),
                f.isColorNoiseReductionSupported(),
                f.isSharpnessSupported(),
                f.isLensCorrectionSupported(),
            );
            println!(
                "baseline lum_nr={} color_nr={} sharp={}",
                f.luminanceNoiseReductionAmount(),
                f.colorNoiseReductionAmount(),
                f.sharpnessAmount(),
            );
        }

        // 默认（只有曝光/白平衡）出帧
        let base_req = RawRequest {
            settings: RawSettings::default(),
            ..rq
        };
        let base = render_opened(&opened, &base_req, 1.0).expect("render base");

        // 施加显影旋钮：亮度降噪拉满、彩色降噪拉满、锐化拉满、关高光恢复
        let spec = RawDevelopSpec {
            highlight_recovery: false,
            luminance_denoise: 100,
            color_denoise: 100,
            sharpen: 100,
            ..Default::default()
        };
        let knobs_req = RawRequest {
            settings: RawSettings {
                develop: Some(spec),
                ..RawSettings::default()
            },
            ..rq
        };
        let changed = render_opened(&opened, &knobs_req, 1.0).expect("render knobs");

        let a = base.image.as_slice();
        let b = changed.image.as_slice();
        assert_eq!(a.len(), b.len());
        let diff = a.iter().zip(b).filter(|(x, y)| x != y).count();
        println!("V3-04 旋钮改变像素数 = {diff} / {}", a.len());
        assert!(diff > 0, "显影旋钮必须真实改变像素，不能只是可拖的装饰");
    }

    /// V3-04/2.3：复用同一 filter 交替改基础显影旋钮，必须与每次新建 filter 逐字节一致。
    /// 这验证 `apply_develop_knobs` 每次写全所有受支持旋钮（含关闭/归零），滤镜无残留隐藏状态。
    #[test]
    #[allow(clippy::float_cmp)]
    #[ignore = "需要本机 RAW 样片；全尺寸渲染较慢"]
    fn v304_reused_filter_matches_fresh_per_develop_spec() {
        use super::super::RawDevelopSpec;
        let limits = Limits::default();
        let bytes = real_nef();
        let scale = 1280.0_f32 / 5568.0_f32;
        let specs = [
            RawDevelopSpec {
                highlight_recovery: true,
                luminance_denoise: 0,
                color_denoise: 0,
                sharpen: 0,
                ..Default::default()
            },
            RawDevelopSpec {
                highlight_recovery: false,
                luminance_denoise: 60,
                color_denoise: 80,
                sharpen: 30,
                ..Default::default()
            },
            RawDevelopSpec {
                highlight_recovery: true,
                luminance_denoise: 100,
                color_denoise: 0,
                sharpen: 100,
                ..Default::default()
            },
            RawDevelopSpec {
                highlight_recovery: false,
                luminance_denoise: 0,
                color_denoise: 50,
                sharpen: 0,
                ..Default::default()
            },
        ];
        let req_for = |spec: RawDevelopSpec| RawRequest {
            bytes: &bytes,
            container: probe::probe(bytes.bytes()).container,
            settings: RawSettings {
                develop: Some(spec),
                ..RawSettings::default()
            },
            limits: &limits,
            exif_orientation: Some(1),
        };

        let reused = Opened::open(&req_for(specs[0])).expect("open reused");
        let mut reused_outputs = Vec::new();
        for spec in specs {
            let r = req_for(spec);
            let out = render_opened(&reused, &r, scale).expect("render reused");
            reused_outputs.push(out.image.as_slice().to_vec());
        }
        for (i, spec) in specs.iter().enumerate() {
            let fresh = Opened::open(&req_for(*spec)).expect("open fresh");
            let r = req_for(*spec);
            let out = render_opened(&fresh, &r, scale).expect("render fresh");
            assert_eq!(
                reused_outputs[i],
                out.image.as_slice(),
                "develop spec#{i} ({spec:?}) 复用与新建输出不一致——滤镜有残留状态"
            );
        }
    }

    /// V3-04/2.4：畸变校正开关经完整配方路径真实生效（_DSC3073.NEF 支持系统校正）。
    /// 开关改变内容但不改变取景尺寸；关/开之间不能残留状态。
    #[test]
    #[allow(clippy::float_cmp)]
    #[expect(unsafe_code, reason = "诊断直接读 CIRAWFilter 镜头开关")]
    #[ignore = "需要本机 RAW 样片"]
    fn v304_distortion_correction_via_spec() {
        use super::super::RawDevelopSpec;
        let limits = Limits::default();
        // _DSC3505 的 lens_correction 不支持；用 _DSC3073（支持且默认开）
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .expect("repo root");
        let path = root.join("datasets/raw-samples/_DSC3073.NEF");
        let input =
            ReadOnlyInput::open(&path, crate::input::DEFAULT_MAX_SOURCE_BYTES).expect("read NEF");
        let bytes = VerifiedBytes::establish(input);
        let mk_req = |develop: RawDevelopSpec| RawRequest {
            bytes: &bytes,
            container: probe::probe(bytes.bytes()).container,
            settings: RawSettings {
                develop: Some(develop),
                ..RawSettings::default()
            },
            limits: &limits,
            exif_orientation: Some(1),
        };
        let opened = Opened::open(&mk_req(RawDevelopSpec::default())).expect("open NEF");
        assert!(
            unsafe { opened.filter.isLensCorrectionSupported() },
            "该样片应支持系统镜头校正"
        );
        let scale = 1280.0_f32 / 5568.0_f32;

        let spec_off = RawDevelopSpec {
            distortion_correction: false,
            ..RawDevelopSpec::default()
        };
        let spec_on = RawDevelopSpec {
            distortion_correction: true,
            ..RawDevelopSpec::default()
        };
        let off = render_opened(&opened, &mk_req(spec_off), scale).expect("render off");
        let on = render_opened(&opened, &mk_req(spec_on), scale).expect("render on");
        let a = off.image.as_slice();
        let b = on.image.as_slice();
        assert_eq!(a.len(), b.len());
        assert_eq!(
            (off.image.width(), off.image.height()),
            (on.image.width(), on.image.height()),
            "Apple 镜头校正应保持取景尺寸"
        );
        let diff = a
            .chunks(4)
            .zip(b.chunks(4))
            .filter(|(x, y)| x[..3] != y[..3])
            .count();
        println!(
            "V3-04 畸变开关改变像素 = {diff} / {}, size={:?}",
            a.len() / 4,
            (on.image.width(), on.image.height())
        );
        assert!(diff > 0, "畸变开关必须真实改变内容，不能是无效开关");
    }
}
