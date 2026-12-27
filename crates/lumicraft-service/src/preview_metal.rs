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
use lumicraft_core::{
    ColorChain, ColorChainColorOp, ColorChainFinish, ColorChainLocalShape, LightShape, WorkingImage,
};
use lumicraft_io::{RawSettings, neutral_targets};

use std::ffi::CString;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static COLOR_CHAIN_RUNS: AtomicU64 = AtomicU64::new(0);
static NEIGHBORHOOD_RUNS: AtomicU64 = AtomicU64::new(0);
static AREA_SCALE_RUNS: AtomicU64 = AtomicU64::new(0);
static GLOW_RUNS: AtomicU64 = AtomicU64::new(0);
static FINISH_RUNS: AtomicU64 = AtomicU64::new(0);
static RAW_POST_RUNS: AtomicU64 = AtomicU64::new(0);
static RAW_DEVELOP_RUNS: AtomicU64 = AtomicU64::new(0);
static RAW_DEVELOP_HITS: AtomicU64 = AtomicU64::new(0);
static STAGE_CACHE_RUNS: AtomicU64 = AtomicU64::new(0);
static STAGE_CACHE_HITS: AtomicU64 = AtomicU64::new(0);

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

/// 诊断：本进程 GPU 胶片辉光邻域通道实际执行次数。
#[must_use]
pub fn glow_runs() -> u64 {
    GLOW_RUNS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU 胶片颗粒/构图后光效点通道实际执行次数。
#[must_use]
pub fn finish_runs() -> u64 {
    FINISH_RUNS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU RAW 显影后处理（暗角/紫边）实际执行次数。
#[must_use]
pub fn raw_post_runs() -> u64 {
    RAW_POST_RUNS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU RAW 显影（含后处理）实际执行次数（缓存未命中）。
#[must_use]
pub fn raw_develop_runs() -> u64 {
    RAW_DEVELOP_RUNS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU RAW 显影纹理缓存命中次数。
#[must_use]
pub fn raw_develop_hits() -> u64 {
    RAW_DEVELOP_HITS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU 源阶段缓存（基础光色+邻域结果）未命中重算次数。
#[must_use]
pub fn stage_cache_runs() -> u64 {
    STAGE_CACHE_RUNS.load(Ordering::Relaxed)
}

/// 诊断：本进程 GPU 源阶段缓存命中次数。
#[must_use]
pub fn stage_cache_hits() -> u64 {
    STAGE_CACHE_HITS.load(Ordering::Relaxed)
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
    fn lc_preview_texture_clone(handle: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn lc_preview_texture_read_rgba8(handle: *mut core::ffi::c_void, out: *mut u8) -> i32;
    fn lc_preview_texture_read_u16(handle: *mut core::ffi::c_void, out: *mut u16) -> i32;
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
        reason = "逐像素链参数、曲线表、局部表、创意调色表与 3D LUT 数据一次传入桥接"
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
        color_ops: *const ColorOp,
        color_op_count: u32,
        stops: *const f32,
        stop_count: u32,
        dst_width: u32,
        dst_height: u32,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn lc_preview_film_glow(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        strength: f32,
        radius: u32,
        weights: *const f32,
        weight_count: u32,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn lc_preview_finish(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        params: *const FinishParams,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn lc_preview_raw_postprocess(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        params: *const RawPostParams,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn lc_preview_display_texture(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        color_space: u32,
        src_x: u32,
        src_y: u32,
        width: u32,
        height: u32,
        hdr_mode: u32,
        headroom: f32,
        p3_matrix: *const f32,
        out_tex: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn lc_preview_display_edr_texture(
        session: *mut core::ffi::c_void,
        src_tex: *mut core::ffi::c_void,
        src_x: u32,
        src_y: u32,
        width: u32,
        height: u32,
        headroom: f32,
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
    lut_count: u32,
    lut_sizes: [u32; 4],
    lut_strengths: [f32; 4],
    lut_interpretations: [u32; 4],
    lut_offsets: [u32; 4],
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
    has_hdr: u32,
    hdr_ev: f32,
    color_op_count: u32,
    has_film_texture: u32,
    film_texture: f32,
}

/// 与 `preview_metal_bridge.m` 的 `LcrColorOp` 逐字段对齐（V3-20 创意调色单项）。
#[repr(C)]
#[derive(Clone, Copy)]
struct ColorOp {
    kind: u32,
    i0: u32,
    i1: u32,
    weight: f32,
    f0: f32,
    f1: f32,
    f2: f32,
    f3: f32,
    f4: f32,
    f5: f32,
    f6: f32,
    f7: f32,
}

/// 与 `preview_metal_bridge.m` 的 `LcrFinishParams` 逐字段对齐（O 格颗粒与构图后点光效）。
#[repr(C)]
#[derive(Clone, Copy)]
struct FinishParams {
    origin_x: u32,
    origin_y: u32,
    full_w: u32,
    full_h: u32,
    has_film_grain: u32,
    film_grain: f32,
    film_grain_step: u32,
    film_seed_hi: u32,
    film_seed_lo: u32,
    has_fade: u32,
    fade: f32,
    has_vignette: u32,
    vig_strength: f32,
    vig_inner: f32,
    vig_outer: f32,
    has_spot: u32,
    spot_strength: f32,
    spot_r: f32,
    spot_g: f32,
    spot_b: f32,
    spot_cx: f32,
    spot_cy: f32,
    spot_rx: f32,
    spot_ry: f32,
    spot_feather: f32,
    spot_rot: f32,
    has_leak: u32,
    leak_strength: f32,
    leak_r: f32,
    leak_g: f32,
    leak_b: f32,
    leak_cx: f32,
    leak_cy: f32,
    leak_rx: f32,
    leak_ry: f32,
    leak_feather: f32,
    leak_rot: f32,
    has_local_light: u32,
    llight_strength: f32,
    llight_ev: f32,
    llight_cx: f32,
    llight_cy: f32,
    llight_rx: f32,
    llight_ry: f32,
    llight_feather: f32,
    llight_rot: f32,
    has_effect_grain: u32,
    effect_grain: f32,
    effect_grain_step: u32,
    effect_seed_hi: u32,
    effect_seed_lo: u32,
}

/// 与 `preview_metal_bridge.m` 的 `LcrRawPostParams` 逐字段对齐（RAW 暗角/紫边后处理）。
#[repr(C)]
#[derive(Clone, Copy)]
struct RawPostParams {
    origin_x: u32,
    origin_y: u32,
    full_w: u32,
    full_h: u32,
    vignette: f32,
    defringe: f32,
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
    color_ops: Vec<ColorOp>,
    stops: Vec<f32>,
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
    let (color_ops, stops) = build_color_ops(&chain.color_ops)?;
    if chain.local_luts.len() > 4 {
        return None;
    }
    let mut lut_samples = Vec::new();
    let mut lut_sizes = [0u32; 4];
    let mut lut_strengths = [0.0f32; 4];
    let mut lut_interpretations = [0u32; 4];
    let mut lut_offsets = [0u32; 4];
    for (index, lut) in chain.local_luts.iter().enumerate() {
        let points = u64::from(lut.size)
            .checked_mul(u64::from(lut.size))
            .and_then(|v| v.checked_mul(u64::from(lut.size)))
            .and_then(|v| v.checked_mul(3))
            .ok_or(0)
            .ok()?;
        if lut.size < 2 || u64::try_from(lut.samples.len()).ok()? != points {
            return None;
        }
        lut_offsets[index] = u32::try_from(lut_samples.len()).ok()?;
        lut_sizes[index] = lut.size;
        lut_strengths[index] = f32::from(lut.strength_percent) / 100.0;
        lut_interpretations[index] = u32::from(lut.interpretation);
        lut_samples.extend_from_slice(&lut.samples);
    }
    let lut_count = u32::try_from(chain.local_luts.len()).ok()?;
    // 传给桥接的总 f32 样点数（多表连续打包，按 lut_offsets 寻址）。
    let lut_size = u32::try_from(lut_samples.len()).ok()?;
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
        lut_count,
        lut_sizes,
        lut_strengths,
        lut_interpretations,
        lut_offsets,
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
        has_hdr: u32::from(chain.hdr_highlight_ev.is_some()),
        hdr_ev: chain.hdr_highlight_ev.unwrap_or(0.0),
        color_op_count: u32::try_from(color_ops.len()).ok()?,
        has_film_texture: u32::from(
            chain
                .finish
                .as_ref()
                .and_then(|finish| finish.film_texture)
                .is_some(),
        ),
        film_texture: chain
            .finish
            .as_ref()
            .and_then(|finish| finish.film_texture)
            .unwrap_or(0.0),
    };
    Some(ChainBuffers {
        params,
        luts,
        locals,
        lut_samples,
        lut_size,
        color_ops,
        stops,
    })
}

/// 把配方解释后的创意调色项编码成桥接参数表与色标缓冲（与 CPU `ColorOps::apply` 同序）。
#[allow(
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    reason = "逐变体固定字段打包，集中一处与 MSL 结构逐项核对"
)]
fn build_color_ops(ops: &[ColorChainColorOp]) -> Option<(Vec<ColorOp>, Vec<f32>)> {
    let mut out = Vec::with_capacity(ops.len());
    let mut stops = Vec::new();
    for op in ops {
        let mut params = ColorOp {
            kind: 0,
            i0: 0,
            i1: 0,
            weight: 0.0,
            f0: 0.0,
            f1: 0.0,
            f2: 0.0,
            f3: 0.0,
            f4: 0.0,
            f5: 0.0,
            f6: 0.0,
            f7: 0.0,
        };
        match op {
            ColorChainColorOp::Gradient { weight, stops: map } => {
                params.kind = 0;
                params.weight = *weight;
                params.i0 = u32::try_from(stops.len()).ok()?;
                params.i1 = u32::try_from(map.len()).ok()?;
                for (position, color) in map {
                    stops.extend_from_slice(&[
                        f32::from(*position),
                        f32::from(color[0]),
                        f32::from(color[1]),
                        f32::from(color[2]),
                    ]);
                }
            }
            ColorChainColorOp::Duotone {
                weight,
                shadow,
                highlight,
                balance,
                transition,
            } => {
                params.kind = 1;
                params.weight = *weight;
                params.f0 = f32::from(shadow[0]);
                params.f1 = f32::from(shadow[1]);
                params.f2 = f32::from(shadow[2]);
                params.f3 = f32::from(highlight[0]);
                params.f4 = f32::from(highlight[1]);
                params.f5 = f32::from(highlight[2]);
                params.f6 = f32::from(*balance);
                params.f7 = f32::from(*transition);
            }
            ColorChainColorOp::Selective {
                weight,
                hue_center,
                width,
                feather,
            } => {
                params.kind = 2;
                params.weight = *weight;
                params.f0 = f32::from(*hue_center);
                params.f1 = f32::from(*width);
                params.f2 = f32::from(*feather);
            }
            ColorChainColorOp::SplitTone {
                weight,
                shadow_hue,
                shadow_sat,
                highlight_hue,
                highlight_sat,
                film_tone,
            } => {
                params.kind = if *film_tone { 4 } else { 3 };
                params.weight = *weight;
                params.f0 = f32::from(*shadow_hue);
                params.f1 = f32::from(*shadow_sat);
                params.f2 = f32::from(*highlight_hue);
                params.f3 = f32::from(*highlight_sat);
            }
            ColorChainColorOp::MatchLuminance { weight, points } => {
                params.kind = 5;
                params.weight = *weight;
                params.f0 = f32::from(points[0].0);
                params.f1 = f32::from(points[0].1);
                params.f2 = f32::from(points[1].0);
                params.f3 = f32::from(points[1].1);
                params.f4 = f32::from(points[2].0);
                params.f5 = f32::from(points[2].1);
            }
            ColorChainColorOp::MatchHue {
                weight,
                shadow,
                mid,
                high,
                protect_neutral,
            } => {
                params.kind = 6;
                params.weight = *weight;
                params.i0 = u32::from(*protect_neutral);
                params.f0 = f32::from(shadow.0);
                params.f1 = f32::from(shadow.1);
                params.f2 = f32::from(mid.0);
                params.f3 = f32::from(mid.1);
                params.f4 = f32::from(high.0);
                params.f5 = f32::from(high.1);
            }
            ColorChainColorOp::MatchSaturation {
                weight,
                gain,
                protect_neutral,
            } => {
                params.kind = 7;
                params.weight = *weight;
                params.i0 = u32::from(*protect_neutral);
                params.f0 = f32::from(*gain);
            }
        }
        out.push(params);
    }
    Some((out, stops))
}

/// GPU 已完成 sRGB 显示编码与有界直方图采样的小结果（不回读整幅线性 f32）。
/// GPU 显示纹理句柄（RGBA8Unorm，sRGB 或 Display P3），供原生照片层直接呈现，
/// 不经 CPU 回读；Drop 时释放底层纹理盒。
pub struct NativeTexture {
    #[cfg(target_os = "macos")]
    handle: *mut core::ffi::c_void,
    #[cfg(not(target_os = "macos"))]
    handle: core::marker::PhantomData<()>,
    pub width: u32,
    pub height: u32,
    /// 0 = sRGB, 1 = Display P3, 2 = EDR（RGBA16Float 扩展线性）。
    pub color_space: i32,
    /// 显示纹理占用的 Work 租约；随纹理释放归还。
    lease: Option<std::sync::Arc<BudgetLease>>,
}

#[allow(unsafe_code, reason = "GPU 纹理句柄只在创建它的会话/呈现层之间转移")]
unsafe impl Send for NativeTexture {}
#[allow(unsafe_code, reason = "GPU 纹理句柄只在创建它的会话/呈现层之间转移")]
unsafe impl Sync for NativeTexture {}

impl core::fmt::Debug for NativeTexture {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("NativeTexture")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("color_space", &self.color_space)
            .finish_non_exhaustive()
    }
}

#[cfg(target_os = "macos")]
impl Drop for NativeTexture {
    #[allow(
        unsafe_code,
        reason = "纹理盒由 lc_preview_display_texture 返回的 retained 指针持有"
    )]
    fn drop(&mut self) {
        unsafe { lc_preview_texture_destroy(self.handle) };
    }
}

impl Clone for NativeTexture {
    fn clone(&self) -> Self {
        #[cfg(target_os = "macos")]
        {
            let handle = unsafe { lc_preview_texture_clone(self.handle) };
            Self {
                handle,
                width: self.width,
                height: self.height,
                color_space: self.color_space,
                lease: self.lease.clone(),
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            Self {
                handle: core::marker::PhantomData,
                width: self.width,
                height: self.height,
                color_space: self.color_space,
                lease: self.lease.clone(),
            }
        }
    }
}

impl NativeTexture {
    /// 回读 RGBA8 显示纹理字节（核对/诊断用）。
    #[must_use]
    pub fn read_rgba(&self) -> Option<Vec<u8>> {
        #[cfg(target_os = "macos")]
        {
            let len = usize::try_from(u64::from(self.width) * u64::from(self.height) * 4).ok()?;
            let mut out = vec![0u8; len];
            let rc = unsafe { lc_preview_texture_read_rgba8(self.handle, out.as_mut_ptr()) };
            if rc == 0 { Some(out) } else { None }
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// 回读 RGBA16Float 显示纹理半精度位（EDR 核对/诊断用）。
    #[must_use]
    pub fn read_u16(&self) -> Option<Vec<u16>> {
        #[cfg(target_os = "macos")]
        {
            let len = usize::try_from(u64::from(self.width) * u64::from(self.height) * 4).ok()?;
            let mut out = vec![0u16; len];
            let rc = unsafe { lc_preview_texture_read_u16(self.handle, out.as_mut_ptr()) };
            if rc == 0 { Some(out) } else { None }
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    }

    /// 底层预览纹理盒指针（供原生照片层桥接直接呈现）。
    #[must_use]
    pub fn raw_handle(&self) -> *mut core::ffi::c_void {
        #[cfg(target_os = "macos")]
        {
            self.handle
        }
        #[cfg(not(target_os = "macos"))]
        {
            core::ptr::null_mut()
        }
    }
}

#[derive(Debug)]
pub struct FastPreview {
    pub width: u32,
    pub height: u32,
    /// RGBA8 sRGB（Keep alpha，与 `lumicraft_io::to_srgb8` 同口径）。
    pub rgba: Vec<u8>,
    pub opaque: bool,
    pub histogram: lumicraft_core::HistogramStats,
    /// 原生直出显示纹理；请求了原生交付时非空且 `rgba` 为空。
    pub native: Option<NativeTexture>,
    /// HDR 快路的原生 EDR 纹理（RGBA16Float）；与 SDR 回退像素可同时存在。
    pub edr_native: Option<NativeTexture>,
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
    /// RAW 显影（含缩放/区域/后处理）纹理缓存：按完整显影参数键定，保留至多两条并携租约。
    developed: Vec<(String, GpuTexture, Option<BudgetLease>)>,
    /// 源阶段中间结果缓存（基础光色+邻域后的纹理）：下游颜色/曲线/局部变化时复用，保留至多两条。
    stages: Vec<(String, GpuTexture, Option<BudgetLease>)>,
    /// 上一次 RAW 区域预览的显影设置键与区域，用于识别平移并改走整幅显影+ROI 求值。
    raw_region_last: Option<(String, (u32, u32, u32, u32))>,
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
                developed: Vec::new(),
                stages: Vec::new(),
                raw_region_last: None,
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
                match finish_output(session, tex, false, None, None, None)? {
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
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (cache_key, src, chain, native_color_space, hdr_headroom);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let Ok(_transient) =
                    strict_gpu_lease(session, texture_pixels_bytes(src.width(), src.height()))
                else {
                    return None;
                };
                let tex = final_texture_image(session, cache_key, src, chain)?;
                match finish_output(session, tex, true, None, native_color_space, hdr_headroom)? {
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
                match finish_output(session, tex, false, None, None, None)? {
                    PreviewOutput::Image(image) => Some(image),
                    PreviewOutput::Fast(_) => None,
                }
            })?
        }
    }

    /// 同 [`Self::chain_on_region`]，但返回 GPU 完成的 sRGB RGBA8 与直方图小结果。
    #[must_use]
    #[allow(
        clippy::too_many_arguments,
        reason = "源区域/可见子区/链与显示/EDR 上下文一次传入"
    )]
    pub fn preview_on_region(
        &self,
        base_key: &str,
        base: &WorkingImage,
        region: (u32, u32, u32, u32),
        chain: &ColorChain,
        visible: Option<(u32, u32, u32, u32)>,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                base_key,
                base,
                region,
                chain,
                visible,
                native_color_space,
                hdr_headroom,
            );
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let Ok(_transient) =
                    strict_gpu_lease(session, texture_pixels_bytes(region.2, region.3))
                else {
                    return None;
                };
                let tex = final_texture_region(session, base_key, base, region, chain)?;
                match finish_output(
                    session,
                    tex,
                    true,
                    visible,
                    native_color_space,
                    hdr_headroom,
                )? {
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
    #[allow(
        clippy::too_many_arguments,
        reason = "RAW 显影请求/链/偏移/全幅尺寸一次传入"
    )]
    pub fn chain_on_raw(
        &self,
        filter_key: &str,
        bytes: &[u8],
        uti: &str,
        request: &RawDevelopRequest,
        chain: &ColorChain,
        coord_offset: (f32, f32),
        full_size: (u32, u32),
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
                full_size,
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
                    full_size,
                )?;
                match finish_output(session, tex, false, None, None, None)? {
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
        full_size: (u32, u32),
        visible: Option<(u32, u32, u32, u32)>,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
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
                full_size,
                visible,
                native_color_space,
                hdr_headroom,
            );
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let (rw, rh) = request
                    .region
                    .map_or(full_size, |region| (region.2, region.3));
                let Ok(_transient) = strict_gpu_lease(session, texture_pixels_bytes(rw, rh)) else {
                    return None;
                };
                let tex = final_texture_raw(
                    session,
                    filter_key,
                    bytes,
                    uti,
                    request,
                    chain,
                    coord_offset,
                    full_size,
                )?;
                match finish_output(
                    session,
                    tex,
                    true,
                    visible,
                    native_color_space,
                    hdr_headroom,
                )? {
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
                match finish_output(session, tex, false, None, None, None)? {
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
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Option<FastPreview> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (
                base_key,
                base,
                expanded,
                window,
                out_w,
                out_h,
                chain,
                native_color_space,
                hdr_headroom,
            );
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                // 输出缓冲由服务 out_lease 与显示纹理租约分别计入，过渡租约只计中间源区域纹理。
                let transient_bytes = texture_pixels_bytes(expanded.2, expanded.3);
                let Ok(_transient) = strict_gpu_lease(session, transient_bytes) else {
                    return None;
                };
                let tex = final_texture_region_scaled(
                    session, base_key, base, expanded, window, out_w, out_h, chain,
                )?;
                match finish_output(session, tex, true, None, native_color_space, hdr_headroom)? {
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
        full_size: (u32, u32),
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
                full_size,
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
                    full_size,
                    window,
                    out_w,
                    out_h,
                )?;
                match finish_output(session, tex, false, None, None, None)? {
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
        full_size: (u32, u32),
        window: (u32, u32, u32, u32),
        out_w: u32,
        out_h: u32,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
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
                full_size,
                window,
                out_w,
                out_h,
                native_color_space,
                hdr_headroom,
            );
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.with_session(|session| {
                let (rw, rh) = request.region.map_or_else(
                    || {
                        let scale = f64::from(request.scale.max(0.0));
                        (
                            (f64::from(full_size.0) * scale).ceil() as u32,
                            (f64::from(full_size.1) * scale).ceil() as u32,
                        )
                    },
                    |region| (region.2, region.3),
                );
                let transient_bytes =
                    texture_pixels_bytes(rw, rh).saturating_add(texture_pixels_bytes(out_w, out_h));
                let Ok(_transient) = strict_gpu_lease(session, transient_bytes) else {
                    return None;
                };
                let tex = final_texture_raw_scaled(
                    session,
                    filter_key,
                    bytes,
                    uti,
                    request,
                    chain,
                    coord_offset,
                    full_size,
                    window,
                    out_w,
                    out_h,
                )?;
                match finish_output(session, tex, true, None, native_color_space, hdr_headroom)? {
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

/// 严格申请过渡/显示纹理租约：有预算但不足时返回 Err，调用方回退 CPU。
#[cfg(target_os = "macos")]
fn strict_gpu_lease(session: &Session, bytes: u64) -> Result<Option<BudgetLease>, ()> {
    match session.budget.as_ref() {
        None => Ok(None),
        Some(budget) => budget
            .try_acquire(BudgetKind::Work, bytes)
            .map(Some)
            .map_err(|_| ()),
    }
}

#[cfg(target_os = "macos")]
fn strict_native_lease(
    session: &Session,
    bytes: u64,
) -> Result<Option<std::sync::Arc<BudgetLease>>, ()> {
    strict_gpu_lease(session, bytes).map(|lease| lease.map(std::sync::Arc::new))
}

#[cfg(target_os = "macos")]
fn texture_pixels_bytes(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height) * 16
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
    let lease = strict_gpu_lease(session, bytes).ok()?;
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

/// RAW 显影纹理缓存键：源/滤镜身份 + 全部显影参数 + 缩放/区域/方向 + 后处理全幅坐标。
#[cfg(target_os = "macos")]
fn raw_develop_cache_key(
    filter_key: &str,
    request: &RawDevelopRequest,
    origin: (u32, u32),
    full: (u32, u32),
) -> String {
    let s = &request.settings;
    format!(
        "{filter_key}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
        s.exposure_ev.to_bits(),
        s.temperature_offset.to_bits(),
        s.tint_offset.to_bits(),
        s.develop,
        request.scale.to_bits(),
        request.region,
        request.exif_orientation,
        origin,
        full,
    )
}

/// 取得（或缓存）RAW 显影+后处理纹理：同参数跨帧/跨下游调整复用，避免重复整幅/区域显影。
#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_arguments,
    reason = "显影请求、滤镜与全幅坐标一次传入"
)]
fn acquire_developed_texture(
    session: &mut Session,
    key: &str,
    filter_handle: *mut core::ffi::c_void,
    native_temperature: f32,
    native_tint: f32,
    request: &RawDevelopRequest,
    origin: (u32, u32),
    full_size: (u32, u32),
) -> Option<(*mut core::ffi::c_void, u32, u32)> {
    if let Some(pos) = session.developed.iter().position(|(k, _, _)| k == key) {
        RAW_DEVELOP_HITS.fetch_add(1, Ordering::Relaxed);
        let texture = &session.developed[pos].1;
        return Some((texture.handle, texture.width, texture.height));
    }
    RAW_DEVELOP_RUNS.fetch_add(1, Ordering::Relaxed);
    let developed = develop_texture_with(
        session.handle,
        filter_handle,
        native_temperature,
        native_tint,
        request,
    )?;
    let developed = apply_raw_postprocess(session.handle, developed, request, origin, full_size)?;
    let bytes = u64::from(developed.width) * u64::from(developed.height) * 16;
    let lease = strict_gpu_lease(session, bytes).ok()?;
    while session.developed.len() >= 2 {
        session.developed.remove(0);
    }
    let handle = developed.handle;
    let (width, height) = (developed.width, developed.height);
    session.developed.push((key.to_string(), developed, lease));
    Some((handle, width, height))
}

/// 整幅 RAW 显影并缓存（区域平移时复用同一张源纹理，颜色链按源偏移读取 ROI）。
#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_arguments,
    reason = "显影请求、滤镜与全幅尺寸一次传入"
)]
fn acquire_full_developed_texture(
    session: &mut Session,
    key: &str,
    filter_handle: *mut core::ffi::c_void,
    native_temperature: f32,
    native_tint: f32,
    request: &RawDevelopRequest,
    full_size: (u32, u32),
) -> Option<(*mut core::ffi::c_void, u32, u32)> {
    if let Some(pos) = session.developed.iter().position(|(k, _, _)| k == key) {
        RAW_DEVELOP_HITS.fetch_add(1, Ordering::Relaxed);
        let texture = &session.developed[pos].1;
        return Some((texture.handle, texture.width, texture.height));
    }
    let lease = strict_gpu_lease(session, texture_pixels_bytes(full_size.0, full_size.1)).ok()?;
    RAW_DEVELOP_RUNS.fetch_add(1, Ordering::Relaxed);
    let developed = develop_texture_with(
        session.handle,
        filter_handle,
        native_temperature,
        native_tint,
        request,
    )?;
    let developed = apply_raw_postprocess(session.handle, developed, request, (0, 0), full_size)?;
    if (developed.width, developed.height) != full_size {
        return None;
    }
    while session.developed.len() >= 2 {
        session.developed.remove(0);
    }
    let handle = developed.handle;
    let (width, height) = (developed.width, developed.height);
    session.developed.push((key.to_string(), developed, lease));
    Some((handle, width, height))
}

#[cfg(target_os = "macos")]
struct RawPreviewSource {
    handle: *mut core::ffi::c_void,
    cache_key: String,
    src_x: u32,
    src_y: u32,
    dst_w: u32,
    dst_h: u32,
}

/// 取得 RAW 预览源纹理与裁剪窗口：同一区域调显影参数走区域显影；
/// 进入/平移区域时整幅显影一次后按源偏移在 GPU 链上直接读取 ROI。
#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_arguments,
    reason = "显影请求、滤镜与全幅尺寸一次传入"
)]
fn acquire_raw_preview_source(
    session: &mut Session,
    filter_key: &str,
    filter_handle: *mut core::ffi::c_void,
    native_temperature: f32,
    native_tint: f32,
    request: &RawDevelopRequest,
    origin: (u32, u32),
    full_size: (u32, u32),
) -> Option<RawPreviewSource> {
    if let Some(region) = request
        .region
        .filter(|_| (request.scale - 1.0).abs() < 1e-6)
    {
        let full_request = RawDevelopRequest {
            settings: request.settings,
            scale: 1.0,
            region: None,
            exif_orientation: request.exif_orientation,
        };
        let full_key = raw_develop_cache_key(filter_key, &full_request, (0, 0), full_size);
        let region_key = raw_develop_cache_key(filter_key, request, origin, full_size);
        let full_cached = session.developed.iter().any(|(k, _, _)| k == &full_key);
        let region_cached = session.developed.iter().any(|(k, _, _)| k == &region_key);
        let prefer_full = match &session.raw_region_last {
            None => true,
            Some((last_key, last_region)) => *last_region != region || last_key == &full_key,
        };
        if std::env::var_os("LC_RAW_TRACE").is_some() {
            eprintln!(
                "raw region strategy full_cached={full_cached} region_cached={region_cached} prefer_full={prefer_full} full={full_size:?}"
            );
        }
        if (full_cached || (prefer_full && !region_cached))
            && let Some((handle, _, _)) = acquire_full_developed_texture(
                session,
                &full_key,
                filter_handle,
                native_temperature,
                native_tint,
                &full_request,
                full_size,
            )
        {
            session.raw_region_last = Some((full_key.clone(), region));
            return Some(RawPreviewSource {
                handle,
                cache_key: full_key,
                src_x: region.0,
                src_y: region.1,
                dst_w: region.2,
                dst_h: region.3,
            });
        }
        if let Some((handle, width, height)) = acquire_developed_texture(
            session,
            &region_key,
            filter_handle,
            native_temperature,
            native_tint,
            request,
            origin,
            full_size,
        ) {
            session.raw_region_last = Some((full_key, region));
            return Some(RawPreviewSource {
                handle,
                cache_key: region_key,
                src_x: 0,
                src_y: 0,
                dst_w: width,
                dst_h: height,
            });
        }
        return None;
    }
    let key = raw_develop_cache_key(filter_key, request, origin, full_size);
    let (handle, width, height) = acquire_developed_texture(
        session,
        &key,
        filter_handle,
        native_temperature,
        native_tint,
        request,
        origin,
        full_size,
    )?;
    Some(RawPreviewSource {
        handle,
        cache_key: key,
        src_x: 0,
        src_y: 0,
        dst_w: width,
        dst_h: height,
    })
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
fn p3_display_matrix() -> &'static [f32; 9] {
    static MATRIX: std::sync::OnceLock<[f32; 9]> = std::sync::OnceLock::new();
    MATRIX.get_or_init(|| {
        let c0 = lumicraft_io::icc::linear_srgb_to_linear_p3([1.0, 0.0, 0.0]);
        let c1 = lumicraft_io::icc::linear_srgb_to_linear_p3([0.0, 1.0, 0.0]);
        let c2 = lumicraft_io::icc::linear_srgb_to_linear_p3([0.0, 0.0, 1.0]);
        [
            c0[0], c1[0], c2[0], c0[1], c1[1], c2[1], c0[2], c1[2], c2[2],
        ]
    })
}

#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_lines,
    reason = "CPU 字节与原生 GPU 显示纹理共用同一可见区与直方图采样"
)]
fn finalize_fast(
    session: &Session,
    texture: &GpuTexture,
    crop: Option<(u32, u32, u32, u32)>,
    native_color_space: Option<i32>,
    hdr_headroom: Option<f32>,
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
            session.handle,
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
    if let Some(kind) = native_color_space {
        let matrix = if kind == 1 {
            p3_display_matrix()
        } else {
            &[0.0; 9]
        };
        let matrix_ptr = if kind == 1 {
            matrix.as_ptr()
        } else {
            std::ptr::null()
        };
        let mut out_handle: *mut core::ffi::c_void = std::ptr::null_mut();
        let rc = unsafe {
            lc_preview_display_texture(
                session.handle,
                texture.handle,
                u32::try_from(kind).ok()?,
                cx,
                cy,
                cw,
                ch,
                u32::from(hdr_headroom.is_some()),
                hdr_headroom.unwrap_or(1.0),
                matrix_ptr,
                &raw mut out_handle,
            )
        };
        if rc != 0 || out_handle.is_null() {
            if !out_handle.is_null() {
                unsafe { lc_preview_texture_destroy(out_handle) };
            }
            return None;
        }
        let target_box = NativeTexture {
            handle: out_handle,
            width: cw,
            height: ch,
            color_space: kind,
            lease: None,
        };
        return if let Some(headroom) = hdr_headroom {
            let mut edr_handle: *mut core::ffi::c_void = std::ptr::null_mut();
            let rc = unsafe {
                lc_preview_display_edr_texture(
                    session.handle,
                    texture.handle,
                    cx,
                    cy,
                    cw,
                    ch,
                    headroom,
                    &raw mut edr_handle,
                )
            };
            if rc != 0 || edr_handle.is_null() {
                if !edr_handle.is_null() {
                    unsafe { lc_preview_texture_destroy(edr_handle) };
                }
                return None;
            }
            let Ok(sdr_lease) = strict_native_lease(session, u64::from(cw) * u64::from(ch) * 4)
            else {
                unsafe { lc_preview_texture_destroy(edr_handle) };
                return None;
            };
            let Ok(edr_lease) = strict_native_lease(session, u64::from(cw) * u64::from(ch) * 8)
            else {
                unsafe { lc_preview_texture_destroy(edr_handle) };
                return None;
            };
            let mut target_box = target_box;
            target_box.lease = sdr_lease;
            let mut rgba = Vec::new();
            let len = usize::try_from(u64::from(cw) * u64::from(ch) * 4).ok()?;
            rgba.resize(len, 0u8);
            let read_rc =
                unsafe { lc_preview_texture_read_rgba8(target_box.handle, rgba.as_mut_ptr()) };
            drop(target_box);
            if read_rc != 0 {
                unsafe { lc_preview_texture_destroy(edr_handle) };
                return None;
            }
            let opaque = rgba.as_chunks::<4>().0.iter().all(|px| px[3] == 255);
            Some(FastPreview {
                width: cw,
                height: ch,
                rgba,
                opaque,
                histogram,
                native: None,
                edr_native: Some(NativeTexture {
                    handle: edr_handle,
                    width: cw,
                    height: ch,
                    color_space: 2,
                    lease: edr_lease,
                }),
            })
        } else {
            let Ok(lease) = strict_native_lease(session, u64::from(cw) * u64::from(ch) * 4) else {
                return None;
            };
            let mut target_box = target_box;
            target_box.lease = lease;
            Some(FastPreview {
                width: cw,
                height: ch,
                rgba: Vec::new(),
                opaque: false,
                histogram,
                native: Some(target_box),
                edr_native: None,
            })
        };
    }
    let full_count = usize::try_from(u64::from(tw) * u64::from(th) * 4).ok()?;
    let mut full = vec![0u8; full_count];
    let rc =
        unsafe { lc_preview_texture_to_srgb8(session.handle, texture.handle, full.as_mut_ptr()) };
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
    Some(FastPreview {
        width: cw,
        height: ch,
        rgba,
        opaque,
        histogram,
        native: None,
        edr_native: None,
    })
}

#[cfg(target_os = "macos")]
fn finish_output(
    session: &Session,
    texture: GpuTexture,
    fast: bool,
    crop: Option<(u32, u32, u32, u32)>,
    native_color_space: Option<i32>,
    hdr_headroom: Option<f32>,
) -> Option<PreviewOutput> {
    if fast {
        let out = finalize_fast(session, &texture, crop, native_color_space, hdr_headroom)?;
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
    let origin = (0, 0);
    let full = (src.width(), src.height());
    if let Some(key) = cache_key {
        let handle = acquire_cached_texture(session, key, src)?;
        run_chain_staged_texture(
            session,
            handle,
            &buffers,
            chain,
            src.width(),
            src.height(),
            origin,
            full,
            Some(key),
        )
    } else {
        let temp_bytes = u64::from(src.width()) * u64::from(src.height()) * 16;
        let temp_lease = reserve_gpu_bytes(session, temp_bytes);
        let temp = upload_texture(session_handle, src)?;
        let out = run_chain_staged_texture(
            session,
            temp.handle,
            &buffers,
            chain,
            src.width(),
            src.height(),
            origin,
            full,
            None,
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
    let handle = acquire_cached_texture(session, base_key, base)?;
    let stage_source = format!(
        "base:{base_key}|{rx},{ry},{rw},{rh}|{}x{}",
        base.width(),
        base.height()
    );
    run_chain_staged_texture(
        session,
        handle,
        &buffers,
        chain,
        rw,
        rh,
        (rx, ry),
        (base.width(), base.height()),
        Some(&stage_source),
    )
}

#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_arguments,
    reason = "RAW 显影请求/链/偏移/全幅尺寸一次传入"
)]
fn final_texture_raw(
    session: &mut Session,
    filter_key: &str,
    bytes: &[u8],
    uti: &str,
    request: &RawDevelopRequest,
    chain: &ColorChain,
    coord_offset: (f32, f32),
    full_size: (u32, u32),
) -> Option<GpuTexture> {
    let (filter_handle, native_temperature, native_tint) =
        acquire_raw_filter(session, filter_key, bytes, uti)?;
    let origin = (
        coord_offset.0.max(0.0) as u32,
        coord_offset.1.max(0.0) as u32,
    );
    let source = acquire_raw_preview_source(
        session,
        filter_key,
        filter_handle,
        native_temperature,
        native_tint,
        request,
        origin,
        full_size,
    )?;
    let buffers = build_chain_buffers(
        chain,
        source.dst_w,
        source.dst_h,
        source.src_x,
        source.src_y,
        true,
        coord_offset.0,
        coord_offset.1,
    )?;
    run_chain_staged_texture(
        session,
        source.handle,
        &buffers,
        chain,
        source.dst_w,
        source.dst_h,
        origin,
        full_size,
        Some(&source.cache_key),
    )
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
    let stage_source = format!(
        "base:{base_key}|{ex},{ey},{ew},{eh}|{}x{}",
        base.width(),
        base.height()
    );
    let staged = run_chain_staged_texture(
        session,
        src_handle,
        &buffers,
        chain,
        ew,
        eh,
        (ex, ey),
        (base.width(), base.height()),
        Some(&stage_source),
    )?;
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
    full_size: (u32, u32),
    window: (u32, u32, u32, u32),
    out_w: u32,
    out_h: u32,
) -> Option<GpuTexture> {
    let session_handle = session.handle;
    let (filter_handle, native_temperature, native_tint) =
        acquire_raw_filter(session, filter_key, bytes, uti)?;
    let origin = (
        coord_offset.0.max(0.0) as u32,
        coord_offset.1.max(0.0) as u32,
    );
    let source = acquire_raw_preview_source(
        session,
        filter_key,
        filter_handle,
        native_temperature,
        native_tint,
        request,
        origin,
        full_size,
    )?;
    let buffers = build_chain_buffers(
        chain,
        source.dst_w,
        source.dst_h,
        source.src_x,
        source.src_y,
        true,
        coord_offset.0,
        coord_offset.1,
    )?;
    let staged = run_chain_staged_texture(
        session,
        source.handle,
        &buffers,
        chain,
        source.dst_w,
        source.dst_h,
        origin,
        full_size,
        Some(&source.cache_key),
    );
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
    reason = "参数块、曲线表、局部表、创意调色表与 3D LUT 一次传入桥接"
)]
fn color_kernel_texture(
    session_handle: *mut core::ffi::c_void,
    src_handle: *mut core::ffi::c_void,
    params: &ColorParams,
    luts: &[f32],
    locals: &[LocalRegion],
    lut_samples: &[f32],
    lut_size: u32,
    color_ops: &[ColorOp],
    stops: &[f32],
    dst_w: u32,
    dst_h: u32,
) -> Option<GpuTexture> {
    let mut out_handle: *mut core::ffi::c_void = std::ptr::null_mut();
    let local_count = u32::try_from(locals.len()).ok()?;
    let color_op_count = u32::try_from(color_ops.len()).ok()?;
    let stop_count = u32::try_from(stops.len()).ok()?;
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
            color_ops.as_ptr(),
            color_op_count,
            stops.as_ptr(),
            stop_count,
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

/// 与 core `film::gaussian_kernel` 同公式的一维归一化高斯核（胶片辉光用）。
#[cfg(target_os = "macos")]
fn glow_kernel_weights(radius: u32) -> Vec<f32> {
    let sigma = lumicraft_core::glow_sigma(radius);
    let r = i32::try_from(radius).unwrap_or(i32::MAX);
    let mut kernel = Vec::with_capacity((2 * radius + 1) as usize);
    let mut total = 0.0f32;
    for offset in -r..=r {
        let value = (-(offset as f32) * offset as f32 / (2.0 * sigma * sigma)).exp();
        kernel.push(value);
        total += value;
    }
    for value in &mut kernel {
        *value /= total;
    }
    kernel
}

#[cfg(target_os = "macos")]
fn seed_parts(seed: u64) -> (u32, u32) {
    ((seed >> 32) as u32, (seed & 0xffff_ffff) as u32)
}

#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_lines,
    reason = "收尾参数块按 MSL 结构逐字段装填，集中一处便于核对"
)]
fn build_finish_params(
    finish: &ColorChainFinish,
    origin: (u32, u32),
    full: (u32, u32),
) -> FinishParams {
    let shape = |shape: LightShape| -> [f32; 6] {
        [
            f32::from(shape.center_x),
            f32::from(shape.center_y),
            f32::from(shape.radius_x),
            f32::from(shape.radius_y),
            f32::from(shape.feather),
            f32::from(shape.rotation),
        ]
    };
    let (has_film_grain, film_grain, film_grain_step, film_seed_hi, film_seed_lo) =
        match finish.film_grain {
            Some((strength, seed)) => {
                let (hi, lo) = seed_parts(seed);
                (
                    1,
                    strength,
                    lumicraft_core::grain_step(full.0, full.1),
                    hi,
                    lo,
                )
            }
            None => (0, 0.0, 1, 0, 0),
        };
    let (has_fade, fade) = finish.fade.map_or((0, 0.0), |u| (1, u));
    let (has_vignette, vig_strength, vig_inner, vig_outer) = finish
        .vignette
        .map_or((0, 0.0, 0.0, 0.0), |(u, inner, outer)| (1, u, inner, outer));
    let (has_spot, spot_strength, spot_r, spot_g, spot_b, spot_shape) = match finish.spot {
        Some((u, color, shape)) => (1, u, color[0], color[1], color[2], shape),
        None => (0, 0.0, 0.0, 0.0, 0.0, LightShape::default()),
    };
    let (has_leak, leak_strength, leak_r, leak_g, leak_b, leak_shape) = match finish.leak {
        Some((u, color, shape)) => (1, u, color[0], color[1], color[2], shape),
        None => (0, 0.0, 0.0, 0.0, 0.0, LightShape::default()),
    };
    let (has_local_light, llight_strength, llight_ev, llight_shape) = match finish.local_light {
        Some((u, ev, shape)) => (1, u, ev, shape),
        None => (0, 0.0, 0.0, LightShape::default()),
    };
    let (has_effect_grain, effect_grain, effect_grain_step, effect_seed_hi, effect_seed_lo) =
        match finish.grain {
            Some((strength, coarseness, seed)) => {
                let (hi, lo) = seed_parts(seed);
                (1, strength, u32::from(coarseness.max(1)), hi, lo)
            }
            None => (0, 0.0, 1, 0, 0),
        };
    let spot_shape = shape(spot_shape);
    let leak_shape = shape(leak_shape);
    let llight_shape = shape(llight_shape);
    FinishParams {
        origin_x: origin.0,
        origin_y: origin.1,
        full_w: full.0,
        full_h: full.1,
        has_film_grain,
        film_grain,
        film_grain_step,
        film_seed_hi,
        film_seed_lo,
        has_fade,
        fade,
        has_vignette,
        vig_strength,
        vig_inner,
        vig_outer,
        has_spot,
        spot_strength,
        spot_r,
        spot_g,
        spot_b,
        spot_cx: spot_shape[0],
        spot_cy: spot_shape[1],
        spot_rx: spot_shape[2],
        spot_ry: spot_shape[3],
        spot_feather: spot_shape[4],
        spot_rot: spot_shape[5],
        has_leak,
        leak_strength,
        leak_r,
        leak_g,
        leak_b,
        leak_cx: leak_shape[0],
        leak_cy: leak_shape[1],
        leak_rx: leak_shape[2],
        leak_ry: leak_shape[3],
        leak_feather: leak_shape[4],
        leak_rot: leak_shape[5],
        has_local_light,
        llight_strength,
        llight_ev,
        llight_cx: llight_shape[0],
        llight_cy: llight_shape[1],
        llight_rx: llight_shape[2],
        llight_ry: llight_shape[3],
        llight_feather: llight_shape[4],
        llight_rot: llight_shape[5],
        has_effect_grain,
        effect_grain,
        effect_grain_step,
        effect_seed_hi,
        effect_seed_lo,
    }
}

/// RAW 显影后处理（暗角提亮 → 去紫边）：全幅坐标按 `origin/full` 求值，含邻域仅向右/下读一格。
#[cfg(target_os = "macos")]
fn apply_raw_postprocess(
    session_handle: *mut core::ffi::c_void,
    texture: GpuTexture,
    request: &RawDevelopRequest,
    origin: (u32, u32),
    full: (u32, u32),
) -> Option<GpuTexture> {
    let Some(develop) = request.settings.develop else {
        return Some(texture);
    };
    if develop.vignette == 0 && develop.defringe == 0 {
        return Some(texture);
    }
    let unit = |value: u8| {
        f32::from(value.min(lumicraft_core::RAW_STRENGTH_MAX))
            / f32::from(lumicraft_core::RAW_STRENGTH_MAX)
    };
    let params = RawPostParams {
        origin_x: origin.0,
        origin_y: origin.1,
        full_w: full.0,
        full_h: full.1,
        vignette: unit(develop.vignette),
        defringe: unit(develop.defringe),
    };
    let (width, height) = (texture.width, texture.height);
    let mut out_handle: *mut core::ffi::c_void = std::ptr::null_mut();
    RAW_POST_RUNS.fetch_add(1, Ordering::Relaxed);
    let rc = unsafe {
        lc_preview_raw_postprocess(
            session_handle,
            texture.handle,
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
    drop(texture);
    Some(GpuTexture {
        handle: out_handle,
        width,
        height,
    })
}

/// 颜色/局部之后施加 O 格收尾：胶片辉光（有限邻域，ROI 已含 halo）→ 颗粒与构图后点光效。
#[cfg(target_os = "macos")]
fn apply_chain_finish(
    session_handle: *mut core::ffi::c_void,
    texture: GpuTexture,
    finish: Option<&ColorChainFinish>,
    origin: (u32, u32),
    full: (u32, u32),
) -> Option<GpuTexture> {
    let Some(finish) = finish else {
        return Some(texture);
    };
    let mut current = texture;
    let (width, height) = (current.width, current.height);
    if let Some(strength) = finish.film_glow
        && strength > 0.0
    {
        let radius = lumicraft_core::glow_radius(full.0, full.1);
        let weights = glow_kernel_weights(radius);
        let weight_count = u32::try_from(weights.len()).ok()?;
        let mut out_handle: *mut core::ffi::c_void = std::ptr::null_mut();
        GLOW_RUNS.fetch_add(1, Ordering::Relaxed);
        let rc = unsafe {
            lc_preview_film_glow(
                session_handle,
                current.handle,
                strength,
                radius,
                weights.as_ptr(),
                weight_count,
                &raw mut out_handle,
            )
        };
        if rc != 0 || out_handle.is_null() {
            if !out_handle.is_null() {
                unsafe { lc_preview_texture_destroy(out_handle) };
            }
            return None;
        }
        drop(current);
        current = GpuTexture {
            handle: out_handle,
            width,
            height,
        };
    }
    if finish.has_point_pass() {
        let params = build_finish_params(finish, origin, full);
        let mut out_handle: *mut core::ffi::c_void = std::ptr::null_mut();
        FINISH_RUNS.fetch_add(1, Ordering::Relaxed);
        let rc = unsafe {
            lc_preview_finish(
                session_handle,
                current.handle,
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
        drop(current);
        current = GpuTexture {
            handle: out_handle,
            width,
            height,
        };
    }
    Some(current)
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
#[allow(clippy::too_many_lines, reason = "逐字段按位纳入基础光色与邻域参数")]
fn stage_cache_key(
    source_key: &str,
    params: &ColorParams,
    ops: lumicraft_core::NeighborhoodOps,
    dst_w: u32,
    dst_h: u32,
) -> String {
    format!(
        "{source_key}|{dst_w}x{dst_h}|s{},{},f{}|e{}|wb{},{},{},{}|hd{},{},{}|l{},{},{},{},{}|c{},{}|v{},{}|sa{},{}|n{},{},{},{},{}",
        params.src_x,
        params.src_y,
        params.src_flip_y,
        params.exposure_gain.to_bits(),
        params.has_wb,
        params.wb_r.to_bits(),
        params.wb_g.to_bits(),
        params.wb_b.to_bits(),
        params.has_hdr,
        params.hdr_ev.to_bits(),
        params.has_light,
        params.light_brightness.to_bits(),
        params.light_highlights.to_bits(),
        params.light_shadows.to_bits(),
        params.light_whites.to_bits(),
        params.light_blacks.to_bits(),
        params.has_contrast,
        params.contrast.to_bits(),
        params.has_vibrance,
        params.vibrance.to_bits(),
        params.has_saturation,
        params.saturation.to_bits(),
        ops.denoise.to_bits(),
        ops.dehaze.to_bits(),
        ops.clarity.to_bits(),
        ops.texture.to_bits(),
        ops.sharpen.to_bits(),
    )
}

#[cfg(target_os = "macos")]
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "源/缓冲/目标/坐标/全幅尺寸与缓存来源键一次传入；前缀缓存与邻域分派集中在一处"
)]
fn run_chain_staged_texture(
    session: &mut Session,
    src_handle: *mut core::ffi::c_void,
    buffers: &ChainBuffers,
    chain: &ColorChain,
    dst_w: u32,
    dst_h: u32,
    origin: (u32, u32),
    full: (u32, u32),
    stage_source: Option<&str>,
) -> Option<GpuTexture> {
    let session_handle = session.handle;
    COLOR_CHAIN_RUNS.fetch_add(1, Ordering::Relaxed);
    let Some(ops) = chain.neighborhood.filter(|ops| !ops.is_identity()) else {
        let tex = color_kernel_texture(
            session_handle,
            src_handle,
            &buffers.params,
            &buffers.luts,
            &buffers.locals,
            &buffers.lut_samples,
            buffers.lut_size,
            &buffers.color_ops,
            &buffers.stops,
            dst_w,
            dst_h,
        )?;
        return apply_chain_finish(session_handle, tex, chain.finish.as_ref(), origin, full);
    };
    let color_from_nb = |nb_handle: *mut core::ffi::c_void| -> Option<GpuTexture> {
        let mut color_params = buffers.params;
        color_params.run_base = 0;
        color_params.run_color = 1;
        // 邻域输出已是目标尺寸、位图行序的独立纹理：颜色段不再按源偏移/翻转取值。
        color_params.src_x = 0;
        color_params.src_y = 0;
        color_params.src_flip_y = 0;
        color_params.local_count = u32::try_from(buffers.locals.len()).ok()?;
        color_kernel_texture(
            session_handle,
            nb_handle,
            &color_params,
            &buffers.luts,
            &buffers.locals,
            &buffers.lut_samples,
            buffers.lut_size,
            &buffers.color_ops,
            &buffers.stops,
            dst_w,
            dst_h,
        )
    };
    let cache_key =
        stage_source.map(|source| stage_cache_key(source, &buffers.params, ops, dst_w, dst_h));
    if let Some(key) = cache_key.as_deref()
        && let Some(pos) = session.stages.iter().position(|(k, _, _)| k == key)
    {
        STAGE_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
        let nb_handle = session.stages[pos].1.handle;
        let tex = color_from_nb(nb_handle)?;
        return apply_chain_finish(session_handle, tex, chain.finish.as_ref(), origin, full);
    }
    // CPU 顺序：点算子（基础光色）→ 邻域 → 曲线/LUT/创意调色/混色/分色/分级/黑白/局部 → O 格收尾。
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
        &[],
        &[],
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
    if let Some(key) = cache_key {
        let bytes = u64::from(dst_w) * u64::from(dst_h) * 16;
        if let Ok(lease) = strict_gpu_lease(session, bytes) {
            STAGE_CACHE_RUNS.fetch_add(1, Ordering::Relaxed);
            while session.stages.len() >= 2 {
                session.stages.remove(0);
            }
            session.stages.push((key, nb_tex, lease));
            let nb_ref = session.stages.last()?.1.handle;
            let tex = color_from_nb(nb_ref)?;
            return apply_chain_finish(session_handle, tex, chain.finish.as_ref(), origin, full);
        }
        // 预算不足以驻留阶段结果时仍用本次临时纹理完成当前帧，不因缓存记账失败回退 CPU。
    }
    let tex = color_from_nb(nb_tex.handle);
    drop(nb_tex);
    let tex = tex?;
    apply_chain_finish(session_handle, tex, chain.finish.as_ref(), origin, full)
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

#[cfg(all(test, target_os = "macos"))]
mod raw_post_tests {
    use super::*;
    use lumicraft_io::raw::RawDevelopSpec;

    fn synthetic_raw(width: u32, height: u32) -> WorkingImage {
        let mut data = vec![0f32; (width * height * 4) as usize];
        for y in 0..height {
            for x in 0..width {
                let i = ((y * width + x) * 4) as usize;
                let fx = x as f32 / (width - 1).max(1) as f32;
                let fy = y as f32 / (height - 1).max(1) as f32;
                data[i] = 0.08 + 0.85 * fx;
                data[i + 1] = 0.10 + 0.70 * fy;
                data[i + 2] = 0.06 + 0.55 * fx * fy;
                data[i + 3] = if (x + y) % 7 == 0 { 0.5 } else { 1.0 };
            }
        }
        // 高反差边缘上的品红窄带（去紫边只应削减这些像素）。
        for (x, y) in [(40u32, 30u32), (41, 30), (60, 45), (61, 46)] {
            let i = ((y * width + x) * 4) as usize;
            data[i] = 0.62;
            data[i + 1] = 0.22;
            data[i + 2] = 0.58;
        }
        WorkingImage::from_samples(width, height, width as usize * 4, data).unwrap()
    }

    fn post_request(vignette: u8, defringe: u8) -> RawDevelopRequest {
        RawDevelopRequest {
            settings: RawSettings {
                exposure_ev: 0.0,
                temperature_offset: 0.0,
                tint_offset: 0.0,
                develop: Some(RawDevelopSpec {
                    vignette,
                    defringe,
                    ..RawDevelopSpec::default()
                }),
            },
            scale: 1.0,
            region: None,
            exif_orientation: None,
        }
    }

    #[test]
    fn raw_postprocess_gpu_matches_core_and_region_halo() {
        let width = 120u32;
        let height = 90u32;
        let src = synthetic_raw(width, height);
        let gpu = PreviewGpu::new();
        let request = post_request(70, 55);
        let full = gpu
            .with_session(|session| {
                let tex = upload_texture(session.handle, &src)?;
                let out =
                    apply_raw_postprocess(session.handle, tex, &request, (0, 0), (width, height))?;
                out.read_f32(0, 0, out.width, out.height)
            })
            .flatten()
            .expect("GPU postprocess should run");
        let mut expected = src.as_slice().to_vec();
        lumicraft_core::apply_vignette(&mut expected, width, height, width, height, 70, 0, 0);
        lumicraft_core::apply_defringe(&mut expected, width, height, 55);
        let mut max_abs = 0f32;
        for (index, (got, want)) in full.iter().zip(expected.iter()).enumerate() {
            if index % 4 == 3 {
                assert_eq!(got.to_bits(), want.to_bits(), "alpha 必须保持");
                continue;
            }
            let diff = (got - want).abs();
            max_abs = max_abs.max(diff);
            let tolerance = 2.0e-4 * (1.0 + want.abs());
            assert!(
                diff <= tolerance,
                "sample {index}: got {got}, want {want} (tolerance {tolerance})"
            );
        }
        eprintln!("raw postprocess full: max_abs={max_abs:.6}");
        let changed = expected
            .iter()
            .zip(src.as_slice().iter())
            .any(|(a, b)| (a - b).abs() > 1e-4);
        assert!(changed, "夹具应实际触发暗角与去紫边");

        // 区域（含 1 格右/下邻域 halo）：核心像素须与整幅结果一致。
        let core = (28u32, 20u32, 44u32, 32u32);
        let x0 = core.0 - 1;
        let y0 = core.1 - 1;
        let x1 = (core.0 + core.2 + 1).min(width);
        let y1 = (core.1 + core.3 + 1).min(height);
        let (ew, eh) = (x1 - x0, y1 - y0);
        let mut region_data = vec![0f32; (ew * eh * 4) as usize];
        let stride = src.stride();
        for row in 0..eh as usize {
            let start = ((y0 as usize + row) * stride) + x0 as usize * 4;
            let len = ew as usize * 4;
            region_data[row * len..(row + 1) * len]
                .copy_from_slice(&src.as_slice()[start..start + len]);
        }
        let region_img = WorkingImage::from_samples(ew, eh, ew as usize * 4, region_data).unwrap();
        let region_out = gpu
            .with_session(|session| {
                let tex = upload_texture(session.handle, &region_img)?;
                let out = apply_raw_postprocess(
                    session.handle,
                    tex,
                    &request,
                    (x0, y0),
                    (width, height),
                )?;
                out.read_f32(0, 0, out.width, out.height)
            })
            .flatten()
            .expect("GPU region postprocess should run");
        for row in 0..core.3 as usize {
            for col in 0..core.2 as usize {
                let lx = core.0 as usize - x0 as usize + col;
                let ly = core.1 as usize - y0 as usize + row;
                let li = (ly * ew as usize + lx) * 4;
                let fi = ((core.1 as usize + row) * width as usize + core.0 as usize + col) * 4;
                for channel in 0..4 {
                    let got = region_out[li + channel];
                    let want = full[fi + channel];
                    assert!(
                        (got - want).abs() <= 2.0e-4 * (1.0 + want.abs()),
                        "region ({col},{row}) ch {channel}: got {got}, want {want}"
                    );
                }
            }
        }
    }
}
