//! C23 D3 · 只观测的绝对时钟事件日志（默认关闭）。
//!
//! 与 [`crate::trace::TraceLog`] 并列：trace 记阶段**耗时**，这里记批导逐项的
//! 绝对时刻（相对进程内一个单调原点），供 D3「按同一 Rust 单调钟记实际执行／
//! 发布／终态、绑定批次／项／尝试／冻结修订」复算项间间隔。事件只含受控短标识
//! 与计数，不写路径、文件名、像素或 EXIF。默认关闭，产品路径零发射开销。

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use serde::Serialize;

const MAX_EVENTS: usize = 512;

/// 一条逐项观测事件。字段都是受控值或短标识。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObserveEvent {
    pub seq: u64,
    /// 稳定事件码：`export.claim` / `export.published` / `export.failed`。
    pub event: &'static str,
    pub batch_id: u64,
    /// 内容短标识（截 24 字符、去路径分隔符），不是文件名或路径。
    pub photo: String,
    pub attempt: u64,
    pub revision: u64,
    /// 绝对微秒，进程内单调原点到事件时刻，与 `c12-preview.jsonl` 同钟。
    pub t_us: u64,
}

/// A measured production work interval in the same Rust clock as batch items.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkInterval {
    stage: &'static str,
    /// Service-generated identities only (no paths, names, or pixels).
    identity: serde_json::Value,
    start_us: u64,
    end_us: u64,
}

/// 有界事件日志。关闭时 `emit` 立即返回；序号只在真正记录时推进。
#[derive(Debug)]
pub struct ObserveLog {
    enabled: bool,
    origin: Instant,
    events: Mutex<Vec<ObserveEvent>>,
    intervals: Mutex<std::collections::VecDeque<WorkInterval>>,
    next_seq: AtomicU64,
}

impl Default for ObserveLog {
    fn default() -> Self {
        Self::new(false)
    }
}

impl ObserveLog {
    #[must_use]
    pub fn new(enabled: bool) -> Self {
        Self {
            enabled,
            origin: Instant::now(),
            events: Mutex::new(Vec::new()),
            intervals: Mutex::new(std::collections::VecDeque::new()),
            next_seq: AtomicU64::new(1),
        }
    }

    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.enabled
    }

    #[must_use]
    pub const fn origin(&self) -> Instant {
        self.origin
    }

    #[must_use]
    pub fn now_us(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    #[must_use]
    pub fn start_work(&self) -> Option<u64> {
        self.enabled.then(|| self.now_us())
    }

    pub fn finish_work(
        &self,
        stage: &'static str,
        start_us: Option<u64>,
        identity: impl FnOnce() -> serde_json::Value,
    ) {
        if let Some(start_us) = start_us.filter(|_| self.enabled) {
            let interval = WorkInterval {
                stage,
                start_us,
                end_us: self.now_us(),
                identity: identity(),
            };
            if let Ok(mut records) = self.intervals.lock() {
                if records.len() == MAX_EVENTS {
                    records.pop_front();
                }
                records.push_back(interval);
            }
        }
    }

    #[must_use]
    pub fn work_intervals(&self) -> Vec<WorkInterval> {
        self.intervals.lock().map_or_else(
            |_| Vec::new(),
            |rows| rows.iter().rev().take(128).cloned().collect(),
        )
    }

    /// 内容短标识：截前 24 字符并去掉路径分隔符，避免日志里出现路径。
    fn short_label(id: &str) -> String {
        id.chars()
            .take(24)
            .filter(|c| *c != '/' && *c != '\\')
            .collect()
    }

    pub fn emit(
        &self,
        event: &'static str,
        batch_id: u64,
        photo_id: &str,
        attempt: u64,
        revision: u64,
    ) {
        if !self.enabled {
            return;
        }
        let seq = self.next_seq.fetch_add(1, Ordering::AcqRel);
        let entry = ObserveEvent {
            seq,
            event,
            batch_id,
            photo: Self::short_label(photo_id),
            attempt,
            revision,
            t_us: self.now_us(),
        };
        if let Ok(mut events) = self.events.lock() {
            if events.len() >= MAX_EVENTS {
                events.remove(0);
            }
            events.push(entry);
        }
    }

    #[must_use]
    pub fn events(&self) -> Vec<ObserveEvent> {
        self.events
            .lock()
            .map_or_else(|_| Vec::new(), |events| events.clone())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn disabled_log_emits_nothing() {
        let log = ObserveLog::new(false);
        log.emit("export.published", 1, "sha256:abc#raw", 1, 7);
        assert_eq!(log.events().len(), 0);
    }

    #[test]
    fn enabled_log_records_absolute_time_and_identity() {
        let log = ObserveLog::new(true);
        log.emit("export.claim", 9, "sha256:abcdef#raw", 1, 7);
        log.emit("export.published", 9, "sha256:abcdef#raw", 1, 7);
        let events = log.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].event, "export.claim");
        assert_eq!(events[1].event, "export.published");
        assert_eq!(events[1].batch_id, 9);
        assert_eq!(events[1].attempt, 1);
        assert_eq!(events[1].revision, 7);
        assert!(events[1].t_us >= events[0].t_us, "绝对时钟单调不倒退");
        assert_eq!(events[1].photo, "sha256:abcdef#raw");
    }

    #[test]
    fn work_and_publication_share_one_origin() {
        let log = ObserveLog::new(true);
        let begin = log.start_work();
        log.emit("export.claim", 1, "photo", 1, 3);
        log.finish_work("test.codec", begin, || serde_json::json!({"taskId": 42}));
        log.emit("export.published", 1, "photo", 1, 3);
        let events = log.events();
        let work = log.work_intervals();
        assert_eq!(work.len(), 1);
        assert!(work[0].start_us <= events[0].t_us);
        assert!(events[0].t_us <= work[0].end_us);
        assert!(work[0].end_us <= events[1].t_us);
        let disabled = ObserveLog::new(false);
        disabled.finish_work("test.codec", disabled.start_work(), || {
            panic!("must remain gated")
        });
        assert!(disabled.work_intervals().is_empty());
    }

    #[test]
    fn photo_label_has_no_path_separator() {
        let log = ObserveLog::new(true);
        log.emit("export.claim", 1, "file:///private/secret/photo#raw", 1, 0);
        let events = log.events();
        assert!(!events[0].photo.contains('/'));
        assert!(!events[0].photo.contains('\\'));
    }
}
