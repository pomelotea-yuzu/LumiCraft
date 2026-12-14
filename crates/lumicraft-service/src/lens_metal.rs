//! C33 · 散景 Metal 后端：把平台无关窄接口 [`LensBlurKernel`] 接到随包 Metal 适配层。
//!
//! 只在 macOS 编译与装载：shader 源码构建期经 `include_str!` 编进二进制，运行期不从
//! 工作树找源码、不联网、不依赖现装工具。设备、命令与缓冲都在 Objective-C 适配层，
//! 核心与 Tauri 都不搬线性图。失败返回稳定状态码，不静默回退 CPU。
//!
//! 方向表与参数口径严格复刻 core 的 `apply_lens_blur`／`unit_disk`（R05 冻结解释）：
//! 近侧距离用盘偏移、引导中性、17 盘点×四子 tap、透明清零、无效深度保原、alpha 保留。
//! 任一口径变化都必须同步更新本表与 `shaders/lc_lens_blur.metal`，并由同目标对照锁定。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    reason = "方向表/半径/强度与 C 参数块换算由有界 P 格钳制，集中在本适配层"
)]

use std::ffi::{c_char, c_uint, c_void};
use std::fmt;
use std::sync::Arc;

use lumicraft_core::{
    LENS_STRENGTH_MAX, LensBlurKernel, LensExecError, install_lens_kernel, max_blur_radius,
    require_lens_backend, smoothstep,
};

use crate::EditorService;
use crate::budget::{BudgetKind, ResourceBudget};
use crate::error::ServiceError;

#[allow(unsafe_code)]
type LensStatus = c_uint;

#[cfg(target_os = "macos")]
type StopFn = extern "C" fn(*const c_void) -> c_uint;

#[cfg(target_os = "macos")]
struct StopContext<'a>(Option<&'a dyn Fn() -> bool>);

#[cfg(target_os = "macos")]
#[allow(
    unsafe_code,
    reason = "native bridge invokes this only synchronously with the current stack context"
)]
extern "C" fn stop_requested(context: *const c_void) -> c_uint {
    // SAFETY: the only caller is given a non-null, live StopContext for the
    // duration of the call; it must not retain or call this pointer on the GPU.
    let check = unsafe { &*context.cast::<StopContext<'_>>() };
    let cancelled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        check.0.is_some_and(|f| f())
    }));
    c_uint::from(cancelled.unwrap_or(true))
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
unsafe extern "C" {
    fn lc_lens_metal_available(name_out: *mut c_char, name_cap: c_uint) -> LensStatus;
    fn lc_lens_metal_max_threads(out: *mut c_uint) -> LensStatus;
    #[cfg(not(lumicraft_has_metallib))]
    #[allow(clippy::too_many_arguments, reason = "与 C 适配层固定参数块一一对应")]
    fn lc_lens_metal_apply(
        dst: *mut f32,
        depth: *const f32,
        width: c_uint,
        height: c_uint,
        band_rows: c_uint,
        focus: f32,
        strength: f32,
        rmax: f32,
        rnear: f32,
        do_near: c_uint,
        units: *const f32,
        source: *const c_char,
        stop: Option<StopFn>,
        context: *const c_void,
        status_out: *mut LensStatus,
    ) -> LensStatus;
    #[cfg(lumicraft_has_metallib)]
    #[allow(clippy::too_many_arguments, reason = "与 C 适配层固定参数块一一对应")]
    fn lc_lens_metal_apply_mlib(
        dst: *mut f32,
        depth: *const f32,
        width: c_uint,
        height: c_uint,
        band_rows: c_uint,
        focus: f32,
        strength: f32,
        rmax: f32,
        rnear: f32,
        do_near: c_uint,
        units: *const f32,
        library_bytes: *const u8,
        library_len: usize,
        stop: Option<StopFn>,
        context: *const c_void,
        status_out: *mut LensStatus,
    ) -> LensStatus;
}

const LC_LENS_OK: LensStatus = 0;
#[cfg(target_os = "macos")]
const LC_LENS_CANCELLED: LensStatus = 7;

/// 随包 shader 的两种发布形态（D1）：有完整 Xcode 的 metal 工具链时构建期产出
/// `.metallib` 并经 `newLibraryWithData` 装载；无工具链时内嵌源码、运行期建库。
/// 身份串带形态与长度（`mlib<len>` / `src<len>`），执行/缓存键随之区分，不进成像身份。
#[cfg(lumicraft_has_metallib)]
const LENS_METALLIB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/lc_lens_blur.metallib"));
#[cfg(not(lumicraft_has_metallib))]
const LENS_SHADER_SOURCE: &str = include_str!("../shaders/lc_lens_blur.metal");
#[cfg(lumicraft_has_metallib)]
const LENS_BUNDLE: (&str, usize) = ("mlib", LENS_METALLIB.len());
#[cfg(not(lumicraft_has_metallib))]
const LENS_BUNDLE: (&str, usize) = ("src", LENS_SHADER_SOURCE.len());
const LENS_SHADER_VERSION: &str = "c33.metal.r1";

const PI: f32 = core::f32::consts::PI;

/// 与 core `unit_disk()` 完全一致：0.35/0.80 两圈各八点，phase 0°/22.5°，每 45° 递增。
/// 展开成 32 个 float（16 个 float2）供 Metal buffer(3) 消费。
fn lens_units_f32() -> [f32; 32] {
    let mut out = [0.0f32; 32];
    let mut k = 0usize;
    for (scale, phase_deg) in [(0.35f32, 0.0f32), (0.80f32, 22.5f32)] {
        let phase = phase_deg.to_radians();
        for i in 0..8 {
            let angle = phase + (i as f32) * (PI / 4.0);
            out[k * 2] = scale * angle.cos();
            out[k * 2 + 1] = scale * angle.sin();
            k += 1;
        }
    }
    out
}

/// 散景 Metal 后端实例。构造即探测设备；不可用时 `new` 返回明确错误，不产生"伪成功"后端。
#[derive(Debug, Clone)]
pub struct MetalLensKernel {
    device_name: String,
    identity: String,
    max_threads: u32,
    band_rows: u32,
    /// T05：正式路径注入；每次执行前按工作窗峰值预留，租约持有到最后持有者退出。
    /// 无预算实例（纯核对照/身份探测）仍可运行，但只用于测试与诊断。
    budget: Option<Arc<ResourceBudget>>,
}

/// T05/D3 · 一次散景核心的 GPU 工作窗峰值字节上界（行带执行，checked）。
///
/// One reused Metal input/scale/output/parameter window plus a host copy of
/// the immediately preceding original pad rows (not a full immutable O copy).
pub const LENS_BAND_ROWS: u32 = 64;

#[must_use]
pub fn lens_work_window_bytes(width: u32, height: u32) -> Option<u64> {
    window_bytes(width, height, LENS_BAND_ROWS)
}

fn window_bytes(width: u32, height: u32, band: u32) -> Option<u64> {
    // A full RGBA input must fit the ABI even though the window does not grow by height.
    u64::from(width)
        .checked_mul(u64::from(height))?
        .checked_mul(16)?;
    let rows_out = height.min(band);
    let pad = max_blur_radius(width, height).checked_add(2)?;
    let buf_rows = rows_out.checked_add(pad.checked_mul(2)?)?.min(height);
    let w = u64::from(width);
    let round_page = |bytes: u64| bytes.checked_add(16383).map(|len| len & !16383);
    let color = round_page(w.checked_mul(u64::from(buf_rows))?.checked_mul(16)?)?;
    let depth = round_page(w.checked_mul(u64::from(buf_rows))?.checked_mul(4)?)?;
    let output = round_page(w.checked_mul(u64::from(rows_out))?.checked_mul(16)?)?;
    let past = round_page(w.checked_mul(u64::from(pad.min(height)))?.checked_mul(16)?)?;
    color
        .checked_add(depth)?
        .checked_add(output)?
        .checked_add(past)?
        .checked_add(2 * 16384)
}

impl MetalLensKernel {
    /// 探测可用 Metal 设备并记录身份。任何失败都返回 [`LensExecError::Unavailable`]。
    ///
    /// # Errors
    ///
    /// 设备不可用或能力探测失败。
    pub fn new() -> Result<Self, LensExecError> {
        #[cfg(not(target_os = "macos"))]
        {
            Err(LensExecError::Unavailable)
        }
        #[cfg(target_os = "macos")]
        {
            let mut name_buf = [0u8; 128];
            let mut max_threads = 0u32;
            #[allow(unsafe_code, reason = "只在定长 128 字节与 u32 输出缓冲上调用平台桥接")]
            let rc = unsafe {
                lc_lens_metal_available(
                    name_buf.as_mut_ptr().cast::<c_char>(),
                    name_buf.len() as c_uint,
                )
            };
            if rc != LC_LENS_OK {
                return Err(LensExecError::Unavailable);
            }
            #[allow(unsafe_code, reason = "只写栈上 u32")]
            let rc2 = unsafe { lc_lens_metal_max_threads(std::ptr::addr_of_mut!(max_threads)) };
            if rc2 != LC_LENS_OK {
                return Err(LensExecError::Unavailable);
            }
            let end = name_buf
                .iter()
                .position(|b| *b == 0)
                .unwrap_or(name_buf.len());
            let device_name = String::from_utf8_lossy(&name_buf[..end]).into_owned();
            let identity = format!(
                "lens-kernel:metal:{LENS_SHADER_VERSION}:{}{}:{}",
                LENS_BUNDLE.0, LENS_BUNDLE.1, device_name
            );
            Ok(Self {
                device_name,
                identity,
                max_threads,
                band_rows: LENS_BAND_ROWS,
                budget: None,
            })
        }
    }

    /// 正式路径：注入预算，使每次执行的工作窗峰值先租后分配（T05）。
    #[must_use]
    pub fn with_budget(mut self, budget: Arc<ResourceBudget>) -> Self {
        self.budget = Some(budget);
        self
    }

    /// Exercise a second legal Metal window without changing pixel semantics.
    #[doc(hidden)]
    #[must_use]
    pub fn with_band_rows_for_evidence(mut self, rows: u32) -> Self {
        self.band_rows = rows.clamp(1, 128);
        self
    }

    /// 本后端是否已接入预算账本（诊断/回执用）。
    #[must_use]
    pub fn has_budget(&self) -> bool {
        self.budget.is_some()
    }

    /// 随包 shader 身份（版本 + 内嵌源码长度），供执行回执登记，不进成像身份。
    #[must_use]
    pub fn shader_identity(&self) -> &str {
        &self.identity
    }

    /// 探测到的设备名（诊断用，不含用户内容）。
    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// 设备支持的 threadgroup 最大线程数（诊断用）。
    #[must_use]
    pub fn max_threads_per_group(&self) -> u32 {
        self.max_threads
    }
}

thread_local! {
    static PREPAID_WINDOW: std::cell::RefCell<Option<crate::budget::BudgetLease>> = const { std::cell::RefCell::new(None) };
}

/// Retain a window grant allocated atomically with the producer's host phase.
/// A different budget or a larger actual window cannot borrow this allowance.
pub(crate) fn with_window_grant<T>(
    grant: Option<crate::budget::BudgetLease>,
    f: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<crate::budget::BudgetLease>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PREPAID_WINDOW.with(|cell| cell.replace(self.0.take()));
        }
    }
    let _restore = Restore(PREPAID_WINDOW.with(|cell| cell.replace(grant)));
    f()
}

impl fmt::Display for MetalLensKernel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.identity)
    }
}

impl LensBlurKernel for MetalLensKernel {
    fn identity(&self) -> &str {
        &self.identity
    }

    fn apply(
        &self,
        src: &mut [f32],
        depth: &[f32],
        guide: &[f32],
        width: u32,
        height: u32,
        focus: f32,
        strength_percent: u8,
    ) -> Result<(), LensExecError> {
        self.apply_controlled(
            src,
            depth,
            guide,
            width,
            height,
            focus,
            strength_percent,
            None,
        )
    }

    #[allow(
        clippy::too_many_lines,
        reason = "native launch variants share the same leased lifetime and error mapping"
    )]
    fn apply_controlled(
        &self,
        src: &mut [f32],
        depth: &[f32],
        guide: &[f32],
        width: u32,
        height: u32,
        focus: f32,
        strength_percent: u8,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<(), LensExecError> {
        if cancel.is_some_and(|f| f()) {
            return Err(LensExecError::Cancelled);
        }
        let (w, h) = (width as usize, height as usize);
        let pixels = w.checked_mul(h).ok_or(LensExecError::Shape)?;
        if src.len() != pixels * 4 || depth.len() != pixels || guide.len() != pixels {
            return Err(LensExecError::Shape);
        }
        let u = f32::from(strength_percent) / LENS_STRENGTH_MAX as f32;
        if u <= 0.0 {
            return Ok(()); // 零强度：合法旁路，与 CPU 一致，且不占工作窗额度。
        }

        // T05：分配/提交前按工作窗峰值原子预留；租约持有到本函数返回（最后持有者退租）。
        // 无预算实例（纯核对照/诊断）跳过记账；正式路径必带预算。
        let _window_lease = if let Some(budget) = &self.budget {
            let needed = window_bytes(width, height, self.band_rows).ok_or(LensExecError::Shape)?;
            if PREPAID_WINDOW.with(|cell| {
                cell.borrow()
                    .as_ref()
                    .is_some_and(|grant| grant.covers(budget, BudgetKind::Work, needed))
            }) {
                None
            } else {
                Some(match budget.try_acquire(BudgetKind::Work, needed) {
                    Ok(lease) => lease,
                    Err(ServiceError::BudgetOverLimit(_)) => return Err(LensExecError::OverLimit),
                    Err(ServiceError::Budget(_)) => return Err(LensExecError::Contended),
                    Err(_) => return Err(LensExecError::Unavailable),
                })
            }
        } else {
            None
        };
        let rmax = max_blur_radius(width, height);
        let rnear = u * rmax as f32 * smoothstep(0.025, 0.70, (1.0f32 - focus).abs());
        let do_near: c_uint = u32::from(rnear >= 0.5);
        let units = lens_units_f32();
        let mut status: LensStatus = LC_LENS_OK;

        #[cfg(not(target_os = "macos"))]
        {
            let _ = (depth, rmax, rnear, do_near, units, &mut status);
            Err(LensExecError::Unavailable)
        }
        #[cfg(target_os = "macos")]
        {
            let context = StopContext(cancel);
            let context = std::ptr::from_ref(&context).cast();
            let stop = cancel.map(|_| stop_requested as StopFn);
            #[cfg(lumicraft_has_metallib)]
            #[allow(
                clippy::too_many_arguments,
                unsafe_code,
                reason = "与 C 适配层固定参数块一一对应，缓冲形状已由上方 checked 校验"
            )]
            let rc = unsafe {
                lc_lens_metal_apply_mlib(
                    src.as_mut_ptr(),
                    depth.as_ptr(),
                    width,
                    height,
                    self.band_rows,
                    focus,
                    u,
                    rmax as f32,
                    rnear,
                    do_near,
                    units.as_ptr(),
                    LENS_METALLIB.as_ptr(),
                    LENS_METALLIB.len(),
                    stop,
                    context,
                    std::ptr::addr_of_mut!(status),
                )
            };
            #[cfg(not(lumicraft_has_metallib))]
            let rc = {
                let source = std::ffi::CString::new(LENS_SHADER_SOURCE)
                    .map_err(|_| LensExecError::Unavailable)?;
                #[allow(
                    clippy::too_many_arguments,
                    unsafe_code,
                    reason = "与 C 适配层固定参数块一一对应，缓冲形状已由上方 checked 校验"
                )]
                unsafe {
                    lc_lens_metal_apply(
                        src.as_mut_ptr(),
                        depth.as_ptr(),
                        width,
                        height,
                        self.band_rows,
                        focus,
                        u,
                        rmax as f32,
                        rnear,
                        do_near,
                        units.as_ptr(),
                        source.as_ptr(),
                        stop,
                        context,
                        std::ptr::addr_of_mut!(status),
                    )
                }
            };
            if rc == LC_LENS_OK {
                Ok(())
            } else {
                // Bridge ABI: device/library/pipeline are a configuration or
                // resource failure. Only submission/completion failures retry.
                Err(match rc {
                    LC_LENS_CANCELLED => LensExecError::Cancelled,
                    1..=4 => LensExecError::Unavailable,
                    5 => LensExecError::Shape,
                    _ => LensExecError::Backend,
                })
            }
        }
    }
}

/// 启动期 Metal 后端安装结果（只含身份/能力，不含路径或内容）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LensBackendStartup {
    /// 后端身份（含 shader 版本与设备名），进启动日志，不进成像身份。
    pub identity: String,
    /// 探测到的设备名。
    pub device: String,
    /// 设备支持的 threadgroup 最大线程数。
    pub max_threads: u32,
}

impl EditorService {
    /// 正式启动期安装散景 Metal 后端为默认路径。
    ///
    /// 无论成功与否都声明"本进程要求平台后端"（D3）：Metal 不可用时 `lens_exec::apply`
    /// 显式失败，不静默回退 CPU。成功后该进程的散景默认走 Metal；测试进程不调用本方法，
    /// 保持可移植 CPU 参照。
    ///
    /// # Errors
    ///
    /// Metal 设备不可用或能力探测失败，返回 [`LensExecError::Unavailable`]。
    pub fn install_default_lens_backend(&self) -> Result<LensBackendStartup, LensExecError> {
        require_lens_backend();
        // T05：正式后端注入预算账本，每次执行的工作窗峰值先租后分配。
        let kernel = MetalLensKernel::new()?.with_budget(Arc::clone(self.budget()));
        let startup = LensBackendStartup {
            identity: kernel.identity().to_owned(),
            device: kernel.device_name().to_owned(),
            max_threads: kernel.max_threads_per_group(),
        };
        install_lens_kernel(std::sync::Arc::new(kernel));
        Ok(startup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lens_units_match_disk_geometry() {
        let units = lens_units_f32();
        assert_eq!(units.len(), 32);
        // 两圈半径分别恒为 0.35 / 0.80（浮点容差内）。
        for i in 0..8 {
            let r0 = (units[i * 2].powi(2) + units[i * 2 + 1].powi(2)).sqrt();
            let r1 = (units[(8 + i) * 2].powi(2) + units[(8 + i) * 2 + 1].powi(2)).sqrt();
            assert!((r0 - 0.35).abs() < 1e-5, "r0={r0}");
            assert!((r1 - 0.80).abs() < 1e-5, "r1={r1}");
        }
    }

    #[test]
    fn shader_bundle_is_embedded() {
        // 两种发布形态都随二进制带入：无 metal 工具链时内嵌源码，有工具链时内嵌预编译库。
        #[cfg(not(lumicraft_has_metallib))]
        {
            assert!(LENS_SHADER_SOURCE.contains("lc_lens_blur_kernel"));
            assert!(LENS_SHADER_SOURCE.contains("float3"));
            assert!(!LENS_SHADER_SOURCE.contains("half"));
            assert_eq!(LENS_BUNDLE.0, "src");
        }
        #[cfg(lumicraft_has_metallib)]
        {
            assert!(LENS_METALLIB.len() > 64, "metallib 应非空");
            assert_eq!(LENS_BUNDLE.0, "mlib");
            assert_eq!(LENS_BUNDLE.1, LENS_METALLIB.len());
        }
    }
}
