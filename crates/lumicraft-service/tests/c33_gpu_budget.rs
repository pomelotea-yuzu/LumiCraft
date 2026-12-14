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

#[test]
fn work_window_formula_is_bounded_and_checked() {
    // w*h*36 + 固定 160（params 32 + units 128）。
    assert_eq!(lens_work_window_bytes(8, 4), Some(8 * 4 * 36 + 160));
    assert_eq!(lens_work_window_bytes(300, 160), Some(300 * 160 * 36 + 160));
    // checked 溢出：极大尺寸相乘溢出 u64。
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
