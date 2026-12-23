//! V4-05 · 全局逐像素链 Metal 执行后端。
//!
//! 仅用于交互适窗候选：按 `PointwiseChain`（与 CPU `SampleStage` 同源的参数）在 GPU 上
//! 一次算完整条链；任何不可用、超预算或后端失败都返回 `None`，由调用方回退 CPU 候选。
//! 确认帧、100% 与导出仍由 CPU 正式路径求值，语义不变。
//!
//! 设备/命令/管线/缓冲都在 Objective-C 适配层（`pointwise_metal_bridge.m`）；shader 构建期
//! 预编译为 `.metallib`（无 metal 工具链时内嵌源码形态）；运行期不从工作树读源码。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "设备尺寸与参数块字段由有界像素尺寸/布尔标记换算"
)]

use lumicraft_core::{PointwiseChain, WorkingImage};

#[cfg(target_os = "macos")]
use std::sync::Mutex;

#[cfg(target_os = "macos")]
use crate::budget::BudgetKind;
use crate::budget::ResourceBudget;

/// 逐像素链 GPU 执行上下文（每个服务实例独立；内部串行）。
pub struct PointwiseGpu {
    #[cfg(target_os = "macos")]
    session: Mutex<Option<Session>>,
}

impl Default for PointwiseGpu {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for PointwiseGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PointwiseGpu").finish_non_exhaustive()
    }
}

impl PointwiseGpu {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            session: Mutex::new(None),
        }
    }

    /// 本进程是否有可用 Metal 设备（诊断/测试探测用）。
    #[must_use]
    #[allow(unsafe_code, reason = "只在定长 128 字节与 u32 输出缓冲上调用平台桥接")]
    pub fn available() -> bool {
        #[cfg(target_os = "macos")]
        {
            let mut name_buf = [0u8; 128];
            // SAFETY: 只在定长 128 字节输出缓冲上调用平台桥接。
            let rc = unsafe {
                lc_pointwise_metal_available(
                    name_buf.as_mut_ptr().cast::<std::ffi::c_char>(),
                    name_buf.len() as std::ffi::c_uint,
                )
            };
            rc == LC_PW_OK
        }
        #[cfg(not(target_os = "macos"))]
        {
            false
        }
    }

    /// 按同一份逐像素链求值；失败或不可用返回 `None`。
    ///
    /// `cache_key` 为 `Some` 时表示输入图跨帧不变（须由调用方保证同一键等价同一像素）；
    /// 命中同一键时跳过上传，仅重跑参数链。`budget` 为 `Some` 时 GPU 缓冲按两倍输出大小
    /// 持有一份 `Work` 租约（尺寸切换或服务释放时归还）。
    pub fn execute(
        &self,
        chain: &PointwiseChain,
        src: &WorkingImage,
        cache_key: Option<&str>,
        budget: Option<&ResourceBudget>,
    ) -> Option<WorkingImage> {
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (chain, src, cache_key, budget);
            None
        }
        #[cfg(target_os = "macos")]
        {
            self.execute_macos(chain, src, cache_key, budget)
        }
    }
}

#[cfg(target_os = "macos")]
type PwStatus = std::ffi::c_uint;

#[cfg(target_os = "macos")]
const LC_PW_OK: PwStatus = 0;

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
unsafe extern "C" {
    fn lc_pointwise_metal_available(
        name_out: *mut std::ffi::c_char,
        name_cap: PwStatus,
    ) -> PwStatus;
    fn lc_pointwise_metal_create(
        width: PwStatus,
        height: PwStatus,
        mlib: *const u8,
        mlib_len: usize,
        source: *const std::ffi::c_char,
        status_out: *mut PwStatus,
    ) -> *mut std::ffi::c_void;
    fn lc_pointwise_metal_destroy(handle: *mut std::ffi::c_void);
    fn lc_pointwise_metal_upload(
        handle: *mut std::ffi::c_void,
        src: *const f32,
        stride_samples: PwStatus,
    ) -> PwStatus;
    fn lc_pointwise_metal_run(
        handle: *mut std::ffi::c_void,
        params: *const std::ffi::c_void,
        params_len: PwStatus,
        dst: *mut f32,
    ) -> PwStatus;
}

#[cfg(all(target_os = "macos", lumicraft_has_pointwise_metallib))]
const PW_METALLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lc_pointwise.metallib"));
#[cfg(all(target_os = "macos", not(lumicraft_has_pointwise_metallib)))]
const PW_SHADER_SOURCE: &str = include_str!("../shaders/lc_pointwise.metal");

/// 与 `shaders/lc_pointwise.metal` 的 `PointwiseParams` 逐字段对齐（各 4 字节，共 19 项）。
#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct GpuParams {
    width: u32,
    height: u32,
    exposure_gain: f32,
    has_white_balance: u32,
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
}

#[cfg(target_os = "macos")]
impl GpuParams {
    fn from_chain(chain: &PointwiseChain, width: u32, height: u32) -> Self {
        let wb = chain.white_balance;
        let light = chain.light;
        let vibrance = chain.vibrance.map_or(0.0, |v| v.vibrance);
        let saturation = chain.saturation.map_or(0.0, |s| s.saturation);
        Self {
            width,
            height,
            exposure_gain: chain.exposure_gain,
            has_white_balance: u32::from(wb.is_some()),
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
        }
    }
}

#[cfg(target_os = "macos")]
struct Handle(*mut std::ffi::c_void);

// SAFETY: 句柄只在 `PointwiseGpu` 的 `Mutex` 内使用；Metal device/queue/pipeline 本身
// 支持跨线程使用，适配层不做跨句柄共享。
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
unsafe impl Send for Handle {}

#[cfg(target_os = "macos")]
struct Session {
    handle: Handle,
    width: u32,
    height: u32,
    cached_key: Option<String>,
    _buffer_lease: Option<crate::budget::BudgetLease>,
}

#[cfg(target_os = "macos")]
impl Drop for Session {
    #[allow(
        unsafe_code,
        reason = "句柄由 create 返回的 retained 对象持有，只在 Drop 释放一次"
    )]
    fn drop(&mut self) {
        unsafe { lc_pointwise_metal_destroy(self.handle.0) };
    }
}

#[cfg(target_os = "macos")]
impl PointwiseGpu {
    #[allow(
        unsafe_code,
        clippy::too_many_lines,
        reason = "建会话/上传/计算/回读共用同一把锁与回退出口，桥接调用边界已逐项校验"
    )]
    fn execute_macos(
        &self,
        chain: &PointwiseChain,
        src: &WorkingImage,
        cache_key: Option<&str>,
        budget: Option<&ResourceBudget>,
    ) -> Option<WorkingImage> {
        let width = src.width();
        let height = src.height();
        if width == 0 || height == 0 {
            return None;
        }
        let row_samples = usize::try_from(u64::from(width).checked_mul(4)?).ok()?;
        if src.stride() < row_samples {
            return None;
        }
        let stride = PwStatus::try_from(src.stride()).ok()?;
        let mut guard = self.session.lock().ok()?;
        let matches_shape = guard
            .as_ref()
            .is_some_and(|session| session.width == width && session.height == height);
        if !matches_shape {
            // 旧尺寸会话先释放（含缓冲租约与 ObjC 对象），再按新尺寸重建。
            *guard = None;
            let lease = match budget {
                Some(resource) => {
                    let one = ResourceBudget::estimate_work_bytes(width, height).ok()?;
                    let staging = one.checked_mul(2)?;
                    Some(resource.try_acquire(BudgetKind::Work, staging).ok()?)
                }
                None => None,
            };
            let mut status: PwStatus = 0;
            let raw = create_context(width, height, std::ptr::addr_of_mut!(status));
            if raw.is_null() || status != LC_PW_OK {
                return None;
            }
            *guard = Some(Session {
                handle: Handle(raw),
                width,
                height,
                cached_key: None,
                _buffer_lease: lease,
            });
        }
        let session = guard.as_mut()?;
        let upload_needed = !(cache_key.is_some() && session.cached_key.as_deref() == cache_key);
        if upload_needed {
            // SAFETY: `src.as_slice()` 至少覆盖 `src.stride() * height` 个样本（工作图不变量），
            // 适配层按行跨距只读有效行；`stride` 已由上面的 checked 转换验证。
            let rc = unsafe {
                lc_pointwise_metal_upload(session.handle.0, src.as_slice().as_ptr(), stride)
            };
            if rc != LC_PW_OK {
                *guard = None;
                return None;
            }
            session.cached_key = cache_key.map(str::to_owned);
        }
        let params = GpuParams::from_chain(chain, width, height);
        let total = row_samples.checked_mul(height as usize)?;
        let mut data = vec![0f32; total];
        let params_len = PwStatus::try_from(core::mem::size_of::<GpuParams>()).ok()?;
        // SAFETY: 参数块按 repr(C) 与 shader 结构逐字段对齐；`data` 恰为 width*height*4 个
        // f32；调用同步返回，返回后不再有对 `data` 的写入。
        let rc = unsafe {
            lc_pointwise_metal_run(
                session.handle.0,
                std::ptr::from_ref(&params).cast(),
                params_len,
                data.as_mut_ptr(),
            )
        };
        if rc != LC_PW_OK {
            *guard = None;
            return None;
        }
        WorkingImage::from_samples(width, height, row_samples, data).ok()
    }
}

#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "只在构建期随包 shader（metallib 或内嵌源码）上建 Metal 管线"
)]
fn create_context(width: u32, height: u32, status: *mut PwStatus) -> *mut std::ffi::c_void {
    #[cfg(lumicraft_has_pointwise_metallib)]
    {
        unsafe {
            lc_pointwise_metal_create(
                width,
                height,
                PW_METALLIB.as_ptr(),
                PW_METALLIB.len(),
                std::ptr::null(),
                status,
            )
        }
    }
    #[cfg(not(lumicraft_has_pointwise_metallib))]
    {
        let source = std::ffi::CString::new(PW_SHADER_SOURCE).ok();
        match source {
            Some(source) => unsafe {
                lc_pointwise_metal_create(
                    width,
                    height,
                    std::ptr::null(),
                    0,
                    source.as_ptr(),
                    status,
                )
            },
            None => std::ptr::null_mut(),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn params_layout_matches_shader_struct() {
        #[cfg(target_os = "macos")]
        {
            assert_eq!(core::mem::size_of::<super::GpuParams>(), 19 * 4);
        }
    }
}
