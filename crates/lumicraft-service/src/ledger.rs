//! C32 D5 · 可回链的任务／租约账本事件。
//!
//! 与 [`crate::trace::TraceLog`] 并列：trace 记阶段耗时，这里记**账本事实**——谁在何时
//! 预留、等待、拆借、归还，以及事件后同一账本的实际占用与高水位。每条事件都是受控
//! 枚举 + 进程内短标识 + 稳定码 + 计数，**不写路径、文件名、用户标签、像素或元数据**。
//!
//! 缓冲有界并带单调序号与丢弃计数：证据缺段可检测，不用阶段汇总补签（C32-R09）。

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

const MAX_EVENTS: usize = 2048;

/// 账本事件类型。都是受控枚举，不承载自由文本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LedgerPhase {
    /// 阶段原子预留成功。
    Reserve,
    /// 预留失败（暂时挤占或硬超限），带稳定码。
    ReserveFail,
    /// 进入有界等待。
    Wait,
    /// 归还唤醒后重判。
    Wake,
    /// 预留拆借给实际分配点（账本总量不变）。
    Take,
    /// 归还一类占用（租约或预留退出）。
    Release,
    /// 任务获准工作位。
    Admit,
    /// 任务入队。
    Queue,
    /// 任务取消。
    Cancel,
    /// 任务终态，稳定码在 `code`。
    Terminal,
}

impl LedgerPhase {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reserve => "reserve",
            Self::ReserveFail => "reserve_fail",
            Self::Wait => "wait",
            Self::Wake => "wake",
            Self::Take => "take",
            Self::Release => "release",
            Self::Admit => "admit",
            Self::Queue => "queue",
            Self::Cancel => "cancel",
            Self::Terminal => "terminal",
        }
    }
}

/// 占用所有者类型：区分缓存驻留、实际持有与阶段预留，避免把驻留当成执行。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OwnerKind {
    /// 阶段预留，尚未拆给实际分配点。
    Reservation,
    /// 实际分配点的租约持有者。
    Lease,
    /// 任务凭证（工作位 + 预留）。
    Task,
    /// 无所有者（系统事件，如等待/终态）。
    None,
}

impl OwnerKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reservation => "reservation",
            Self::Lease => "lease",
            Self::Task => "task",
            Self::None => "none",
        }
    }
}

/// 一条账本事件。全部字段都是受控值或计数，不含任何私人内容。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerEvent {
    /// 单调序号，用于检测缺段。
    pub seq: u64,
    pub phase: LedgerPhase,
    /// 进程内任务短标识；0 表示系统事件。
    pub task_id: u64,
    pub owner: OwnerKind,
    /// 分项稳定名（source/work/external/…），不含路径。
    pub budget_kind: &'static str,
    /// 字节数或槽数。
    pub bytes: u64,
    /// 事件后该分项在同一账本的实际占用。
    pub used_after: u64,
    /// 事件后该分项的高水位。
    pub peak_after: u64,
    /// 事件后容量代次。
    pub generation: u64,
    /// 稳定码（错误分类、终态原因），不含自由文本。
    pub code: &'static str,
}

/// 有界账本日志。序列单调，超出上限丢弃最旧事件并累加 `dropped`，供证据核缺段。
#[derive(Debug, Default)]
pub struct LedgerLog {
    events: Mutex<Vec<LedgerEvent>>,
    next_seq: AtomicU64,
    dropped: AtomicU64,
}

impl LedgerLog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 记录一条事件，返回它的单调序号。
    #[allow(
        clippy::too_many_arguments,
        reason = "账本事件字段都是独立受控值，避免再包一层结构"
    )]
    pub fn emit(
        &self,
        phase: LedgerPhase,
        task_id: u64,
        owner: OwnerKind,
        budget_kind: &'static str,
        bytes: u64,
        used_after: u64,
        peak_after: u64,
        generation: u64,
        code: &'static str,
    ) -> u64 {
        let seq = self.next_seq.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut events) = self.events.lock() {
            if events.len() >= MAX_EVENTS {
                events.remove(0);
                self.dropped.fetch_add(1, Ordering::AcqRel);
            }
            events.push(LedgerEvent {
                seq,
                phase,
                task_id,
                owner,
                budget_kind,
                bytes,
                used_after,
                peak_after,
                generation,
                code,
            });
        }
        seq
    }

    #[must_use]
    pub fn events(&self) -> Vec<LedgerEvent> {
        self.events
            .lock()
            .map_or_else(|_| Vec::new(), |e| e.clone())
    }

    /// 累计因有界缓冲丢弃的事件数；非零即证据可能缺段。
    #[must_use]
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Acquire)
    }

    /// 核对从 `after_seq` 之后是否有缺段：若最早事件序号大于 `after_seq + 1`
    /// 且丢弃计数非零，则这段证据不完整，不能靠汇总补签。
    #[must_use]
    pub fn has_gap_since(&self, after_seq: u64) -> bool {
        let dropped = self.dropped();
        if dropped == 0 {
            return false;
        }
        self.events()
            .first()
            .is_some_and(|first| first.seq > after_seq.saturating_add(1))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::too_many_arguments)]

    use super::*;

    fn emit(log: &LedgerLog, seq_label: u64) -> u64 {
        log.emit(
            LedgerPhase::Reserve,
            seq_label,
            OwnerKind::Reservation,
            "work",
            10,
            10,
            10,
            1,
            "ok",
        )
    }

    #[test]
    fn events_are_monotonic_and_bounded_with_drop_count() {
        let log = LedgerLog::new();
        let first = emit(&log, 7);
        assert_eq!(first, 0);
        for _ in 0..MAX_EVENTS + 5 {
            emit(&log, 7);
        }
        let events = log.events();
        assert_eq!(events.len(), MAX_EVENTS);
        // 共发出 1 + (MAX + 5) 条，缓冲留 MAX，丢弃 6 条。
        assert_eq!(log.dropped(), 6);
        assert!(events.windows(2).all(|w| w[1].seq == w[0].seq + 1));
    }

    #[test]
    fn gap_is_detectable_only_when_dropped() {
        let log = LedgerLog::new();
        for _ in 0..MAX_EVENTS + 3 {
            emit(&log, 0);
        }
        assert!(log.has_gap_since(0), "早期事件被丢弃，应可检出缺段");
    }

    #[test]
    fn events_are_structured_without_free_text() {
        let log = LedgerLog::new();
        emit(&log, 9);
        let event = log.events().remove(0);
        // 所有字段都是受控值；序列化后不含斜杠路径与文件名样片段。
        let json = serde_json::to_string(&event).unwrap();
        assert!(!json.contains('/'));
        assert!(json.contains("reserve"));
        assert_eq!(event.task_id, 9);
        assert_eq!(event.budget_kind, "work");
    }
}
