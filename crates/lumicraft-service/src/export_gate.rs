//! C22 D4/R06 · Release 真机领取前验证接缝（默认关闭）。
//!
//! 只在 `LUMICRAFT_C22_TRACE=1` 且显式按 `(batchId, 次序)` 布防时，在批项领取前
//! 停住真实工作者；不模拟回执、不持批锁、超时自动放行。用于 T12 稳定取得
//! 「已接纳未终态」与「首项已发布、下一项待领」两个受控时点。默认路径零行为变化。
// 内部锁中毒属不可恢复，统一 expect；验证接缝只在隔离环境启用。
#![allow(clippy::missing_panics_doc)]

use std::sync::Condvar;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static ENABLED: OnceLock<bool> = OnceLock::new();
static ENV_ARMED: AtomicBool = AtomicBool::new(false);

fn enabled() -> bool {
    *ENABLED.get_or_init(|| std::env::var("LUMICRAFT_C22_TRACE").as_deref() == Ok("1"))
}

#[derive(Debug, Default)]
struct GateState {
    /// (batchId, 领取序号 1-based) → 已布防
    armed: Vec<(u64, u32)>,
    /// 已到达并等待放行的点
    waiting: Vec<(u64, u32)>,
    released: Vec<(u64, u32)>,
}

#[derive(Debug, Default)]
pub struct ExportClaimGate {
    state: Mutex<GateState>,
    changed: Condvar,
}

impl ExportClaimGate {
    fn global() -> &'static Self {
        static GATE: OnceLock<ExportClaimGate> = OnceLock::new();
        GATE.get_or_init(ExportClaimGate::default)
    }

    /// 布防一个领取点；只在 trace 打开时生效。返回是否成功布防。
    #[must_use]
    pub fn arm(batch_id: u64, ordinal: u32) -> bool {
        if !enabled() {
            return false;
        }
        let gate = Self::global();
        let mut state = gate.state.lock().expect("c22 gate");
        if !state.armed.contains(&(batch_id, ordinal)) {
            state.armed.push((batch_id, ordinal));
        }
        gate.changed.notify_all();
        true
    }

    /// 从环境布防一组点，格式 `batch:ordinal,batch:ordinal`（如 `1:1` / `1:2`）。
    /// 只在 trace 打开时读取，供隔离 Release GUI 脚本在启动时预设受控时点。
    pub fn arm_from_env() {
        if !enabled() {
            return;
        }
        let Ok(spec) = std::env::var("LUMICRAFT_C22_GATE") else {
            return;
        };
        for pair in spec.split(',') {
            let mut parts = pair.trim().split(':');
            let (Some(batch), Some(ordinal)) = (parts.next(), parts.next()) else {
                continue;
            };
            if let (Ok(batch), Ok(ordinal)) = (batch.parse::<u64>(), ordinal.parse::<u32>()) {
                let _ = Self::arm(batch, ordinal);
            }
        }
    }

    /// 查询是否已到达等待点（供自动化确认受控时点）。
    #[must_use]
    pub fn arrived(batch_id: u64, ordinal: u32) -> bool {
        if !enabled() {
            return false;
        }
        let gate = Self::global();
        let state = gate.state.lock().expect("c22 gate");
        state.waiting.contains(&(batch_id, ordinal))
            || state.released.contains(&(batch_id, ordinal))
    }

    /// 放行一个等待点。
    pub fn release(batch_id: u64, ordinal: u32) {
        if !enabled() {
            return;
        }
        let gate = Self::global();
        let mut state = gate.state.lock().expect("c22 gate");
        if !state.released.contains(&(batch_id, ordinal)) {
            state.released.push((batch_id, ordinal));
        }
        gate.changed.notify_all();
    }

    /// 真实工作者在领取前调用：命中布防点则等待放行或超时（有界，不持批锁）。
    pub fn wait_if_armed(batch_id: u64, ordinal: u32) {
        if !enabled() {
            return;
        }
        if !ENV_ARMED.swap(true, Ordering::SeqCst) {
            Self::arm_from_env();
        }
        let gate = Self::global();
        let key = (batch_id, ordinal);
        let mut state = gate.state.lock().expect("c22 gate");
        if !state.armed.contains(&key) || state.released.contains(&key) {
            return;
        }
        state.waiting.push(key);
        gate.changed.notify_all();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !state.released.contains(&key) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (guard, timeout) = gate
                .changed
                .wait_timeout(state, deadline.saturating_duration_since(now))
                .expect("c22 gate");
            state = guard;
            if timeout.timed_out() {
                break;
            }
        }
        state.waiting.retain(|k| *k != key);
        gate.changed.notify_all();
    }

    /// 清除某批全部布防/等待（批终态后调用，避免残留）。
    pub fn clear(batch_id: u64) {
        if !enabled() {
            return;
        }
        let gate = Self::global();
        let mut state = gate.state.lock().expect("c22 gate");
        state.armed.retain(|(b, _)| *b != batch_id);
        state.waiting.retain(|(b, _)| *b != batch_id);
        state.released.retain(|(b, _)| *b != batch_id);
        gate.changed.notify_all();
    }

    /// 是否启用（供诊断命令回执）。
    #[must_use]
    pub fn is_enabled() -> bool {
        enabled()
    }
}
