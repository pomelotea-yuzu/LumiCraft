//! C16-05 · 形变执行读/求值点的纯诊断计数。
//!
//! 只在显式开启时累计，默认关闭时每次采样点只有一次原子 load；计数不进
//! `imaging_id`／`plan_id`／`develop_key`，不改控制流、足迹、像素或缓存键。
//! 供 C16-05 取证「实际读/求值点、跨缝 taps、冷 Region 严格小于整图」，
//! 不代替 C31/C32 的峰值与租约账本。

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WarpMetrics {
    /// `WarpField::inverse` 查询次数（每个离散 W 采样的复合查询）。
    pub inverse_queries: u64,
    /// 自动逆映射中实际进入影响区的锚点数。
    pub anchor_evaluations: u64,
    /// 手动逆映射中实际命中的笔画线段数。
    pub stroke_evaluations: u64,
    /// 真正读取的源网格 tap 数（双线性通常每查询 4 个）。
    pub source_taps: u64,
}

thread_local! {
    static COUNTERS: Cell<WarpMetrics> = const { Cell::new(WarpMetrics {
        inverse_queries: 0,
        anchor_evaluations: 0,
        stroke_evaluations: 0,
        source_taps: 0,
    }) };
}

#[inline]
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

#[inline]
pub fn enable() {
    ENABLED.store(true, Ordering::Relaxed);
}

#[inline]
pub fn disable() {
    ENABLED.store(false, Ordering::Relaxed);
}

pub fn reset() {
    COUNTERS.with(|c| {
        c.set(WarpMetrics {
            inverse_queries: 0,
            anchor_evaluations: 0,
            stroke_evaluations: 0,
            source_taps: 0,
        });
    });
}

#[must_use]
pub fn snapshot() -> WarpMetrics {
    COUNTERS.with(Cell::get)
}

#[inline]
pub fn record_inverse() {
    if enabled() {
        COUNTERS.with(|c| {
            let mut m = c.get();
            m.inverse_queries += 1;
            c.set(m);
        });
    }
}

#[inline]
pub fn record_anchor() {
    if enabled() {
        COUNTERS.with(|c| {
            let mut m = c.get();
            m.anchor_evaluations += 1;
            c.set(m);
        });
    }
}

#[inline]
pub fn record_stroke() {
    if enabled() {
        COUNTERS.with(|c| {
            let mut m = c.get();
            m.stroke_evaluations += 1;
            c.set(m);
        });
    }
}

#[inline]
pub fn record_source_tap() {
    if enabled() {
        COUNTERS.with(|c| {
            let mut m = c.get();
            m.source_taps += 1;
            c.set(m);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counters_reset_and_snapshot() {
        enable();
        reset();
        record_inverse();
        record_anchor();
        record_source_tap();
        record_source_tap();
        let m = snapshot();
        assert_eq!(
            m,
            WarpMetrics {
                inverse_queries: 1,
                anchor_evaluations: 1,
                stroke_evaluations: 0,
                source_taps: 2,
            }
        );
        reset();
        assert_eq!(WarpMetrics::default(), snapshot());
        disable();
    }
}
