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

use lumicraft_core::WorkingImage;
use lumicraft_io::{RawSettings, neutral_targets};

use std::ffi::CString;
use std::sync::Mutex;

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

/// 跨帧复用的预览 GPU 会话（设备/队列/CIContext 共享）。内部串行。
pub struct PreviewGpu {
    #[cfg(target_os = "macos")]
    inner: Mutex<Option<Session>>,
}

struct Session {
    #[cfg(target_os = "macos")]
    handle: *mut core::ffi::c_void,
}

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

impl PreviewGpu {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            inner: Mutex::new(None),
        }
    }

    #[cfg(target_os = "macos")]
    fn with_session<R>(&self, f: impl FnOnce(*mut core::ffi::c_void) -> R) -> Option<R> {
        let mut guard = self.inner.lock().ok()?;
        if guard.is_none() {
            let mut status: Status = 0;
            let handle = unsafe { lc_preview_create(&raw mut status) };
            if handle.is_null() || status != LC_PM_OK {
                return None;
            }
            *guard = Some(Session { handle });
        }
        let session = guard.as_ref()?;
        Some(f(session.handle))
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
            let (neutral_temperature, neutral_tint) = neutral_targets(
                lumicraft_io::RawNeutral {
                    temperature: filter.native_temperature,
                    tint: filter.native_tint,
                },
                &request.settings,
            )
            .ok()?;
            let develop = request.settings.develop;
            let unit =
                |percent: u8| f32::from(percent) / f32::from(lumicraft_core::RAW_STRENGTH_MAX);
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
            self.with_session(|session| {
                let mut status: Status = 0;
                let mut out_w = 0u32;
                let mut out_h = 0u32;
                let handle = unsafe {
                    lc_raw_develop_texture(
                        session,
                        filter.handle,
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
            let width = image.width();
            let height = image.height();
            let stride = u32::try_from(image.stride()).ok()?;
            self.with_session(|session| {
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
                    return None;
                }
                Some(GpuTexture {
                    handle,
                    width,
                    height,
                })
            })?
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
                    lc_preview_texture_to_srgb8(session, texture.handle, out.as_mut_ptr())
                };
                if rc == 0 { Some(out) } else { None }
            })?
        }
    }
}
