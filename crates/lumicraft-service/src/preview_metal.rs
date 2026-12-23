//! V4-5.5/2.1 · 预览 GPU 资源与 Core Image→Metal 纹理 RAW 显影（服务侧）。
//!
//! 会话持有同一 MTLDevice/Queue 与绑定队列的 CIContext；RAW 滤镜按内容字节+UTI 创建
//! 并核对 decoderVersion。显影输出 rgba32Float 纹理（相对位图行序上下翻转，flipY 后
//! 逐样本一致，见 1.3 探针）；普通图底图可上传为常驻 f32 纹理复用。另有 f32 子区域回读与
//! 线性→sRGB8 显示转换核（与 `lumicraft_io::to_srgb8` 同字节规则）。

#![allow(
    unsafe_code,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::doc_markdown,
    reason = "Metal/Core Image FFI 接缝与有界尺寸换算集中在本模块"
)]

use crate::budget::{BudgetKind, BudgetLease, ResourceBudget};
use lumicraft_core::{ColorChain, ColorChainLocalShape, WorkingImage};
use lumicraft_io::{RawSettings, neutral_targets};

use std::ffi::CString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static COLOR_CHAIN_RUNS: AtomicU64 = AtomicU64::new(0);
static NEIGHBORHOOD_RUNS: AtomicU64 = AtomicU64::new(0);
static AREA_SCALE_RUNS: AtomicU64 = AtomicU64::new(0);

/// 诊断：本进程 GPU 颜色链/邻域/面积缩放实际执行次数（用于验证候选确实走到 GPU 路径）。
#[must_use]
pub fn color_chain_runs() -> u64 {
    COLOR_CHAIN_RUNS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU 邻域链实际执行次数。
#[must_use]
pub fn neighborhood_runs() -> u64 {
    NEIGHBORHOOD_RUNS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU 面积缩放实际执行次数。
#[must_use]
pub fn area_scale_runs() -> u64 {
    AREA_SCALE_RUNS.load(Ordering::Relaxed)
}

type Status = u32;
const LC_PM_OK: Status = 0;

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct DevelopParams {
    exposure: f32,
    neutral_temperature: f32,
    neutral_tint: f32,
    scale: f32,
    region_x: u32,
    region_y: u32,
    region_w: u32,
    region_h: u32,
    orientation: u32,
    highlight_recovery: u32,
    luminance_denoise: f32,
    color_denoise: f32,
    sharpness: f32,
    lens_correction: u32,
    has_develop: u32,
}

unsafe extern "C" {
    fn lc_preview_create(status: *mut Status) -> *mut core::ffi::c_void;
    fn lc_preview_destroy(handle: *mut core::ffi::c_void);
    fn lc_raw_filter_create(
        bytes: *const u8,
        len: usize,
        uti: *const core::ffi::c_char,
        status: *mut Status,
    ) -> *mut core::ffi::c_void;
    fn lc_raw_filter_destroy(handle: *mut core::ffi::c_void);
    fn lc_raw_filter_native_temperature(handle: *mut core::ffi::c_void) -> f32;
    fn lc_raw_filter_native_tint(handle: *mut core::ffi::c_void) -> f32;
    fn lc_raw_filter_native_size(handle: *mut core::ffi::c_void, w: *mut u32, h: *mut u32);
    fn lc_raw_develop_texture(
        session: *mut core::ffi::c_void,
        raw: *mut core::ffi::c_void,
        params: *const DevelopParams,
        out_w: *mut u32,
        out_h: *mut u32,
        status: *mut Status,
    ) -> *mut core::ffi::c_void;
    fn lc_preview_texture_upload_f32(
        session: *mut core::ffi::c_void,
        data: *const f32,
        width: u32,
        height: u32,
        stride_samples: u32,
        status: *mut Status,
    ) -> *mut core::ffi::c_void;
    fn lc_preview_texture_destroy(handle: *mut core::ffi::c_void);
    fn lc_preview_texture_read_f32(
        handle: *mut core::ffi::c_void,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        out: *mut f32,
    ) -> i32;
    fn lc_preview_texture_to_srgb8(
        session: *mut core::ffi::c_void,
        tex: *mut core::ffi::c_void,
        out: *mut u8,
    ) -> i32;
    #[allow(
        clippy::too_many_arguments,
        reason = "逐像素链参数、曲线表、局部表与 3D LUT 数据一次传入桥接"
    )]
    fn lc_preview_color_chain(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        params: *const ColorParams,
        luts: *const f32,
        locals: *const LocalRegion,
        local_count: u32,
        lut_samples: *const f32,
        lut_size: u32,
        dst_width: u32,
        dst_height: u32,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn lc_preview_neighborhood_chain(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        params: *const NeighborhoodParams,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn lc_preview_area_scale(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        params: *const ScaleParams,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    #[allow(
        clippy::too_many_arguments,
        reason = "纹理子区与有界采样参数一次传入桥接"
    )]
    fn lc_preview_sample_pixels(
        session: *mut core::ffi::c_void,
        tex: *mut core::ffi::c_void,
        rx: u32,
        ry: u32,
        rw: u32,
        rh: u32,
        limit: u32,
        out: *mut f32,
        out_len: u32,
        out_slots: *mut u32,
    ) -> i32;
}

/// RAW 滤镜句柄（按源字节 + UTI 创建，跨帧复用）。
pub struct RawFilter {
    #[cfg(target_os = "macos")]
    handle: *mut core::ffi::c_void,
    #[cfg(not(target_os = "macos"))]
    handle: core::marker::PhantomData<()>,
    native_size: (u32, u32),
    native_temperature: f32,
    native_tint: f32,
}

#[allow(unsafe_code, reason = "CIRAWFilter 句柄只在预览 GPU 会话锁内使用")]
unsafe impl Send for RawFilter {}
#[allow(unsafe_code, reason = "CIRAWFilter 句柄只在预览 GPU 会话锁内使用")]
unsafe impl Sync for RawFilter {}

impl RawFilter {
    /// 以字节与 UTI 建滤镜；decoderVersion 为空/失败返回 `None`。
    #[must_use]
    pub fn create(bytes: &[u8], uti: &str) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let hint = CString::new(uti).ok()?;
            let mut status: Status = 0;
            let handle = unsafe {
                lc_raw_filter_create(bytes.as_ptr(), bytes.len(), hint.as_ptr(), &raw mut status)
            };
            if handle.is_null() || status != LC_PM_OK {
                return None;
            }
            let mut w = 0u32;
            let mut h = 0u32;
            unsafe { lc_raw_filter_native_size(handle, &raw mut w, &raw mut h) };
            let native_temperature = unsafe { lc_raw_filter_native_temperature(handle) };
            let native_tint = unsafe { lc_raw_filter_native_tint(handle) };
            if w == 0 || h == 0 || !native_temperature.is_finite() || native_temperature <= 0.0 {
                unsafe { lc_raw_filter_destroy(handle) };
                return None;
            }
            Some(Self {
                handle,
                native_size: (w, h),
                native_temperature,
                native_tint,
            })
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (bytes, uti);
            None
        }
    }

    #[must_use]
    pub const fn native_size(&self) -> (u32, u32) {
        self.native_size
    }

    #[must_use]
    pub const fn native_temperature(&self) -> f32 {
        self.native_temperature
    }

    #[must_use]
    pub const fn native_tint(&self) -> f32 {
        self.native_tint
    }
}

#[cfg(target_os = "macos")]
impl Drop for RawFilter {
    fn drop(&mut self) {
        unsafe { lc_raw_filter_destroy(self.handle) };
    }
}

/// GPU 纹理句柄（f32 线性工作纹理）。
pub struct GpuTexture {
    #[cfg(target_os = "macos")]
    handle: *mut core::ffi::c_void,
    #[cfg(not(target_os = "macos"))]
    handle: core::marker::PhantomData<()>,
    width: u32,
    height: u32,
}

#[allow(
    unsafe_code,
    reason = "MTLTexture 句柄由 Rust 所有权独占，只在会话锁内使用"
)]
unsafe impl Send for GpuTexture {}
#[allow(
    unsafe_code,
    reason = "MTLTexture 句柄由 Rust 所有权独占，只在会话锁内使用"
)]
unsafe impl Sync for GpuTexture {}

impl GpuTexture {
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// 回读 f32 子区域（纹理坐标，行序为纹理存储顺序；RAW 显影纹理需调用方按 flipY 解释）。
    #[must_use]
    pub fn read_f32(&self, x: u32, y: u32, w: u32, h: u32) -> Option<Vec<f32>> {
        if w == 0
            || h == 0
            || u64::from(x) + u64::from(w) > u64::from(self.width)
            || u64::from(y) + u64::from(h) > u64::from(self.height)
        {
            return None;
        }
        #[cfg(target_os = "macos")]
        {
            let count = usize::try_from(u64::from(w) * u64::from(h) * 4).ok()?;
            let mut out = vec![0f32; count];
            let rc =
                unsafe { lc_preview_texture_read_f32(self.handle, x, y, w, h, out.as_mut_ptr()) };
            if rc == 0 { Some(out) } else { None }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (x, y, w, h);
            None
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for GpuTexture {
    fn drop(&mut self) {
        unsafe { lc_preview_texture_destroy(self.handle) };
    }
}

/// RAW 显影请求（目标尺度/区域）。
#[derive(Debug, Clone, Copy)]
pub struct RawDevelopRequest {
    pub settings: RawSettings,
    pub scale: f32,
    /// 方向校正后网格区域 `(x, y, w, h)`；`None` 为整幅（或按 scale 缩放后的整幅）。
    pub region: Option<(u32, u32, u32, u32)>,
    pub exif_orientation: Option<u16>,
}

/// 与 `preview_metal_bridge.m` 的 `LcrColorParams` 逐字段对齐。
#[repr(C)]
#[derive(Clone, Copy)]
struct ColorParams {
    dst_width: u32,
    dst_height: u32,
    src_x: u32,
    src_y: u32,
    src_flip_y: u32,
    coord_ox: f32,
    coord_oy: f32,
    exposure_gain: f32,
    has_wb: u32,
    wb_r: f32,
    wb_g: f32,
    wb_b: f32,
    has_light: u32,
    light_brightness: f32,
    light_highlights: f32,
    light_shadows: f32,
    light_whites: f32,
    light_blacks: f32,
    has_contrast: u32,
    contrast: f32,
    has_vibrance: u32,
    vibrance: f32,
    has_saturation: u32,
    saturation: f32,
    has_luma_curve: u32,
    has_rgb_curve: u32,
    has_red_curve: u32,
    has_green_curve: u32,
    has_blue_curve: u32,
    has_lut: u32,
    lut_size: u32,
    lut_strength: f32,
    lut_interpretation: u32,
    has_mix: u32,
    mix_bands: [f32; 24],
    has_split: u32,
    split_center: f32,
    split_width: f32,
    split_softness: f32,
    split_hue_shift: f32,
    split_saturation: f32,
    split_lightness: f32,
    has_grading: u32,
    grading_bands: [f32; 12],
    grading_balance: f32,
    grading_mix: f32,
    has_mono: u32,
    mono_weights: [f32; 8],
    run_base: u32,
    run_color: u32,
    local_count: u32,
}

/// 与 `preview_metal_bridge.m` 的 `LcrNeighborhoodParams` 逐字段对齐。
#[repr(C)]
#[derive(Clone, Copy)]
struct NeighborhoodParams {
    width: u32,
    height: u32,
    has_denoise: u32,
    denoise: f32,
    has_dehaze: u32,
    dehaze: f32,
    has_clarity: u32,
    clarity: f32,
    has_texture: u32,
    texture: f32,
    has_sharpen: u32,
    sharpen: f32,
}

/// 与 `preview_metal_bridge.m` 的 `LcrLocalRegion` 逐字段对齐。
#[repr(C)]
#[derive(Clone, Copy)]
struct LocalRegion {
    kind: u32,
    a_x: f32,
    a_y: f32,
    b_x: f32,
    b_y: f32,
    feather: f32,
    ev: f32,
    highlights: f32,
    shadows: f32,
}

/// 与 `preview_metal_bridge.m` 的 `LcrScaleParams` 逐字段对齐。
#[repr(C)]
#[derive(Clone, Copy)]
struct ScaleParams {
    src_x: u32,
    src_y: u32,
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
}

const LUT_SLOTS: usize = 5;
const LUT_LEN: usize = 4097;

struct ChainBuffers {
    params: ColorParams,
    luts: Vec<f32>,
    locals: Vec<LocalRegion>,
    lut_samples: Vec<f32>,
    lut_size: u32,
}

#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "颜色链参数块按 Metal 结构一次性装填，集中在一处便于与桥接逐字段核对"
)]
fn build_chain_buffers(
    chain: &ColorChain,
    dst_w: u32,
    dst_h: u32,
    src_x: u32,
    src_y: u32,
    flip_y: bool,
    coord_ox: f32,
    coord_oy: f32,
) -> Option<ChainBuffers> {
    let mut luts = vec![0.0f32; LUT_SLOTS * LUT_LEN];
    let mut fill = |slot: usize, values: &[f32]| -> Option<()> {
        if values.len() != LUT_LEN {
            return None;
        }
        let start = slot * LUT_LEN;
        luts[start..start + LUT_LEN].copy_from_slice(values);
        Some(())
    };
    if let Some(values) = chain.luma_curve.as_deref() {
        fill(0, values)?;
    }
    for (slot, curve) in chain.curves.iter().enumerate() {
        if let Some(values) = curve.as_deref() {
            fill(1 + slot, values)?;
        }
    }
    let wb = chain.white_balance;
    let light = chain.light;
    let vibrance = chain.vibrance.map_or(0.0, |v| v.vibrance);
    let saturation = chain.saturation.map_or(0.0, |s| s.saturation);
    let mut mix_bands = [0.0f32; 24];
    if let Some(bands) = chain.mix {
        for (index, band) in bands.iter().enumerate() {
            let start = index * 3;
            mix_bands[start..start + 3].copy_from_slice(band);
        }
    }
    let mut grading_bands = [0.0f32; 12];
    let (grading_balance, grading_mix) = if let Some((bands, balance, mix)) = chain.grading {
        for (index, band) in bands.iter().enumerate() {
            let start = index * 3;
            grading_bands[start..start + 3].copy_from_slice(band);
        }
        (balance, mix)
    } else {
        (0.0, 0.0)
    };
    let mut mono_weights = [0.0f32; 8];
    if let Some(weights) = chain.mono {
        mono_weights.copy_from_slice(&weights);
    }
    let split = chain.split.unwrap_or([0.0; 6]);
    let mut lut_samples = Vec::new();
    let mut lut_size = 0u32;
    if let Some(lut) = chain.local_lut.as_ref() {
        let points = u64::from(lut.size)
            .checked_mul(u64::from(lut.size))
            .and_then(|v| v.checked_mul(u64::from(lut.size)))
            .and_then(|v| v.checked_mul(3))
            .ok_or(0)
            .ok()?;
        if lut.size < 2 || u64::try_from(lut.samples.len()).ok()? != points {
            return None;
        }
        lut_size = lut.size;
        lut_samples.clone_from(&lut.samples);
    }
    let locals: Vec<LocalRegion> = chain
        .locals
        .iter()
        .map(|local| match local.shape {
            ColorChainLocalShape::Linear {
                start_x,
                start_y,
                end_x,
                end_y,
            } => LocalRegion {
                kind: 0,
                a_x: start_x,
                a_y: start_y,
                b_x: end_x,
                b_y: end_y,
                feather: 0.0,
                ev: local.ev,
                highlights: local.highlights,
                shadows: local.shadows,
            },
            ColorChainLocalShape::Radial {
                center_x,
                center_y,
                radius_x,
                radius_y,
                feather,
            } => LocalRegion {
                kind: 1,
                a_x: center_x,
                a_y: center_y,
                b_x: radius_x,
                b_y: radius_y,
                feather,
                ev: local.ev,
                highlights: local.highlights,
                shadows: local.shadows,
            },
        })
        .collect();
    let params = ColorParams {
        dst_width: dst_w,
        dst_height: dst_h,
        src_x,
        src_y,
        src_flip_y: u32::from(flip_y),
        coord_ox,
        coord_oy,
        exposure_gain: chain.exposure_gain,
        has_wb: u32::from(wb.is_some()),
        wb_r: wb.map_or(1.0, |w| w[0]),
        wb_g: wb.map_or(1.0, |w| w[1]),
        wb_b: wb.map_or(1.0, |w| w[2]),
        has_light: u32::from(light.is_some()),
        light_brightness: light.map_or(0.0, |l| l.brightness),
        light_highlights: light.map_or(0.0, |l| l.highlights),
        light_shadows: light.map_or(0.0, |l| l.shadows),
        light_whites: light.map_or(0.0, |l| l.whites),
        light_blacks: light.map_or(0.0, |l| l.blacks),
        has_contrast: u32::from(chain.contrast.is_some()),
        contrast: chain.contrast.map_or(0.0, |c| c.contrast),
        has_vibrance: u32::from(chain.vibrance.is_some()),
        vibrance,
        has_saturation: u32::from(chain.saturation.is_some()),
        saturation,
        has_luma_curve: u32::from(chain.luma_curve.is_some()),
        has_rgb_curve: u32::from(chain.curves[0].is_some()),
        has_red_curve: u32::from(chain.curves[1].is_some()),
        has_green_curve: u32::from(chain.curves[2].is_some()),
        has_blue_curve: u32::from(chain.curves[3].is_some()),
        has_lut: u32::from(chain.local_lut.is_some()),
        lut_size,
        lut_strength: chain
            .local_lut
            .as_ref()
            .map_or(0.0, |lut| f32::from(lut.strength_percent) / 100.0),
        lut_interpretation: u32::from(chain.local_lut.as_ref().map_or(0, |lut| lut.interpretation)),
        has_mix: u32::from(chain.mix.is_some()),
        mix_bands,
        has_split: u32::from(chain.split.is_some()),
        split_center: split[0],
        split_width: split[1],
        split_softness: split[2],
        split_hue_shift: split[3],
        split_saturation: split[4],
        split_lightness: split[5],
        has_grading: u32::from(chain.grading.is_some()),
        grading_bands,
        grading_balance,
        grading_mix,
        has_mono: u32::from(chain.mono.is_some()),
        mono_weights,
        run_base: 1,
        run_color: 1,
        local_count: u32::try_from(locals.len()).ok()?,
    };
    Some(ChainBuffers {
        params,
        luts,
        locals,
        lut_samples,
        lut_size,
    })
}

/// GPU 已完成 sRGB 显示编码与有界直方图采样的小结果（不回读整幅线性 f32）。
#[derive(Debug, Clone)]
pub struct FastPreview {
    pub width: u32,
    pub height: u32,
    /// RGBA8 sRGB（Keep alpha，与 `lumicraft_io::to_srgb8` 同口径）。
    pub rgba: Vec<u8>,
    pub opaque: bool,
    pub histogram: lumicraft_core::HistogramStats,
}

#[allow(
    clippy::large_enum_variant,
    reason = "两条输出路径互斥，返回前立即拆包；不为对齐尺寸额外装箱"
)]
enum PreviewOutput {
    Image(WorkingImage),
    Fast(FastPreview),
}

/// 跨帧复用的预览 GPU 会话（设备/队列/CIContext 共享）。内部串行。
pub struct PreviewGpu {
    #[cfg(target_os = "macos")]
    inner: Mutex<Option<Session>>,
    /// 服务资源预算；缓存底图与临时上载纹理按 `Work` 分项持租，不足时回退 CPU 路径。
    budget: Option<Arc<ResourceBudget>>,
}

#[cfg(target_os = "macos")]
struct Session {
    handle: *mut core::ffi::c_void,
    /// RAW 滤镜缓存（按内容身份键定；保留至多两个）。
    raw_filters: Vec<(String, RawFilter)>,
    /// 上传底图纹理缓存（按底图键定；总字节超限或超过三条时先淘汰最旧），每条携带 GPU 内存租约。
    textures: Vec<(String, GpuTexture, Option<BudgetLease>)>,
    budget: Option<Arc<ResourceBudget>>,
}

#[cfg(target_os = "macos")]
const MAX_TEXTURE_CACHE_BYTES: u64 = 1024 * 1024 * 1024;

#[cfg(target_os = "macos")]
impl Drop for Session {
    fn drop(&mut self) {
        unsafe { lc_preview_destroy(self.handle) };
    }
}

// SAFETY: 会话句柄只在 Mutex 内访问；Metal/CIContext 支持跨线程但本模块串行化。
#[allow(unsafe_code, reason = "会话句柄只在 Mutex 内访问")]
unsafe impl Send for Session {}

impl Default for PreviewGpu {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for PreviewGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewGpu").finish_non_exhaustive()
    }
}

#[cfg(target_os = "macos")]
fn upload_texture(session: *mut core::ffi::c_void, image: &WorkingImage) -> Option<GpuTexture> {
    let width = image.width();
    let height = image.height();
    let stride = u32::try_from(image.stride()).ok()?;
    let mut status: Status = 0;
    let handle = unsafe {
        lc_preview_texture_upload_f32(
            session,
            image.as_slice().as_ptr(),
            width,
            height,
            stride,
            &raw mut status,
        )
    };
    if handle.is_null() || status != LC_PM_OK {
        if !handle.is_null() {
            unsafe { lc_preview_texture_destroy(handle) };
        }
        return None;
    }
    Some(GpuTexture {
        handle,
        width,
        height,
    })
}

#[cfg(target_os = "macos")]
fn develop_texture_with(
    session: *mut core::ffi::c_void,
    filter: *mut core::ffi::c_void,
    native_temperature: f32,
    native_tint: f32,
    request: &RawDevelopRequest,
) -> Option<GpuTexture> {
    let (neutral_temperature, neutral_tint) = neutral_targets(
        lumicraft_io::RawNeutral {
            temperature: native_temperature,
            tint: native_tint,
        },
        &request.settings,
    )
    .ok()?;
    let develop = request.settings.develop;
    let unit = |percent: u8| f32::from(percent) / f32::from(lumicraft_core::RAW_STRENGTH_MAX);
    let (rx, ry, rw, rh) = request.region.unwrap_or((0, 0, 0, 0));
    let params = DevelopParams {
        exposure: request.settings.exposure_ev,
        neutral_temperature,
        neutral_tint,
        scale: request.scale,
        region_x: rx,
        region_y: ry,
        region_w: rw,
        region_h: rh,
        orientation: u32::from(request.exif_orientation.unwrap_or(0)),
        highlight_recovery: u32::from(develop.is_some_and(|d| d.highlight_recovery)),
        luminance_denoise: develop.map_or(0.0, |d| unit(d.luminance_denoise)),
        color_denoise: develop.map_or(0.0, |d| unit(d.color_denoise)),
        sharpness: develop.map_or(0.0, |d| unit(d.sharpen)),
        lens_correction: u32::from(develop.is_some_and(|d| d.distortion_correction)),
        has_develop: u32::from(develop.is_some()),
    };
    let mut status: Status = 0;
    let mut out_w = 0u32;
    let mut out_h = 0u32;
    let handle = unsafe {
        lc_raw_develop_texture(
            session,
            filter,
            &raw const params,
            &raw mut out_w,
            &raw mut out_h,
            &raw mut status,
        )
    };
    if handle.is_null() || status != LC_PM_OK || out_w == 0 || out_h == 0 {
        if !handle.is_null() {
            unsafe { lc_preview_texture_destroy(handle) };
        }
        return None;
    }
    Some(GpuTexture {
        handle,
        width: out_w,
        height: out_h,
    })
}

impl PreviewGpu {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            inner: Mutex::new(None),
            budget: None,
        }
    }

    /// 绑定服务资源预算（常驻纹理与临时上载持有 `Work` 租约，服务释放时归还）。
    #[must_use]
    pub fn with_budget(budget: Arc<ResourceBudget>) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            inner: Mutex::new(None),
            budget: Some(budget),
        }
    }

    #[cfg(target_os = "macos")]
    fn with_session<R>(&self, f: impl FnOnce(&mut Session) -> R) -> Option<R> {
        let mut guard = self.inner.lock().ok()?;
        if guard.is_none() {
            let mut status: Status = 0;
            let handle = unsafe { lc_preview_create(&raw mut status) };
            if handle.is_null() || status != LC_PM_OK {
                return None;
            }
            *guard = Some(Session {
                handle,
                raw_filters: Vec::new(),
                textures: Vec::new(),
                budget: self.budget.clone(),
            });
        }
        let session = guard.as_mut()?;
        Some(f(session))
    }

    /// RAW 显影到新的 f32 纹理；成功返回 `(纹理, (宽, 高))`。
    #[must_use]
    pub fn develop_raw(
        &self,
        filter: &RawFilter,
        request: &RawDevelopRequest,
    ) -> Option<GpuTexture> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (filter, request);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                develop_texture_with(
                    session.handle,
                    filter.handle,
                    filter.native_temperature,
                    filter.native_tint,
                    request,
                )
            })?
        }
    }

    /// 上传普通图底图（线性 f32 RGBA）为常驻纹理。
    #[must_use]
    pub fn upload_f32(&self, image: &WorkingImage) -> Option<GpuTexture> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = image;
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| upload_texture(session.handle, image))?
        }
    }

    /// f32 纹理 → RGBA8 sRGB（Keep alpha；与 `to_srgb8` 同字节规则），用于显示结果核对。
    #[must_use]
    pub fn to_srgb8(&self, texture: &GpuTexture) -> Option<Vec<u8>> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = texture;
            None
        }
        #[cfg(target_os = "macos")]
        {
            let count =
                usize::try_from(u64::from(texture.width) * u64::from(texture.height) * 4).ok()?;
            self.with_session(|session| {
                let mut out = vec![0u8; count];
                let rc = unsafe {
                    lc_preview_texture_to_srgb8(session.handle, texture.handle, out.as_mut_ptr())
                };
                if rc == 0 { Some(out) } else { None }
            })?
        }
    }

    /// 在缓存的普通图/适窗底图上执行完整颜色链；输出为同尺寸 `WorkingImage`。
    ///
    /// `cache_key` 非空时底图纹理跨帧复用（键须包含内容身份与尺寸）；空时每帧临时上传。
    #[must_use]
    pub fn chain_on_image(
        &self,
        cache_key: Option<&str>,
        src: &WorkingImage,
        chain: &ColorChain,
    ) -> Option<WorkingImage> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (cache_key, src, chain);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_image(session, cache_key, src, chain)?;
                match finish_output(session.handle, tex, false, None)? {
                    PreviewOutput::Image(image) => Some(image),
                    PreviewOutput::Fast(_) => None,
                }
            })?
        }
    }

    /// 同 [`Self::chain_on_image`]，但只在 GPU 上完成 sRGB RGBA8 编码与有界直方图采样。
    #[must_use]
    pub fn preview_on_image(
        &self,
        cache_key: Option<&str>,
        src: &WorkingImage,
        chain: &ColorChain,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (cache_key, src, chain);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_image(session, cache_key, src, chain)?;
                match finish_output(session.handle, tex, true, None)? {
                    PreviewOutput::Fast(fast) => Some(fast),
                    PreviewOutput::Image(_) => None,
                }
            })?
        }
    }

    /// 从缓存的普通图全尺寸底图读取 `region=(x,y,w,h)` 子区执行完整颜色链。
    ///
    /// 局部调整权重按源坐标（`region.x + x + 0.5`, `region.y + y + 0.5`）求值。
    #[must_use]
    pub fn chain_on_region(
        &self,
        base_key: &str,
        base: &WorkingImage,
        region: (u32, u32, u32, u32),
        chain: &ColorChain,
    ) -> Option<WorkingImage> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (base_key, base, region, chain);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_region(session, base_key, base, region, chain)?;
                match finish_output(session.handle, tex, false, None)? {
                    PreviewOutput::Image(image) => Some(image),
                    PreviewOutput::Fast(_) => None,
                }
            })?
        }
    }

    /// 同 [`Self::chain_on_region`]，但返回 GPU 完成的 sRGB RGBA8 与直方图小结果。
    #[must_use]
    pub fn preview_on_region(
        &self,
        base_key: &str,
        base: &WorkingImage,
        region: (u32, u32, u32, u32),
        chain: &ColorChain,
        visible: Option<(u32, u32, u32, u32)>,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (base_key, base, region, chain, visible);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_region(session, base_key, base, region, chain)?;
                match finish_output(session.handle, tex, true, visible)? {
                    PreviewOutput::Fast(fast) => Some(fast),
                    PreviewOutput::Image(_) => None,
                }
            })?
        }
    }

    /// RAW 显影到 GPU 纹理后直接执行完整颜色链（同设备/队列；滤镜按 `filter_key` 跨帧复用）。
    ///
    /// `coord_offset=(x,y)` 是局部调整权重坐标的源偏移（整幅/适窗为 0，区域为区域原点）。
    #[must_use]
    pub fn chain_on_raw(
        &self,
        filter_key: &str,
        bytes: &[u8],
        uti: &str,
        request: &RawDevelopRequest,
        chain: &ColorChain,
        coord_offset: (f32, f32),
    ) -> Option<WorkingImage> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (filter_key, bytes, uti, request, chain, coord_offset);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_raw(
                    session,
                    filter_key,
                    bytes,
                    uti,
                    request,
                    chain,
                    coord_offset,
                )?;
                match finish_output(session.handle, tex, false, None)? {
                    PreviewOutput::Image(image) => Some(image),
                    PreviewOutput::Fast(_) => None,
                }
            })?
        }
    }

    /// 同 [`Self::chain_on_raw`]，但返回 GPU 完成的 sRGB RGBA8 与直方图小结果。
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "RAW 显影请求/链/偏移/可见子区一次传入"
    )]
    pub fn preview_on_raw(
        &self,
        filter_key: &str,
        bytes: &[u8],
        uti: &str,
        request: &RawDevelopRequest,
        chain: &ColorChain,
        coord_offset: (f32, f32),
        visible: Option<(u32, u32, u32, u32)>,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                filter_key,
                bytes,
                uti,
                request,
                chain,
                coord_offset,
                visible,
            );
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_raw(
                    session,
                    filter_key,
                    bytes,
                    uti,
                    request,
                    chain,
                    coord_offset,
                )?;
                match finish_output(session.handle, tex, true, visible)? {
                    PreviewOutput::Fast(fast) => Some(fast),
                    PreviewOutput::Image(_) => None,
                }
            })?
        }
    }

    /// 普通图：从缓存全尺寸底图取 `expanded` 源矩形执行颜色链/邻域，再对其中 `window`
    /// 区域按面积权重缩放到 `(out_w, out_h)`（自定倍率候选）。
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "源/窗口/输出/链上下文一次传入，避免中间结构漂移"
    )]
    pub fn chain_on_region_scaled(
        &self,
        base_key: &str,
        base: &WorkingImage,
        expanded: (u32, u32, u32, u32),
        window: (u32, u32, u32, u32),
        out_w: u32,
        out_h: u32,
        chain: &ColorChain,
    ) -> Option<WorkingImage> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (base_key, base, expanded, window, out_w, out_h, chain);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_region_scaled(
                    session, base_key, base, expanded, window, out_w, out_h, chain,
                )?;
                match finish_output(session.handle, tex, false, None)? {
                    PreviewOutput::Image(image) => Some(image),
                    PreviewOutput::Fast(_) => None,
                }
            })?
        }
    }

    /// 同 [`Self::chain_on_region_scaled`]，但返回 GPU 完成的 sRGB RGBA8 与直方图小结果。
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "源/窗口/输出/链上下文一次传入，避免中间结构漂移"
    )]
    pub fn preview_on_region_scaled(
        &self,
        base_key: &str,
        base: &WorkingImage,
        expanded: (u32, u32, u32, u32),
        window: (u32, u32, u32, u32),
        out_w: u32,
        out_h: u32,
        chain: &ColorChain,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (base_key, base, expanded, window, out_w, out_h, chain);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_region_scaled(
                    session, base_key, base, expanded, window, out_w, out_h, chain,
                )?;
                match finish_output(session.handle, tex, true, None)? {
                    PreviewOutput::Fast(fast) => Some(fast),
                    PreviewOutput::Image(_) => None,
                }
            })?
        }
    }

    /// RAW：按 `expanded` 区域显影到纹理后执行颜色链/邻域，再对其中 `window` 区域面积缩放到输出尺寸。
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "RAW 显影请求/窗口/输出/链上下文一次传入"
    )]
    pub fn chain_on_raw_scaled(
        &self,
        filter_key: &str,
        bytes: &[u8],
        uti: &str,
        request: &RawDevelopRequest,
        chain: &ColorChain,
        coord_offset: (f32, f32),
        window: (u32, u32, u32, u32),
        out_w: u32,
        out_h: u32,
    ) -> Option<WorkingImage> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                filter_key,
                bytes,
                uti,
                request,
                chain,
                coord_offset,
                window,
                out_w,
                out_h,
            );
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_raw_scaled(
                    session,
                    filter_key,
                    bytes,
                    uti,
                    request,
                    chain,
                    coord_offset,
                    window,
                    out_w,
                    out_h,
                )?;
                match finish_output(session.handle, tex, false, None)? {
                    PreviewOutput::Image(image) => Some(image),
                    PreviewOutput::Fast(_) => None,
                }
            })?
        }
    }

    /// 同 [`Self::chain_on_raw_scaled`]，但返回 GPU 完成的 sRGB RGBA8 与直方图小结果。
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "RAW 显影请求/窗口/输出/链上下文一次传入"
    )]
    pub fn preview_on_raw_scaled(
        &self,
        filter_key: &str,
        bytes: &[u8],
        uti: &str,
        request: &RawDevelopRequest,
        chain: &ColorChain,
        coord_offset: (f32, f32),
        window: (u32, u32, u32, u32),
        out_w: u32,
        out_h: u32,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                filter_key,
                bytes,
                uti,
                request,
                chain,
                coord_offset,
                window,
                out_w,
                out_h,
            );
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let tex = final_texture_raw_scaled(
                    session,
                    filter_key,
                    bytes,
                    uti,
                    request,
                    chain,
                    coord_offset,
                    window,
                    out_w,
                    out_h,
                )?;
                match finish_output(session.handle, tex, true, None)? {
                    PreviewOutput::Fast(fast) => Some(fast),
                    PreviewOutput::Image(_) => None,
                }
            })?
        }
    }
}

/// 尽力为 GPU 缓存/临时纹理申请 `Work` 租约（预算不足时不强占，也不阻塞候选降级）。
#[cfg(target_os = "macos")]
fn reserve_gpu_bytes(session: &Session, bytes: u64) -> Option<BudgetLease> {
    session
        .budget
        .as_ref()
        .and_then(|budget| budget.try_acquire(BudgetKind::Work, bytes).ok())
}

#[cfg(target_os = "macos")]
fn acquire_cached_texture(
    session: &mut Session,
    key: &str,
    image: &WorkingImage,
) -> Option<*mut core::ffi::c_void> {
    if let Some(pos) = session.textures.iter().position(|(k, t, _)| {
        k == key && t.width() == image.width() && t.height() == image.height()
    }) {
        return Some(session.textures[pos].1.handle);
    }
    let bytes = u64::from(image.width()) * u64::from(image.height()) * 16;
    let lease = reserve_gpu_bytes(session, bytes);
    let tex = upload_texture(session.handle, image)?;
    let mut total: u64 = session
        .textures
        .iter()
        .map(|(_, t, _)| u64::from(t.width()) * u64::from(t.height()) * 16)
        .sum();
    while (!session.textures.is_empty())
        && (total.saturating_add(bytes) > MAX_TEXTURE_CACHE_BYTES || session.textures.len() >= 3)
    {
        if let Some((_, old, _)) = session.textures.first() {
            total = total.saturating_sub(u64::from(old.width()) * u64::from(old.height()) * 16);
        }
        session.textures.remove(0);
    }
    session.textures.push((key.to_string(), tex, lease));
    session.textures.last().map(|(_, t, _)| t.handle)
}

#[cfg(target_os = "macos")]
fn acquire_raw_filter(
    session: &mut Session,
    key: &str,
    bytes: &[u8],
    uti: &str,
) -> Option<(*mut core::ffi::c_void, f32, f32)> {
    if let Some(pos) = session.raw_filters.iter().position(|(k, _)| k == key) {
        let filter = &session.raw_filters[pos].1;
        return Some((filter.handle, filter.native_temperature, filter.native_tint));
    }
    let filter = RawFilter::create(bytes, uti)?;
    let info = (filter.handle, filter.native_temperature, filter.native_tint);
    if session.raw_filters.len() >= 2 {
        session.raw_filters.remove(0);
    }
    session.raw_filters.push((key.to_string(), filter));
    Some(info)
}

#[cfg(target_os = "macos")]
fn finalize_fast(
    session_handle: *mut core::ffi::c_void,
    texture: &GpuTexture,
    crop: Option<(u32, u32, u32, u32)>,
) -> Option<FastPreview> {
    let (tw, th) = (texture.width, texture.height);
    let (cx, cy, cw, ch) = crop.unwrap_or((0, 0, tw, th));
    if cw == 0
        || ch == 0
        || u64::from(cx) + u64::from(cw) > u64::from(tw)
        || u64::from(cy) + u64::from(ch) > u64::from(th)
    {
        return None;
    }
    let full_count = usize::try_from(u64::from(tw) * u64::from(th) * 4).ok()?;
    let mut full = vec![0u8; full_count];
    let rc =
        unsafe { lc_preview_texture_to_srgb8(session_handle, texture.handle, full.as_mut_ptr()) };
    if rc != 0 {
        return None;
    }
    let rgba = if crop.is_none() {
        full
    } else {
        let row = usize::try_from(u64::from(cw) * 4).ok()?;
        let mut out = Vec::with_capacity(row.checked_mul(usize::try_from(ch).ok()?)?);
        for y in 0..ch {
            let start = ((usize::try_from(cy + y).ok()? * usize::try_from(tw).ok()?)
                + usize::try_from(cx).ok()?)
                * 4;
            out.extend_from_slice(full.get(start..start + row)?);
        }
        out
    };
    let opaque = rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255);
    let limit = lumicraft_core::histogram::DEFAULT_SAMPLE_LIMIT;
    let limit_u32 = u32::try_from(limit).ok()?;
    let pixels = u64::from(cw) * u64::from(ch);
    let stride = (pixels / limit.max(1) + 1).max(1);
    let slots = pixels.div_ceil(stride);
    let slots_usize = usize::try_from(slots).ok()?;
    let mut samples = vec![0f32; slots_usize.checked_mul(4)?];
    let out_len = u32::try_from(samples.len()).ok()?;
    let mut out_slots = 0u32;
    let rc = unsafe {
        lc_preview_sample_pixels(
            session_handle,
            texture.handle,
            cx,
            cy,
            cw,
            ch,
            limit_u32,
            samples.as_mut_ptr(),
            out_len,
            &raw mut out_slots,
        )
    };
    if rc != 0 || usize::try_from(out_slots).ok()? != slots_usize {
        return None;
    }
    let histogram = lumicraft_core::histogram::accumulate_compacted(cw, ch, limit, &samples);
    Some(FastPreview {
        width: cw,
        height: ch,
        rgba,
        opaque,
        histogram,
    })
}

#[cfg(target_os = "macos")]
fn finish_output(
    session_handle: *mut core::ffi::c_void,
    texture: GpuTexture,
    fast: bool,
    crop: Option<(u32, u32, u32, u32)>,
) -> Option<PreviewOutput> {
    if fast {
        let out = finalize_fast(session_handle, &texture, crop)?;
        drop(texture);
        Some(PreviewOutput::Fast(out))
    } else {
        Some(PreviewOutput::Image(read_texture_to_image(texture)?))
    }
}

#[cfg(target_os = "macos")]
fn final_texture_image(
    session: &mut Session,
    cache_key: Option<&str>,
    src: &WorkingImage,
    chain: &ColorChain,
) -> Option<GpuTexture> {
    let buffers = build_chain_buffers(chain, src.width(), src.height(), 0, 0, false, 0.0, 0.0)?;
    let session_handle = session.handle;
    if let Some(key) = cache_key {
        let handle = acquire_cached_texture(session, key, src)?;
        run_chain_staged_texture(
            session_handle,
            handle,
            &buffers,
            chain,
            src.width(),
            src.height(),
        )
    } else {
        let temp_bytes = u64::from(src.width()) * u64::from(src.height()) * 16;
        let temp_lease = reserve_gpu_bytes(session, temp_bytes);
        let temp = upload_texture(session_handle, src)?;
        let out = run_chain_staged_texture(
            session_handle,
            temp.handle,
            &buffers,
            chain,
            src.width(),
            src.height(),
        );
        drop(temp);
        drop(temp_lease);
        out
    }
}

#[cfg(target_os = "macos")]
fn final_texture_region(
    session: &mut Session,
    base_key: &str,
    base: &WorkingImage,
    region: (u32, u32, u32, u32),
    chain: &ColorChain,
) -> Option<GpuTexture> {
    let (rx, ry, rw, rh) = region;
    if rw == 0
        || rh == 0
        || u64::from(rx) + u64::from(rw) > u64::from(base.width())
        || u64::from(ry) + u64::from(rh) > u64::from(base.height())
    {
        return None;
    }
    let buffers = build_chain_buffers(chain, rw, rh, rx, ry, false, rx as f32, ry as f32)?;
    let session_handle = session.handle;
    let handle = acquire_cached_texture(session, base_key, base)?;
    run_chain_staged_texture(session_handle, handle, &buffers, chain, rw, rh)
}

#[cfg(target_os = "macos")]
fn final_texture_raw(
    session: &mut Session,
    filter_key: &str,
    bytes: &[u8],
    uti: &str,
    request: &RawDevelopRequest,
    chain: &ColorChain,
    coord_offset: (f32, f32),
) -> Option<GpuTexture> {
    let session_handle = session.handle;
    let (filter_handle, native_temperature, native_tint) =
        acquire_raw_filter(session, filter_key, bytes, uti)?;
    let developed = develop_texture_with(
        session_handle,
        filter_handle,
        native_temperature,
        native_tint,
        request,
    )?;
    let (w, h) = (developed.width(), developed.height());
    let buffers = build_chain_buffers(chain, w, h, 0, 0, true, coord_offset.0, coord_offset.1)?;
    let out = run_chain_staged_texture(session_handle, developed.handle, &buffers, chain, w, h);
    drop(developed);
    out
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments, reason = "源/窗口/输出/链上下文一次传入")]
fn final_texture_region_scaled(
    session: &mut Session,
    base_key: &str,
    base: &WorkingImage,
    expanded: (u32, u32, u32, u32),
    window: (u32, u32, u32, u32),
    out_w: u32,
    out_h: u32,
    chain: &ColorChain,
) -> Option<GpuTexture> {
    let (ex, ey, ew, eh) = expanded;
    if ew == 0
        || eh == 0
        || out_w == 0
        || out_h == 0
        || u64::from(ex) + u64::from(ew) > u64::from(base.width())
        || u64::from(ey) + u64::from(eh) > u64::from(base.height())
    {
        return None;
    }
    let buffers = build_chain_buffers(chain, ew, eh, ex, ey, false, ex as f32, ey as f32)?;
    let session_handle = session.handle;
    let src_handle = acquire_cached_texture(session, base_key, base)?;
    let staged = run_chain_staged_texture(session_handle, src_handle, &buffers, chain, ew, eh)?;
    let scaled = area_scale_texture(
        session_handle,
        &staged,
        window.0,
        window.1,
        window.2,
        window.3,
        out_w,
        out_h,
    );
    drop(staged);
    scaled
}

#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_arguments,
    reason = "RAW 显影请求/窗口/输出/链上下文一次传入"
)]
fn final_texture_raw_scaled(
    session: &mut Session,
    filter_key: &str,
    bytes: &[u8],
    uti: &str,
    request: &RawDevelopRequest,
    chain: &ColorChain,
    coord_offset: (f32, f32),
    window: (u32, u32, u32, u32),
    out_w: u32,
    out_h: u32,
) -> Option<GpuTexture> {
    let session_handle = session.handle;
    let (filter_handle, native_temperature, native_tint) =
        acquire_raw_filter(session, filter_key, bytes, uti)?;
    let developed = develop_texture_with(
        session_handle,
        filter_handle,
        native_temperature,
        native_tint,
        request,
    )?;
    let (w, h) = (developed.width(), developed.height());
    let buffers = build_chain_buffers(chain, w, h, 0, 0, true, coord_offset.0, coord_offset.1)?;
    let staged = run_chain_staged_texture(session_handle, developed.handle, &buffers, chain, w, h);
    drop(developed);
    let staged = staged?;
    let scaled = area_scale_texture(
        session_handle,
        &staged,
        window.0,
        window.1,
        window.2,
        window.3,
        out_w,
        out_h,
    );
    drop(staged);
    scaled
}

#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_arguments,
    reason = "参数块、曲线表、局部表与 3D LUT 一次传入桥接"
)]
fn color_kernel_texture(
    session_handle: *mut core::ffi::c_void,
    src_handle: *mut core::ffi::c_void,
    params: &ColorParams,
    luts: &[f32],
    locals: &[LocalRegion],
    lut_samples: &[f32],
    lut_size: u32,
    dst_w: u32,
    dst_h: u32,
) -> Option<GpuTexture> {
    let mut out_handle: *mut core::ffi::c_void = std::ptr::null_mut();
    let local_count = u32::try_from(locals.len()).ok()?;
    let rc = unsafe {
        lc_preview_color_chain(
            session_handle,
            src_handle,
            params,
            luts.as_ptr(),
            locals.as_ptr(),
            local_count,
            lut_samples.as_ptr(),
            lut_size,
            dst_w,
            dst_h,
            &raw mut out_handle,
        )
    };
    if rc != 0 || out_handle.is_null() {
        if !out_handle.is_null() {
            unsafe { lc_preview_texture_destroy(out_handle) };
        }
        return None;
    }
    Some(GpuTexture {
        handle: out_handle,
        width: dst_w,
        height: dst_h,
    })
}

#[cfg(target_os = "macos")]
fn read_texture_to_image(texture: GpuTexture) -> Option<WorkingImage> {
    let (w, h) = (texture.width, texture.height);
    let data = texture.read_f32(0, 0, w, h)?;
    drop(texture);
    let stride = usize::try_from(u64::from(w) * 4).ok()?;
    WorkingImage::from_samples(w, h, stride, data).ok()
}

#[cfg(target_os = "macos")]
fn run_chain_staged_texture(
    session_handle: *mut core::ffi::c_void,
    src_handle: *mut core::ffi::c_void,
    buffers: &ChainBuffers,
    chain: &ColorChain,
    dst_w: u32,
    dst_h: u32,
) -> Option<GpuTexture> {
    COLOR_CHAIN_RUNS.fetch_add(1, Ordering::Relaxed);
    let Some(ops) = chain.neighborhood else {
        return color_kernel_texture(
            session_handle,
            src_handle,
            &buffers.params,
            &buffers.luts,
            &buffers.locals,
            &buffers.lut_samples,
            buffers.lut_size,
            dst_w,
            dst_h,
        );
    };
    if ops.is_identity() {
        return color_kernel_texture(
            session_handle,
            src_handle,
            &buffers.params,
            &buffers.luts,
            &buffers.locals,
            &buffers.lut_samples,
            buffers.lut_size,
            dst_w,
            dst_h,
        );
    }
    // CPU 顺序：点算子（基础光色）→ 邻域 → 曲线/混色/分色/分级/黑白/局部。
    let mut base_params = buffers.params;
    base_params.run_base = 1;
    base_params.run_color = 0;
    base_params.local_count = 0;
    let base_tex = color_kernel_texture(
        session_handle,
        src_handle,
        &base_params,
        &buffers.luts,
        &[],
        &[],
        0,
        dst_w,
        dst_h,
    )?;
    let nb_params = NeighborhoodParams {
        width: dst_w,
        height: dst_h,
        has_denoise: u32::from(ops.denoise != 0.0),
        denoise: ops.denoise,
        has_dehaze: u32::from(ops.dehaze != 0.0),
        dehaze: ops.dehaze,
        has_clarity: u32::from(ops.clarity != 0.0),
        clarity: ops.clarity,
        has_texture: u32::from(ops.texture != 0.0),
        texture: ops.texture,
        has_sharpen: u32::from(ops.sharpen != 0.0),
        sharpen: ops.sharpen,
    };
    let mut nb_handle: *mut core::ffi::c_void = std::ptr::null_mut();
    NEIGHBORHOOD_RUNS.fetch_add(1, Ordering::Relaxed);
    let rc = unsafe {
        lc_preview_neighborhood_chain(
            session_handle,
            base_tex.handle,
            &raw const nb_params,
            &raw mut nb_handle,
        )
    };
    drop(base_tex);
    if rc != 0 || nb_handle.is_null() {
        if !nb_handle.is_null() {
            unsafe { lc_preview_texture_destroy(nb_handle) };
        }
        return None;
    }
    let nb_tex = GpuTexture {
        handle: nb_handle,
        width: dst_w,
        height: dst_h,
    };
    let mut color_params = buffers.params;
    color_params.run_base = 0;
    color_params.run_color = 1;
    // 邻域输出已是目标尺寸、位图行序的独立纹理：颜色段不再按源偏移/翻转取值。
    color_params.src_x = 0;
    color_params.src_y = 0;
    color_params.src_flip_y = 0;
    color_params.local_count = u32::try_from(buffers.locals.len()).ok()?;
    let final_tex = color_kernel_texture(
        session_handle,
        nb_tex.handle,
        &color_params,
        &buffers.luts,
        &buffers.locals,
        &buffers.lut_samples,
        buffers.lut_size,
        dst_w,
        dst_h,
    );
    drop(nb_tex);
    final_tex
}

#[cfg(target_os = "macos")]
#[allow(clippy::too_many_arguments, reason = "窗口坐标与输出尺寸一次传入")]
fn area_scale_texture(
    session_handle: *mut core::ffi::c_void,
    src: &GpuTexture,
    window_x: u32,
    window_y: u32,
    win_w: u32,
    win_h: u32,
    out_w: u32,
    out_h: u32,
) -> Option<GpuTexture> {
    if u64::from(window_x) + u64::from(win_w) > u64::from(src.width)
        || u64::from(window_y) + u64::from(win_h) > u64::from(src.height)
    {
        return None;
    }
    let params = ScaleParams {
        src_x: window_x,
        src_y: window_y,
        src_w: win_w,
        src_h: win_h,
        dst_w: out_w,
        dst_h: out_h,
    };
    let mut out_handle: *mut core::ffi::c_void = std::ptr::null_mut();
    AREA_SCALE_RUNS.fetch_add(1, Ordering::Relaxed);
    let rc = unsafe {
        lc_preview_area_scale(
            session_handle,
            src.handle,
            &raw const params,
            &raw mut out_handle,
        )
    };
    if rc != 0 || out_handle.is_null() {
        if !out_handle.is_null() {
            unsafe { lc_preview_texture_destroy(out_handle) };
        }
        return None;
    }
    Some(GpuTexture {
        handle: out_handle,
        width: out_w,
        height: out_h,
    })
}
