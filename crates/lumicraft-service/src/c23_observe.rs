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

/// 有界事件日志。关闭时 `emit` 立即返回；序号只在真正记录时推进。
#[derive(Debug)]
pub struct ObserveLog {
    enabled: bool,
    origin: Instant,
    events: Mutex<Vec<ObserveEvent>>,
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
            next_seq: AtomicU64::new(1),
        }
    }

    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.enabled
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
            t_us: u64::try_from(self.origin.elapsed().as_micros()).unwrap_or(u64::MAX),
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
    fn photo_label_has_no_path_separator() {
        let log = ObserveLog::new(true);
        log.emit("export.claim", 1, "file:///private/secret/photo#raw", 1, 0);
        let events = log.events();
        assert!(!events[0].photo.contains('/'));
        assert!(!events[0].photo.contains('\\'));
    }
}
