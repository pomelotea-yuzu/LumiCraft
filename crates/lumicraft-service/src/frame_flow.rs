// 源码模块边界整理 · 服务批：帧租约登记、ACK 与隔离。
use super::{BudgetLease, EditorService, FramePacket, Ordering, frame_ledger};

impl EditorService {
    /// C31/T08：登记一帧的 IPC 租约（D3/R02）。
    ///
    /// 桌面桥在把字节移交给 Tauri **之前**调用：租约从 `FramePacket` 转入待确认表，
    /// 不再随命令返回而释放。`key` 由调用方按请求身份构造并带类型前缀（画布帧
    /// `preview:<seq>`、比较帧 `compare:<session>:<side>:<intent>`），错归属/重复 ack
    /// 不能释放别人的包；同一 key 再次登记时旧租约先归还，避免迟到请求泄漏。
    #[allow(
        clippy::collapsible_if,
        reason = "租约登记与 token 登记分属两张表，先判定再登记更清晰"
    )]
    #[must_use]
    pub fn hold_frame(&self, packet: FramePacket, key: String) -> Vec<u8> {
        use std::collections::hash_map::Entry;
        let (bytes, lease) = packet.into_parts();
        // C32 D3/R07：同一 key 不可覆盖。只有真正新增才登记一次性 token 与租约；
        // 迟到的重复登记丢弃新租约，旧 Promise 的 ACK 只能退原包。
        let mut registered = false;
        if let Ok(mut map) = self.frame_leases.lock() {
            if let Entry::Vacant(slot) = map.entry(key.clone()) {
                slot.insert(lease);
                registered = true;
            }
            // Occupied 时 lease 未移动进 map，随本作用域 drop 归还。
        }
        if registered {
            if let Ok(mut ledger) = self.frame_ledger.lock() {
                ledger.register(key);
            }
        }
        bytes
    }

    /// 登记一份已按请求身份租好的 IPC 租约（C31/T08）。
    ///
    /// 供比较帧这类"封包组装与租约都在服务内完成"的路径使用：把已经拿到的租约
    /// 转入待确认表，前端 ack 前不退租。C32/R07：同一 key 再次登记不可覆盖，
    /// 保留原租约，新租约立即归还。
    #[allow(
        clippy::collapsible_if,
        reason = "租约登记与 token 登记分属两张表，先判定再登记更清晰"
    )]
    pub fn hold_lease(&self, key: String, lease: BudgetLease) {
        use std::collections::hash_map::Entry;
        let mut registered = false;
        if let Ok(mut map) = self.frame_leases.lock() {
            if let Entry::Vacant(slot) = map.entry(key.clone()) {
                slot.insert(lease);
                registered = true;
            }
        }
        if registered {
            if let Ok(mut ledger) = self.frame_ledger.lock() {
                ledger.register(key);
            }
        }
    }

    /// 前端已收取／丢弃帧载荷后按请求身份归还 IPC 租约；重复归还返回 `false`（幂等）。
    /// C32/R07：先在登记表原子仲裁 ACK，只有确认是 Pending/已 Ack 的同一 key 才退租，
    /// 过期或错 key 不能借 ACK 退掉别人的包。
    pub fn release_frame(&self, key: &str) -> bool {
        let acked = match self.frame_ledger.lock() {
            Ok(mut ledger) => matches!(
                ledger.ack(key),
                frame_ledger::AckOutcome::Acked(_) | frame_ledger::AckOutcome::AlreadyAcked
            ),
            Err(_) => false,
        };
        if !acked {
            return false;
        }
        match self.frame_leases.lock() {
            Ok(mut map) => map.remove(key).is_some(),
            Err(_) => false,
        }
    }

    /// C32/R07：把登记超过 `timeout` 且仍未 ACK 的帧标记到期并隔离本实例。
    /// 只做隔离与诊断，不退租——真实未应答的租约等旧进程退出由系统回收（C31）。
    /// 返回被隔离的帧数（一次性，反复调用不会重复计数）。
    pub fn expire_stale_frames(&self, timeout: std::time::Duration) -> usize {
        let cutoff = std::time::Instant::now().checked_sub(timeout);
        let Some(cutoff) = cutoff else {
            return 0;
        };
        let expired = match self.frame_ledger.lock() {
            Ok(mut ledger) => ledger.expire_before(cutoff),
            Err(_) => return 0,
        };
        if expired.is_empty() {
            return 0;
        }
        let _ = self.quarantine_frames();
        expired.len()
    }

    /// 未闭环帧传输数（Pending），供诊断核对在途 ACK。
    #[must_use]
    pub fn frame_pending(&self) -> usize {
        self.frame_ledger
            .lock()
            .map_or(0, |ledger| ledger.pending_count())
    }

    /// 在途帧载荷数：治理与诊断用，确认命令返回不等于消费完成。
    #[must_use]
    pub fn frame_lease_outstanding(&self) -> usize {
        self.frame_leases.lock().map_or(0, |map| map.len())
    }

    /// C31/T08：隔离本实例的帧接纳。真实封包从未被前端收包时调用，
    /// 不释放任何租约、不靠超时恢复；返回调用前是否已隔离（幂等）。
    #[must_use]
    pub fn quarantine_frames(&self) -> bool {
        self.frame_quarantined.swap(true, Ordering::AcqRel)
    }

    /// 本实例是否已因未应答帧被隔离；正式帧入口据此拒绝新请求。
    #[must_use]
    pub fn frames_quarantined(&self) -> bool {
        self.frame_quarantined.load(Ordering::Acquire)
    }

    /// 仅调试构建开放屏障，供 UI02 竞态测试停在「已校验、未安装」之间。
    #[cfg(debug_assertions)]
    pub fn set_trial_barrier(&self, barrier: Option<std::sync::Arc<std::sync::Barrier>>) {
        if let Ok(mut slot) = self.trial_barrier.lock() {
            *slot = barrier;
        }
    }

    /// 仅调试构建开放：让应用停在令牌消费之前，与取消／换图交错。
    #[cfg(debug_assertions)]
    pub fn set_trial_apply_barrier(&self, barrier: Option<std::sync::Arc<std::sync::Barrier>>) {
        if let Ok(mut slot) = self.trial_apply_barrier.lock() {
            *slot = barrier;
        }
    }

    /// 在「已校验、未安装」处再停一次，等测试完成取消后再放行。
    #[cfg(debug_assertions)]
    pub fn set_trial_resume_barrier(&self, barrier: Option<std::sync::Arc<std::sync::Barrier>>) {
        if let Ok(mut slot) = self.trial_resume_barrier.lock() {
            *slot = barrier;
        }
    }

    #[cfg(debug_assertions)]
    pub fn set_trial_apply_resume_barrier(
        &self,
        barrier: Option<std::sync::Arc<std::sync::Barrier>>,
    ) {
        if let Ok(mut slot) = self.trial_apply_resume_barrier.lock() {
            *slot = barrier;
        }
    }
}
