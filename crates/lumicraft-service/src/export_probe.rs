//! FIX03 · 仅测试构建的出片相位握手。
//!
//! 只在既有取消／重试边界停住测试线程，不新增生产取消点，也不改截止语义。
//! 等待有上界，控制线程用 [`release`] 放行；不使用 sleep 或轮询证明相位。

use std::collections::HashSet;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportProbePoint {
    /// C33：已生成共享散景帧，编码器尚未开始消费行。
    LensBeforeEncode,
    OutputBeforeFullEncode,
    /// 旧单张写入完成、发布前取消检查之后。
    SingleBeforePublish,
    /// 冻结票最后一次取消检查之前。
    FrozenBeforeFinalCancel,
    /// 冻结票成功返回、批项结果登记之前。
    FrozenAfterSuccess,
    /// 批项已登记可重试失败、尚未取 `retry` 之前。
    RetryBeforeTake,
    /// FIX05：严格读快照已建立、尚未原子安装批位之前。
    ManifestFrozenBeforeInstall,
    /// C22 D4/R05：批项已领取、本尝试取消位已初始化，尚未开始执行之前。
    /// 只用于定向测试：此时发停止，验证已领取项不被发布且停止位不被清掉。
    TicketClaimedBeforeExecute,
}

#[derive(Debug, Default)]
struct ProbeState {
    waiting: HashSet<ExportProbePoint>,
    released: HashSet<ExportProbePoint>,
}

#[derive(Debug, Default)]
pub struct ExportProbe {
    /// 只在这些点停住；其它点立即放行，避免无关测试线程白等超时。
    active: HashSet<ExportProbePoint>,
    state: Mutex<ProbeState>,
    changed: Condvar,
}

impl ExportProbe {
    #[must_use]
    pub fn new(active: impl IntoIterator<Item = ExportProbePoint>) -> Self {
        Self {
            active: active.into_iter().collect(),
            ..Self::default()
        }
    }

    /// 到达一个既有边界并等待放行；超时也返回，避免测试永久挂住。
    pub fn wait(&self, point: ExportProbePoint) -> bool {
        if !self.active.contains(&point) {
            return true;
        }
        let mut state = self.state.lock().expect("probe lock");
        state.waiting.insert(point);
        self.changed.notify_all();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state.released.contains(&point) {
            let now = Instant::now();
            if now >= deadline {
                state.waiting.remove(&point);
                return false;
            }
            let (guard, timeout) = self
                .changed
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .expect("probe condvar");
            state = guard;
            if timeout.timed_out() && !state.released.contains(&point) {
                state.waiting.remove(&point);
                return false;
            }
        }
        state.waiting.remove(&point);
        state.released.remove(&point);
        true
    }

    /// 放行停在 `point` 的测试线程；也允许提前放行。
    pub fn release(&self, point: ExportProbePoint) {
        let mut state = self.state.lock().expect("probe lock");
        state.released.insert(point);
        drop(state);
        self.changed.notify_all();
    }

    /// 等待执行线程真正抵达边界，再让控制线程操作；超时返回 false。
    #[must_use]
    pub fn await_arrival(&self, point: ExportProbePoint) -> bool {
        let mut state = self.state.lock().expect("probe lock");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state.waiting.contains(&point) && !state.released.contains(&point) {
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            let (guard, timeout) = self
                .changed
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .expect("probe condvar");
            state = guard;
            if timeout.timed_out() && !state.waiting.contains(&point) {
                return false;
            }
        }
        true
    }
}

/// 服务侧安装点：只在 `#[cfg(test)]` 构建存在。
#[derive(Debug, Default)]
pub struct ExportProbeSlot(pub Option<Arc<ExportProbe>>);

impl ExportProbeSlot {
    pub fn wait(&self, point: ExportProbePoint) {
        if let Some(probe) = &self.0 {
            let _ = probe.wait(point);
        }
    }
}
