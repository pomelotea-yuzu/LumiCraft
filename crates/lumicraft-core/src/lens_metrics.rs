//! C33 T06/T08 · 散景生产者执行点的纯诊断计数（显式开启，默认关闭）。
//!
//! 只在显式开启时累计，默认关闭时每次记录只有一次线程局部 load；计数不进 `imaging_id`／
//! `plan_id`／`develop_key`，不改控制流、足迹、像素或缓存键。供取证「每次导出尝试
//! 只有一个生产者、各带只裁行、没有逐带完整重算」，不代替 C31/C32 的峰值与租约账本。

use std::cell::Cell;

thread_local! {
    /// 见证开关按线程隔离：并行测试各自开关互不干扰；产品路径默认关闭。
    static ENABLED: Cell<bool> = const { Cell::new(false) };
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LensMetrics {
    /// 完整散景帧生产次数（每次导出尝试应为 1）。
    pub produce_calls: u64,
    /// 从共享帧裁行的带数。
    pub band_from_frame: u64,
    /// 逐带完整重算次数（共享生产者路径应为 0；旧回退每带 +1）。
    pub full_recompute: u64,
    /// 实际提交给后端的有效核心求值次数（生产一次=一次）。
    pub core_evaluations: u64,
    /// 前缀构造次数（完整 O 帧前置）。
    pub prefix_builds: u64,
    /// 上传/快照字节估计（只读 witness，非真实驱动字节）。
    pub uploaded_bytes: u64,
    /// 图层树完整 O 网格求值次数（每次组合一次）。
    pub tree_compose: u64,
    /// 图层树分带旧回退的整幅重算次数。
    pub tree_full_recompute: u64,
    /// 图层树共享完整帧的逐带取行次数。
    pub tree_band_from_frame: u64,
}

thread_local! {
    static COUNTERS: Cell<LensMetrics> = const { Cell::new(LensMetrics {
        produce_calls: 0,
        band_from_frame: 0,
        full_recompute: 0,
        core_evaluations: 0,
        prefix_builds: 0,
        uploaded_bytes: 0,
        tree_compose: 0,
        tree_full_recompute: 0,
        tree_band_from_frame: 0,
    }) };
}

#[inline]
pub fn enabled() -> bool {
    ENABLED.with(Cell::get)
}

pub fn enable() {
    ENABLED.with(|flag| flag.set(true));
}

pub fn disable() {
    ENABLED.with(|flag| flag.set(false));
}

pub fn reset() {
    COUNTERS.with(|c| c.set(LensMetrics::default()));
}

#[must_use]
pub fn snapshot() -> LensMetrics {
    COUNTERS.with(Cell::get)
}

macro_rules! record {
    ($field:ident) => {
        #[inline]
        pub fn $field() {
            if enabled() {
                COUNTERS.with(|c| {
                    let mut m = c.get();
                    m.$field += 1;
                    c.set(m);
                });
            }
        }
    };
}

record!(produce_calls);
record!(band_from_frame);
record!(full_recompute);
record!(core_evaluations);
record!(prefix_builds);
record!(tree_compose);
record!(tree_full_recompute);
record!(tree_band_from_frame);

/// 累计上传/快照字节（诊断估计，非驱动真实字节）。
#[inline]
pub fn add_uploaded_bytes(bytes: u64) {
    if enabled() {
        COUNTERS.with(|c| {
            let mut m = c.get();
            m.uploaded_bytes = m.uploaded_bytes.saturating_add(bytes);
            c.set(m);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gated_counters_reset_and_snapshot() {
        reset();
        disable();
        produce_calls();
        assert_eq!(snapshot(), LensMetrics::default(), "关闭时不得累计");
        enable();
        produce_calls();
        band_from_frame();
        add_uploaded_bytes(64);
        let s = snapshot();
        assert_eq!(s.produce_calls, 1);
        assert_eq!(s.band_from_frame, 1);
        assert_eq!(s.uploaded_bytes, 64);
        disable();
        reset();
    }
}
