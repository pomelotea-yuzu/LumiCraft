//! 分段观测（任务 6.3、V22）。
//!
//! 每条事件只带 source 短标识、frame seq、task id、耗时微秒和脱敏的阶段详情；
//! **不写路径、EXIF 或像素**。跨进程时钟与 `WebContent` 内存无法可靠归属，报告里显式标注，
//! 不把这张表冒充整应用 p95 或 RSS。

use std::sync::Mutex;
use std::time::Instant;

use serde::Serialize;

const MAX_EVENTS: usize = 4096;

/// 内存口径边界：服务只记进程内分项计数，平台私有分配另测。
pub const MEMORY_BOUNDARY: &str =
    "进程内分项预算计数；平台解码器与 WebContent 的内存不可归属，需 Release 采样单列";

/// IPC 时间线的边界：JS 的 `performance.now()` 与 Rust 的 `Instant` 不同钟，
/// 只能在同一进程内比较，不能相减得出端到端耗时。
pub const IPC_BOUNDARY: &str =
    "ipc/draw 用前端时钟，execute/encode 用 Rust 时钟；跨进程区间只能按先后关系记录";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TraceContext {
    pub source_id: String,
    pub seq: Option<u64>,
    pub task_id: Option<u64>,
}

impl TraceContext {
    #[must_use]
    pub fn source(source_id: impl Into<String>) -> Self {
        Self {
            source_id: source_id.into(),
            seq: None,
            task_id: None,
        }
    }

    #[must_use]
    pub const fn with_seq(mut self, seq: u64) -> Self {
        self.seq = Some(seq);
        self
    }

    #[must_use]
    pub const fn with_task(mut self, task: u64) -> Self {
        self.task_id = Some(task);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceEvent {
    /// 阶段名：open / identity / decode / `raw_develop` / execute / output / encode / publish / cache / ipc / draw。
    pub stage: &'static str,
    pub source_id: String,
    pub seq: Option<u64>,
    pub task_id: Option<u64>,
    pub micros: u64,
    pub detail: String,
}

#[derive(Debug, Default)]
pub struct TraceLog {
    events: Mutex<Vec<TraceEvent>>,
}

impl TraceLog {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn emit(&self, stage: &'static str, ctx: TraceContext, micros: u64, detail: &str) {
        if let Ok(mut events) = self.events.lock() {
            if events.len() >= MAX_EVENTS {
                events.remove(0);
            }
            events.push(TraceEvent {
                stage,
                source_id: ctx.source_id,
                seq: ctx.seq,
                task_id: ctx.task_id,
                micros,
                detail: detail.to_string(),
            });
        }
    }

    #[must_use]
    pub fn timed<'a>(&'a self, stage: &'static str, ctx: TraceContext) -> StageGuard<'a> {
        StageGuard {
            log: self,
            stage,
            ctx,
            started: Instant::now(),
            detail: String::new(),
        }
    }

    #[must_use]
    pub fn events(&self) -> Vec<TraceEvent> {
        self.events
            .lock()
            .map_or_else(|_| Vec::new(), |events| events.clone())
    }

    /// 按阶段聚合，供 Release 报告直接引用；样本数很少时不给出 p95 承诺。
    #[must_use]
    pub fn summary(&self) -> Vec<TraceSummary> {
        let mut out: Vec<TraceSummary> = Vec::new();
        for event in self.events() {
            let index = out
                .iter()
                .position(|s| s.stage == event.stage)
                .unwrap_or_else(|| {
                    out.push(TraceSummary {
                        stage: event.stage,
                        count: 0,
                        total_micros: 0,
                        max_micros: 0,
                    });
                    out.len() - 1
                });
            let slot = &mut out[index];
            slot.count += 1;
            slot.total_micros += event.micros;
            slot.max_micros = slot.max_micros.max(event.micros);
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceSummary {
    pub stage: &'static str,
    pub count: u64,
    pub total_micros: u64,
    pub max_micros: u64,
}

#[derive(Debug)]
pub struct StageGuard<'a> {
    log: &'a TraceLog,
    stage: &'static str,
    ctx: TraceContext,
    started: Instant,
    detail: String,
}

impl StageGuard<'_> {
    pub fn set_detail(&mut self, detail: impl Into<String>) {
        self.detail = detail.into();
    }
}

impl Drop for StageGuard<'_> {
    fn drop(&mut self) {
        self.log.emit(
            self.stage,
            self.ctx.clone(),
            u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX),
            &self.detail,
        );
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn guard_records_stage_without_paths() {
        let log = TraceLog::new();
        {
            let mut guard = log.timed("decode", TraceContext::source("sha256:abc#raw").with_seq(7));
            guard.set_detail("source_kind=raw");
        }
        let events = log.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, "decode");
        assert_eq!(events[0].seq, Some(7));
        assert!(!events[0].detail.contains('/'));
        assert_eq!(log.summary()[0].count, 1);
    }

    #[test]
    fn log_is_bounded() {
        let log = TraceLog::new();
        for _ in 0..MAX_EVENTS + 10 {
            log.emit("cache", TraceContext::source("s"), 1, "hit");
        }
        assert_eq!(log.events().len(), MAX_EVENTS);
        assert_eq!(log.summary()[0].count, MAX_EVENTS as u64);
    }
}
