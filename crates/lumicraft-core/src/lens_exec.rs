//! C33 · 平台无关的散景执行窄接口（D1／D2）。
//!
//! 核心只认这一段：`src` 是完整照片格 P（首发 P=O）的非预乘线性 RGBA，`depth`／`guide`
//! 是同格已经采样好的场；参数含完整照片格尺寸、焦点与强度。平台对象（Metal 设备、命令、
//! 资源）留在适配层，由服务注入，核心不认识也不经 Tauri 搬线性图。
//!
//! 未安装后端时走可移植 CPU 参照 [`crate::apply_lens_blur`]，与 C21 历史路径逐位一致；
//! 安装后端后失败显式上报，不静默回退。回执身份由后端提供，不进 `imaging_id`／
//! `plan_id`／`develop_key`——配方与执行身份分开。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::too_many_arguments,
    clippy::unnecessary_literal_bound,
    reason = "格尺寸/强度由有界 P 格钳制；窄接口参数组与 trait 身份签名对 CPU/Metal 后端一致"
)]

use std::cell::RefCell;
use std::fmt;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// 后端执行失败。稳定诊断码，不携带设备细节、路径或内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LensExecError {
    /// The owner no longer accepts this production attempt.
    Cancelled,
    /// 输入形状不符（RGBA／depth／guide 长度与格尺寸不一致）。
    Shape,
    /// 平台后端不可用（设备、资源或 shader 编译失败）。
    Unavailable,
    /// 后端执行或读回失败。
    Backend,
    /// 工作窗按最小合法单元仍超分项硬上限（不可重试）。
    OverLimit,
    /// 工作窗被现有占用临时挡住（可重试，不提高额度）。
    Contended,
}

impl fmt::Display for LensExecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("lens_exec.cancelled"),
            Self::Shape => f.write_str("lens_exec.shape"),
            Self::Unavailable => f.write_str("lens_exec.unavailable"),
            Self::Backend => f.write_str("lens_exec.backend"),
            Self::OverLimit => f.write_str("lens_exec.over_limit"),
            Self::Contended => f.write_str("lens_exec.contended"),
        }
    }
}

impl std::error::Error for LensExecError {}

/// 平台无关的散景核窄接口。
///
/// 与 [`crate::apply_lens_blur`] 同语义：线性域预乘混色、盘偏移近侧门控、透明清零、
/// 无效深度保原值、接收点 alpha 逐点保留。后端只在"执行身份"上可见。
pub trait LensBlurKernel: fmt::Debug + Send + Sync {
    /// 后端身份（含实现与随包资源版本），只进执行回执。
    fn identity(&self) -> &str;

    /// 在完整格上执行一次散景，结果写回 `src`。
    ///
    /// # Errors
    ///
    /// 形状不符、后端不可用或执行／读回失败时返回对应 [`LensExecError`]。
    fn apply(
        &self,
        src: &mut [f32],
        depth: &[f32],
        guide: &[f32],
        width: u32,
        height: u32,
        focus: f32,
        strength_percent: u8,
    ) -> Result<(), LensExecError>;

    /// Cancellation-aware entry. Backends which split commands override this to
    /// stop before submitting another unit while keeping the current unit alive.
    ///
    /// # Errors
    /// The attempt was cancelled, or the backend failed as in [`Self::apply`].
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
        self.apply(src, depth, guide, width, height, focus, strength_percent)?;
        if cancel.is_some_and(|f| f()) {
            return Err(LensExecError::Cancelled);
        }
        Ok(())
    }
}

/// 可移植 CPU 参照后端：逐位等同 [`crate::apply_lens_blur`]。
#[derive(Debug, Default, Clone, Copy)]
pub struct CpuLensKernel;

impl LensBlurKernel for CpuLensKernel {
    fn identity(&self) -> &str {
        "lens-kernel:cpu:1"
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
        let (w, h) = (width as usize, height as usize);
        let pixels = w.checked_mul(h).ok_or(LensExecError::Shape)?;
        if src.len() != pixels * 4 || depth.len() != pixels || guide.len() != pixels {
            return Err(LensExecError::Shape);
        }
        crate::apply_lens_blur(src, depth, guide, width, height, focus, strength_percent);
        Ok(())
    }
}

thread_local! {
    static THREAD_KERNEL: RefCell<Option<Arc<dyn LensBlurKernel>>> =
        const { RefCell::new(None) };
}

static GLOBAL_KERNEL: RwLock<Option<Arc<dyn LensBlurKernel>>> = RwLock::new(None);

/// 进程是否已声明"本后端必需"（正式 app 启动时置位，D3：Metal 不可用不静默回退 CPU）。
/// 测试进程不置位，保持可移植 CPU 参照的历史行为。
static REQUIRED: AtomicBool = AtomicBool::new(false);

/// 声明本进程要求平台后端（散景默认路径不得静默回退 CPU）。
pub fn require_backend() {
    REQUIRED.store(true, Ordering::Relaxed);
}

/// 本进程是否已声明要求平台后端。
#[must_use]
pub fn is_backend_required() -> bool {
    REQUIRED.load(Ordering::Relaxed)
}

struct RestoreThreadKernel(Option<Arc<dyn LensBlurKernel>>);

impl Drop for RestoreThreadKernel {
    fn drop(&mut self) {
        let taken = self.0.take();
        THREAD_KERNEL.with(|cell| *cell.borrow_mut() = taken);
    }
}

/// 安装进程级后端（正式服务注入点）。后续未显式覆盖的执行都走它。
pub fn install(kernel: Arc<dyn LensBlurKernel>) {
    let mut guard = GLOBAL_KERNEL
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = Some(kernel);
}

/// 卸载进程级后端，回到可移植 CPU 参照。
pub fn uninstall() {
    let mut guard = GLOBAL_KERNEL
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *guard = None;
}

/// 当前进程后端身份（未安装时为 `None`）。
#[must_use]
pub fn installed_identity() -> Option<String> {
    let guard = GLOBAL_KERNEL
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    guard.as_ref().map(|k| k.identity().to_owned())
}

/// 当前线程实际生效的后端身份：线程级覆盖优先，其次进程级；均无时为 `None`（CPU 参照）。
/// 供执行回执如实登记本次派工的真实后端，不改执行路由。
#[must_use]
pub fn current_identity() -> Option<String> {
    let thread_kernel = THREAD_KERNEL.with(|cell| cell.borrow().clone());
    if let Some(kernel) = thread_kernel {
        return Some(kernel.identity().to_owned());
    }
    installed_identity()
}

/// 仅在本次调用的线程上指定后端，`closure` 返回（含 panic）后自动恢复。并发测试隔离。
pub fn with_kernel<R>(kernel: Arc<dyn LensBlurKernel>, closure: impl FnOnce() -> R) -> R {
    let previous = THREAD_KERNEL.with(|cell| cell.borrow_mut().replace(kernel));
    let _restore = RestoreThreadKernel(previous);
    closure()
}

/// One completed call to the current full-photo core. Multiple calls must not
/// silently be presented as one full core (e.g. if a future producer tiles it).
#[derive(Debug, Default, PartialEq, Eq)]
pub enum CapturedLensCore {
    #[default]
    None,
    Whole {
        backend: String,
        width: u32,
        height: u32,
    },
    Multiple,
}

thread_local! {
    static CAPTURE: RefCell<Option<CapturedLensCore>> = const { RefCell::new(None) };
}

/// Observe actual successful backend returns on this thread, not selection or
/// plan inspection. The scope restores any outer observer even on unwind.
pub fn capture_lens_core<T>(f: impl FnOnce() -> T) -> (T, CapturedLensCore) {
    struct Restore(Option<CapturedLensCore>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CAPTURE.with(|slot| slot.replace(self.0.take()));
        }
    }
    let _restore = Restore(CAPTURE.with(|slot| slot.replace(Some(CapturedLensCore::None))));
    let result = f();
    let core = CAPTURE.with(|slot| slot.take().unwrap_or_default());
    (result, core)
}

fn apply_captured(
    kernel: &dyn LensBlurKernel,
    src: &mut [f32],
    depth: &[f32],
    guide: &[f32],
    width: u32,
    height: u32,
    focus: f32,
    strength_percent: u8,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<(), LensExecError> {
    kernel.apply_controlled(
        src,
        depth,
        guide,
        width,
        height,
        focus,
        strength_percent,
        cancel,
    )?;
    if strength_percent != 0 {
        CAPTURE.with(|slot| {
            if let Some(core) = slot.borrow_mut().as_mut() {
                *core = if *core == CapturedLensCore::None {
                    CapturedLensCore::Whole {
                        backend: kernel.identity().to_owned(),
                        width,
                        height,
                    }
                } else {
                    CapturedLensCore::Multiple
                };
            }
        });
    }
    Ok(())
}

/// 正式执行入口：线程级覆盖 → 进程级后端 → 可移植 CPU 参照。
///
/// # Errors
///
/// 选中的后端报告形状不符、不可用或执行失败时返回对应 [`LensExecError`]；不静默回退。
pub fn apply(
    src: &mut [f32],
    depth: &[f32],
    guide: &[f32],
    width: u32,
    height: u32,
    focus: f32,
    strength_percent: u8,
) -> Result<(), LensExecError> {
    apply_with_cancel(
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

/// Dispatch actual work with a borrowed cancellation predicate for this attempt.
///
/// # Errors
/// Cancellation, incompatible buffers, or an unavailable/failed requested backend.
pub fn apply_with_cancel(
    src: &mut [f32],
    depth: &[f32],
    guide: &[f32],
    width: u32,
    height: u32,
    focus: f32,
    strength_percent: u8,
    cancel: Option<&dyn Fn() -> bool>,
) -> Result<(), LensExecError> {
    let thread_kernel = THREAD_KERNEL.with(|cell| cell.borrow().clone());
    if let Some(kernel) = thread_kernel {
        return apply_captured(
            kernel.as_ref(),
            src,
            depth,
            guide,
            width,
            height,
            focus,
            strength_percent,
            cancel,
        );
    }
    let guard = GLOBAL_KERNEL
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(kernel) = guard.as_ref() {
        return apply_captured(
            kernel.as_ref(),
            src,
            depth,
            guide,
            width,
            height,
            focus,
            strength_percent,
            cancel,
        );
    }
    if REQUIRED.load(Ordering::Relaxed) {
        // D3：正式进程声明要求平台后端后，缺后端是显式失败，不静默落回 CPU。
        return Err(LensExecError::Unavailable);
    }
    apply_captured(
        &CpuLensKernel,
        src,
        depth,
        guide,
        width,
        height,
        focus,
        strength_percent,
        cancel,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug)]
    struct CountingKernel {
        seen: Arc<std::sync::atomic::AtomicU64>,
    }

    impl LensBlurKernel for CountingKernel {
        fn identity(&self) -> &str {
            "lens-kernel:count:1"
        }

        fn apply(
            &self,
            src: &mut [f32],
            _depth: &[f32],
            _guide: &[f32],
            _width: u32,
            _height: u32,
            _focus: f32,
            _strength_percent: u8,
        ) -> Result<(), LensExecError> {
            self.seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            for v in src.iter_mut() {
                *v += 1.0;
            }
            Ok(())
        }
    }

    #[test]
    fn default_is_cpu_and_bitwise_equal_to_leaf() {
        let (w, h) = (8usize, 4usize);
        let mut src = vec![0.25f32; w * h * 4];
        let depth = vec![0.8f32; w * h];
        let guide = vec![0.5f32; w * h];
        let mut expected = src.clone();
        crate::apply_lens_blur(&mut expected, &depth, &guide, w as u32, h as u32, 0.5, 80);
        apply(&mut src, &depth, &guide, w as u32, h as u32, 0.5, 80).unwrap();
        assert_eq!(src, expected);
    }

    #[test]
    fn with_kernel_routes_current_thread_and_restores() {
        let seen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let kernel = Arc::new(CountingKernel { seen: seen.clone() });
        let (w, h) = (4usize, 2usize);
        let mut src = vec![0.0f32; w * h * 4];
        let depth = vec![0.8f32; w * h];
        let guide = vec![0.5f32; w * h];
        with_kernel(kernel, || {
            apply(&mut src, &depth, &guide, w as u32, h as u32, 0.5, 80).unwrap();
        });
        assert_eq!(seen.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert!(src.iter().all(|v| (*v - 1.0).abs() < 1e-9));
        // 覆盖退出后回到 CPU：不再计数。
        apply(&mut src, &depth, &guide, w as u32, h as u32, 0.5, 80).unwrap();
        assert_eq!(seen.load(std::sync::atomic::Ordering::Relaxed), 1);
    }

    #[test]
    fn shape_mismatch_is_explicit() {
        let mut src = vec![0.0f32; 4];
        let depth = vec![0.8f32];
        let guide = vec![0.5f32];
        assert_eq!(
            apply(&mut src, &depth, &guide, 2, 2, 0.5, 80),
            Err(LensExecError::Shape)
        );
    }
}
