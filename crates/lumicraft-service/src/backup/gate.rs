//! C29 · 维护与写入的短仲裁（D2／R01）。
//!
//! 备份／恢复要在档库取快照或切换前，确认所有**已接纳**的写入都已成功落定。只看队列空、
//! 当前图状态或退出许可都不够：失败结果已从在途移除，但仍是"未解决的失败"。
//!
//! 约定：写入在推进确认头**之前**向本门领取许可（`admit`），持到事务或入队结果结算
//! （`settle`）。维护先 `seal`，之后在锁外 `drain`；只要还有未结算或已结算但失败的许可，
//! 就退回，不取快照、不切库。

use std::collections::BTreeSet;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// 一次写入许可。丢弃不结算；必须显式 [`WriteGate::settle`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Admission {
    pub token: u64,
}

/// 门位状态。`admitted` 记录每个未结算许可，`failures` 记录已结算但失败的许可——
/// 后者不能被"队列已空"掩盖，必须由调用方显式清理（重试成功或放弃）。
#[derive(Debug, Default)]
struct Inner {
    next: u64,
    sealed: bool,
    admitted: BTreeSet<u64>,
    failures: BTreeSet<u64>,
}

/// 可跨线程共享的写入仲裁域。
#[derive(Debug, Clone, Default)]
pub struct WriteGate {
    inner: Arc<Mutex<Inner>>,
    changed: Arc<Condvar>,
}

/// 一次写入许可的 RAII 守卫：未显式结算就提前返回时按无变更释放，避免门位泄漏。
#[derive(Debug)]
pub struct AdmissionGuard<'a> {
    gate: &'a WriteGate,
    admission: Option<Admission>,
}

impl Drop for AdmissionGuard<'_> {
    fn drop(&mut self) {
        if let Some(admission) = self.admission.take() {
            self.gate.release(admission);
        }
    }
}

impl AdmissionGuard<'_> {
    /// 按真实写入结果结算：成功清许可，失败留下未解决失败位等待重试或维护核对。
    pub fn settle(mut self, ok: bool) {
        if let Some(admission) = self.admission.take() {
            self.gate.settle(admission, ok);
        }
    }
}

impl WriteGate {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 领取一个可提前返回自动释放的许可守卫；门已封返回 `None`。
    #[must_use]
    pub fn guard(&self) -> Option<AdmissionGuard<'_>> {
        let admission = self.admit()?;
        Some(AdmissionGuard {
            gate: self,
            admission: Some(admission),
        })
    }

    /// 领取一次写入许可。门已封时返回 `None`，调用方须拒绝该写入。
    #[must_use]
    pub fn admit(&self) -> Option<Admission> {
        let mut inner = self.inner.lock().ok()?;
        if inner.sealed {
            return None;
        }
        inner.next = inner.next.saturating_add(1);
        let token = inner.next;
        inner.admitted.insert(token);
        Some(Admission { token })
    }

    /// 结算一次许可。`ok=false` 记为未解决失败，直到该 token 被 [`WriteGate::resolve`] 清理。
    pub fn settle(&self, admission: Admission, ok: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.admitted.remove(&admission.token);
            if !ok {
                inner.failures.insert(admission.token);
            }
            self.changed.notify_all();
        }
    }

    /// V4-03：无变更的拒绝（过期激活、同值提交、校验未通过）释放许可，不记失败。
    pub fn release(&self, admission: Admission) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.admitted.remove(&admission.token);
            self.changed.notify_all();
        }
    }

    /// 清理一次已结算的失败：重试成功或用户明确放弃后调用。
    pub fn resolve(&self, token: u64) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.failures.remove(&token);
            self.changed.notify_all();
        }
    }

    /// V4-03：保存队列已落定且无未解决失败时，清除历史失败位。
    /// 仅由维护排空在确认队列状态后调用，避免过期拒绝永久封门。
    pub fn resolve_all(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.failures.clear();
            self.changed.notify_all();
        }
    }

    /// 封新接纳。已发出的许可不受影响，等它们自己结算。
    pub fn seal(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.sealed = true;
        }
    }

    /// 解除封禁。
    pub fn unseal(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.sealed = false;
        }
        self.changed.notify_all();
    }

    #[must_use]
    pub fn is_sealed(&self) -> bool {
        self.inner.lock().is_ok_and(|i| i.sealed)
    }

    #[must_use]
    pub fn outstanding(&self) -> usize {
        self.inner.lock().map_or(0, |i| i.admitted.len())
    }

    #[must_use]
    pub fn unresolved_failures(&self) -> usize {
        self.inner.lock().map_or(0, |i| i.failures.len())
    }

    /// 有界排空：等所有已接纳许可结算完；只要仍有未结算或未解决失败就返回 `false`。
    /// 调用方在 `seal` 之后、锁外调用；返回 `false` 必须 `unseal` 退回。
    #[must_use]
    pub fn drain(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let Ok(mut inner) = self.inner.lock() else {
            return false;
        };
        loop {
            if inner.admitted.is_empty() && inner.failures.is_empty() {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let Ok((next, _)) = self.changed.wait_timeout(inner, left) else {
                return false;
            };
            inner = next;
        }
    }

    /// 是否处于可维护的安静态：未封、无未结算、无未解决失败。用于只读检查。
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        self.inner
            .lock()
            .is_ok_and(|i| !i.sealed && i.admitted.is_empty() && i.failures.is_empty())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn seal_rejects_new_and_drain_waits_for_outstanding() {
        let gate = WriteGate::new();
        let a = gate.admit().unwrap();
        let b = gate.admit().unwrap();
        gate.seal();
        assert!(gate.admit().is_none());
        assert!(!gate.drain(Duration::from_millis(20)));
        gate.settle(a, true);
        assert!(!gate.drain(Duration::from_millis(20)));
        gate.settle(b, true);
        assert!(gate.drain(Duration::from_millis(20)));
        gate.unseal();
        assert!(gate.admit().is_some());
    }

    #[test]
    fn unresolved_failure_blocks_drain_until_resolved() {
        let gate = WriteGate::new();
        let a = gate.admit().unwrap();
        gate.seal();
        gate.settle(a, false);
        assert_eq!(gate.outstanding(), 0);
        assert_eq!(gate.unresolved_failures(), 1);
        assert!(!gate.drain(Duration::from_millis(20)));
        gate.resolve(a.token);
        assert!(gate.drain(Duration::from_millis(20)));
    }

    #[test]
    fn unresolved_failure_is_not_masked_by_empty_queue() {
        // 空队列（outstanding=0）也不等于可维护：失败未解决仍阻断。
        let gate = WriteGate::new();
        assert!(gate.is_quiet());
        let a = gate.admit().unwrap();
        gate.settle(a, false);
        assert!(!gate.is_quiet());
        gate.resolve(a.token);
        assert!(gate.is_quiet());
    }
}
