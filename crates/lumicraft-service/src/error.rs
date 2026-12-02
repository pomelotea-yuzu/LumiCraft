//! 服务层错误：沿用 io 的 `stage + code`，只新增服务自己的任务／预算分类。
//!
//! 这里不重新发明解码、参数或发布错误：它们原样带着 io 的稳定码穿过服务层。
//! `Display` 与 `stable_code` 都不含路径、EXIF 或像素（与 io 同一条红线）。

use core::fmt;

use lumicraft_core::{ExecError, PlanError};
use lumicraft_io::IoError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    /// 来自 io 的打开／身份／解码／编码／发布失败。
    Io(IoError),
    /// 计划编译失败。
    Plan(PlanError),
    /// CPU 执行失败。
    Exec(ExecError),
    /// 单项任务已占用（预览与导出分开计数）。
    Busy(&'static str),
    /// 截止点之前取消。
    Cancelled(&'static str),
    /// 预算不足或算术溢出。
    Budget(&'static str),
    /// 还没有打开会话。
    NoSession,
    /// 草稿尚未提交成快照。
    NotCommitted,
    /// 请求与当前会话／代次不符。
    Stale(&'static str),
    /// 诊断注入点触发。
    Fault(&'static str),
}

impl ServiceError {
    /// 给 Tauri 与日志用的稳定码。形如 `service.busy.export` 或 `io.decode.raw_decode_failed`。
    #[must_use]
    pub fn stable_code(&self) -> String {
        match self {
            Self::Io(e) => e.stable_code(),
            Self::Plan(e) => format!("service.plan.{e}"),
            Self::Exec(e) => format!("service.exec.{e}"),
            Self::Busy(what) => format!("service.busy.{what}"),
            Self::Cancelled(what) => format!("service.cancelled.{what}"),
            Self::Budget(what) => format!("service.budget.{what}"),
            Self::NoSession => "service.session.none".to_string(),
            Self::NotCommitted => "service.session.not_committed".to_string(),
            Self::Stale(what) => format!("service.stale.{what}"),
            Self::Fault(what) => format!("service.fault.{what}"),
        }
    }
}

impl fmt::Display for ServiceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.stable_code())
    }
}

impl std::error::Error for ServiceError {}

impl From<IoError> for ServiceError {
    fn from(value: IoError) -> Self {
        Self::Io(value)
    }
}

impl From<PlanError> for ServiceError {
    fn from(value: PlanError) -> Self {
        Self::Plan(value)
    }
}

impl From<ExecError> for ServiceError {
    fn from(value: ExecError) -> Self {
        Self::Exec(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_io::{IoErrorCode, Stage};

    #[test]
    fn stable_codes_keep_io_identity_and_never_carry_paths() {
        let e = ServiceError::from(IoError::new(Stage::Identity, IoErrorCode::SourceChanged));
        assert_eq!(e.stable_code(), "io.identity.source_changed");
        for e in [
            ServiceError::Busy("export"),
            ServiceError::Cancelled("export"),
            ServiceError::Budget("work"),
            ServiceError::NoSession,
            ServiceError::NotCommitted,
            ServiceError::Stale("view"),
            ServiceError::Fault("delay"),
        ] {
            let text = e.to_string();
            assert!(!text.contains('/'), "错误文本含路径: {text}");
            assert!(text.starts_with("service."), "{text}");
        }
    }
}
