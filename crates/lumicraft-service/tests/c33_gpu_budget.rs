//! C33 T05 · GPU 工作窗纳入 C32 预算（有界峰值、先租后分配、最后持有者退租、
//! 硬超限 vs 临时争用可区分）。独立测试构造后端，不装全局、不声明 required。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "预算夹具用固定小尺寸与常量字节"
)]

use std::sync::Arc;

use lumicraft_core::{LensBlurKernel, LensExecError};
use lumicraft_service::budget::{BudgetConfig, BudgetKind, ResourceBudget};
use lumicraft_service::lens_metal::{MetalLensKernel, lens_work_window_bytes};

fn fixture(w: u32, h: u32) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let pixels = (w * h) as usize;
    let src = vec![0.3f32; pixels * 4];
    let depth = vec![0.7f32; pixels];
    let guide = vec![0.5f32; pixels];
    (src, depth, guide)
}

fn tiny_config(work_bytes: u64) -> BudgetConfig {
    BudgetConfig {
        max_work_bytes: work_bytes,
        ..BudgetConfig::default()
    }
}

/// 本机无 Metal 时返回 `None`，测试如实跳过（不冒充通过）。
fn metal_or_none() -> Option<MetalLensKernel> {
    if let Ok(k) = MetalLensKernel::new() {
        Some(k)
    } else {
        eprintln!("本机无 Metal，跳过 T05 真机预算测试");
        None
    }
}

/// Each native allocation can round to a page; only prior original halo
/// rows are saved in addition to input/depth/output rows.
fn expect_window(w: u32, h: u32) -> u64 {
    let rows = h.min(64);
    let pad = lumicraft_core::max_blur_radius(w, h) + 2;
    let buf = (rows + 2 * pad).min(h);
    let page = |n: u32, pix: u64| (u64::from(w) * u64::from(n) * pix).div_ceil(16384) * 16384;
    page(buf, 16) + page(buf, 4) + page(rows, 16) + page(pad.min(h), 16) + 2 * 16384
}

#[test]
fn work_window_formula_is_bounded_and_checked() {
    assert_eq!(lens_work_window_bytes(8, 4), Some(expect_window(8, 4)));
    assert_eq!(
        lens_work_window_bytes(300, 160),
        Some(expect_window(300, 160))
    );
    let big = lens_work_window_bytes(6000, 4032).unwrap();
    assert_eq!(
        lens_work_window_bytes(6000, 5000).unwrap(),
        lens_work_window_bytes(6000, 6000).unwrap(),
        "large heights no longer materialize an extra O frame"
    );
    assert!(
        big < 64 * 1024 * 1024,
        "24MP 工作窗必须保持在有界行存储内: {big}"
    );
    assert_eq!(lens_work_window_bytes(u32::MAX, u32::MAX), None);
}

#[test]
fn work_window_lease_is_released_after_execution() {
    let Some(kernel) = metal_or_none() else {
        return;
    };
    let budget = Arc::new(ResourceBudget::new(tiny_config(64 * 1024 * 1024)));
    let kernel = kernel.with_budget(Arc::clone(&budget));
    assert!(kernel.has_budget());

    let (mut src, depth, guide) = fixture(8, 4);
    kernel
        .apply(&mut src, &depth, &guide, 8, 4, 0.7, 100)
        .expect("预算充足时应执行成功");

    // 执行返回后租约已 Drop，Work 归零，无遗留占用。
    let snap = budget.snapshot();
    assert_eq!(snap.work, 0, "最后持有者退出后工作窗必须退租");
    assert!(snap.peak_work > 0, "执行期间工作窗必须真实计入峰值");
    eprintln!(
        "WORK_PEAK={} WORK_NOW={} REJECTS={}",
        snap.peak_work, snap.work, snap.rejects
    );
}

#[test]
fn hard_over_limit_is_explicit_not_retried() {
    let Some(kernel) = metal_or_none() else {
        return;
    };
    // 上限小于单个最小合法工作窗：单项即硬超限。
    let need = lens_work_window_bytes(8, 4).unwrap();
    let budget = Arc::new(ResourceBudget::new(tiny_config(need - 1)));
    let kernel = kernel.with_budget(Arc::clone(&budget));
    let (mut src, depth, guide) = fixture(8, 4);
    assert_eq!(
        kernel.apply(&mut src, &depth, &guide, 8, 4, 0.7, 100),
        Err(LensExecError::OverLimit)
    );
    // 硬超限不留任何占用、不改像素。
    assert_eq!(budget.snapshot().work, 0);
    assert!(src.iter().all(|v| (*v - 0.3).abs() < 1e-9));
}

#[test]
fn contention_is_distinct_from_hard_limit() {
    let Some(kernel) = metal_or_none() else {
        return;
    };
    let need = lens_work_window_bytes(8, 4).unwrap();
    let budget = Arc::new(ResourceBudget::new(tiny_config(need * 2 - 1)));
    // 单项能装下（need <= limit），但已有占用挡住 → 临时争用。
    let blocker = budget.try_acquire(BudgetKind::Work, need).unwrap();
    let kernel = kernel.with_budget(Arc::clone(&budget));
    let (mut src, depth, guide) = fixture(8, 4);
    assert_eq!(
        kernel.apply(&mut src, &depth, &guide, 8, 4, 0.7, 100),
        Err(LensExecError::Contended)
    );
    drop(blocker);
    // 争用解除后可再次执行成功（恢复接纳）。
    kernel
        .apply(&mut src, &depth, &guide, 8, 4, 0.7, 100)
        .expect("争用解除后应恢复执行");
    assert_eq!(budget.snapshot().work, 0);
}

#[test]
fn native_stop_after_first_command_settles_never_touches_the_next_window() {
    use std::cell::Cell;
    let kernel = MetalLensKernel::new().expect("native Metal required");
    let budget = Arc::new(ResourceBudget::new(tiny_config(64 * 1024 * 1024)));
    let kernel = kernel.with_budget(Arc::clone(&budget));
    let (mut src, mut depth, guide) = fixture(120, 130);
    for (index, d) in depth.iter_mut().enumerate() {
        *d = if index % 121 < 40 { 0.08 } else { 0.9 };
        src[index * 4] = if index % 2 == 0 { 0.08 } else { 0.9 };
    }
    let original = src.clone();
    let checks = Cell::new(0);
    // Rust preflight, native preflight, prepare first band, pre-submit,
    // then after the first command has really completed but before readback.
    let stop = || {
        let next = checks.get() + 1;
        checks.set(next);
        if next == 5 {
            assert!(
                budget.snapshot().work > 0,
                "completed native command is still leased"
            );
        }
        next >= 5
    };
    assert_eq!(
        kernel.apply_controlled(&mut src, &depth, &guide, 120, 130, 0.8, 100, Some(&stop)),
        Err(LensExecError::Cancelled)
    );
    assert_eq!(checks.get(), 5, "do not advance to the next band");
    assert_eq!(
        src, original,
        "late result must not be read back into the producer result"
    );
    assert_eq!(budget.snapshot().work, 0);
}
