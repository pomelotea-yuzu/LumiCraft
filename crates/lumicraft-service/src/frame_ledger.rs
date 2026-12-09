//! C32 D3/R07 · 帧传输的一次性登记与 ACK/到期原子仲裁。
//!
//! 租约的实际持有/退租仍在 `EditorService::frame_leases`；这里只管**归属仲裁**：
//! 每个请求 key 只能登记一次（一次性 token），ACK 与到期在同一把锁下判定，
//! 迟到重复的登记/ACK 不能冒充别的包。到期只标记并交调用方隔离本实例，不退租
//! （C31 语义：真实未应答的租约等旧进程退出由系统回收）。

use std::collections::HashMap;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RegState {
    Pending,
    Acked,
    Expired,
}

#[derive(Debug, Clone, Copy)]
struct Registration {
    token: u64,
    at: Instant,
    state: RegState,
}

/// ACK 仲裁结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckOutcome {
    /// 首次 ACK 成功，携带该次传输的一次性 token。
    Acked(u64),
    /// 已 ACK 过，幂等返回，不改变任何状态。
    AlreadyAcked,
    /// 没有该登记（错 key 或从未登记）。
    Unknown,
}

/// 帧传输登记表。一个 key 一次性 token，ACK 与到期互斥仲裁。
#[derive(Debug, Default)]
pub struct FrameAckLedger {
    regs: HashMap<String, Registration>,
    seq: u64,
}

impl FrameAckLedger {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一帧。同一 key 已登记时返回 `None`（不可覆盖，旧登记保持）
    /// 并调用方应立刻归还新租约；成功时返回一次性 token。
    pub fn register(&mut self, key: String) -> Option<u64> {
        if self.regs.contains_key(&key) {
            return None;
        }
        self.seq = self.seq.wrapping_add(1);
        let token = self.seq;
        self.regs.insert(
            key,
            Registration {
                token,
                at: Instant::now(),
                state: RegState::Pending,
            },
        );
        Some(token)
    }

    /// 原子 ACK：只有 `Pending` 能转 `Acked`；已 ACK 幂等，错 key 返回 Unknown。
    pub fn ack(&mut self, key: &str) -> AckOutcome {
        match self.regs.get_mut(key) {
            None => AckOutcome::Unknown,
            Some(reg) => match reg.state {
                RegState::Pending => {
                    reg.state = RegState::Acked;
                    AckOutcome::Acked(reg.token)
                }
                RegState::Acked => AckOutcome::AlreadyAcked,
                RegState::Expired => AckOutcome::Unknown,
            },
        }
    }

    /// 列出在 `cutoff` 之前登记且仍未 ACK 的帧 token，并把它们标记为 `Expired`。
    /// 同一帧只列出一次；已 ACK/已过期不再返回。调用方据此隔离本实例。
    #[must_use]
    pub fn expire_before(&mut self, cutoff: Instant) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        for (key, reg) in &mut self.regs {
            if reg.state == RegState::Pending && reg.at <= cutoff {
                reg.state = RegState::Expired;
                out.push((key.clone(), reg.token));
            }
        }
        out.sort_by_key(|(_, token)| *token);
        out
    }

    /// 该 key 是否仍有未闭环的传输（Pending）。
    #[must_use]
    pub fn is_pending(&self, key: &str) -> bool {
        self.regs
            .get(key)
            .is_some_and(|reg| reg.state == RegState::Pending)
    }

    /// 未闭环（Pending）传输数，供诊断核对在途。
    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.regs
            .values()
            .filter(|reg| reg.state == RegState::Pending)
            .count()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::time::Duration;

    #[test]
    fn same_key_cannot_be_overwritten() {
        let mut ledger = FrameAckLedger::new();
        let first = ledger.register("preview:1".into()).unwrap();
        assert_eq!(ledger.register("preview:1".into()), None, "同 key 不可覆盖");
        // 原登记仍是首个 token。
        assert_eq!(ledger.ack("preview:1"), AckOutcome::Acked(first));
    }

    #[test]
    fn ack_is_idempotent_and_wrong_key_is_unknown() {
        let mut ledger = FrameAckLedger::new();
        let token = ledger.register("a".into()).unwrap();
        assert_eq!(ledger.ack("missing"), AckOutcome::Unknown);
        assert_eq!(ledger.ack("a"), AckOutcome::Acked(token));
        assert_eq!(ledger.ack("a"), AckOutcome::AlreadyAcked);
    }

    #[test]
    fn expire_lists_pending_once_and_not_acked() {
        let mut ledger = FrameAckLedger::new();
        let a = ledger.register("a".into()).unwrap();
        let b = ledger.register("b".into()).unwrap();
        ledger.ack("b");
        let cutoff = Instant::now() + Duration::from_millis(1);
        std::thread::sleep(Duration::from_millis(2));
        let expired = ledger.expire_before(cutoff);
        assert_eq!(expired, vec![("a".to_string(), a)], "只列出未 ACK 的 a");
        assert!(ledger.expire_before(cutoff).is_empty(), "同一帧只过期一次");
        assert_eq!(ledger.ack("a"), AckOutcome::Unknown, "过期后不再 ACK");
        // b 已 ACK，不受到期影响。
        assert!(!ledger.is_pending("b"));
        let _ = b;
    }

    #[test]
    fn pending_count_tracks_open_transfers() {
        let mut ledger = FrameAckLedger::new();
        ledger.register("a".into());
        ledger.register("b".into());
        assert_eq!(ledger.pending_count(), 2);
        ledger.ack("a");
        assert_eq!(ledger.pending_count(), 1);
    }
}
