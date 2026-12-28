//! 服务层错误：沿用 io 的 `stage + code`，只新增服务自己的任务／预算分类。
//!
//! 这里不重新发明解码、参数或发布错误：它们原样带着 io 的稳定码穿过服务层。
//! `Display` 与 `stable_code` 都不含路径、EXIF 或像素（与 io 同一条红线）。

use core::fmt;

use lumicraft_core::{DocumentError, ExecError, PlanError};

use crate::archive::ArchiveError;
use crate::gesture::LedgerError;
use crate::patch::PatchError;
use lumicraft_io::IoError;

/// 服务层错误。`Document` 与 `Ledger` 带 f32 相关的校验细节，因此本枚举只到
/// `PartialEq`：稳定码才是对外可比对的等价关系。
#[derive(Debug, Clone, PartialEq)]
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
    /// 单项峰值超过分项硬上限（C25 D4）：释放其他占用也无法满足，
    /// 不可重试，桌面侧不得当成"临时挤占"反复重试或标坏。
    BudgetOverLimit(&'static str),
    /// 外部输入定位／读取／核对失败；只带稳定码，不带路径。
    External(String),
    /// 还没有打开会话。
    NoSession,
    /// 草稿尚未提交成快照。
    NotCommitted,
    /// 请求与当前会话／代次不符。
    Stale(&'static str),
    /// C31/T08：本实例的帧传输未应答，已隔离，不再接纳新帧；租约只能等进程退出回收。
    FrameQuarantined,
    /// 文档内容不合法（裁剪、渐变、参数作用域）。
    Document(DocumentError),
    /// 账本层的命令被拒（过期令牌、冻结、历史为空）。
    Ledger(LedgerError),
    /// 存档层失败（锁、事务、封档）。
    Archive(ArchiveError),
    /// C10 按项补丁层拒绝。
    Patch(PatchError),
    /// C13 单 LUT 算子与引用校验失败。
    Lut(lumicraft_core::LutError),
    /// C13 `.cube` 导入的格式／限额失败。
    Cube(lumicraft_io::CubeError),
    /// C29 备份／恢复的阶段化失败（封装、结构、预算、切换或门位）。
    Backup(crate::backup::BackupError),
    /// V3-25 生成式处理的配置、凭据与受限下载失败；只带稳定码。
    Generative(String),
    /// 历史步骤、保存点或投影不可用／不可解释；只带稳定原因。
    History(&'static str),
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
            Self::BudgetOverLimit(what) => format!("service.budget.over_limit.{what}"),
            Self::External(code) => format!("service.external.{code}"),
            Self::NoSession => "service.session.none".to_string(),
            Self::NotCommitted => "service.session.not_committed".to_string(),
            Self::Stale(what) => format!("service.stale.{what}"),
            Self::FrameQuarantined => "service.frame.quarantined".to_string(),
            Self::Document(e) => format!("service.document.{e}"),
            Self::Ledger(e) => e.stable_code().to_string(),
            Self::Archive(e) => e.stable_code().to_string(),
            Self::Patch(e) => e.stable_code().to_string(),
            Self::Lut(e) => format!("service.lut.{e}"),
            Self::Cube(e) => format!("service.cube.{e}"),
            Self::Backup(e) => e.stable_code().to_string(),
            Self::Generative(code) => format!("service.generative.{code}"),
            Self::History(code) => format!("service.history.{code}"),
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

impl From<DocumentError> for ServiceError {
    fn from(value: DocumentError) -> Self {
        Self::Document(value)
    }
}

impl From<LedgerError> for ServiceError {
    fn from(value: LedgerError) -> Self {
        Self::Ledger(value)
    }
}

impl From<ArchiveError> for ServiceError {
    fn from(value: ArchiveError) -> Self {
        Self::Archive(value)
    }
}

impl From<PatchError> for ServiceError {
    fn from(value: PatchError) -> Self {
        Self::Patch(value)
    }
}

impl From<PlanError> for ServiceError {
    fn from(value: PlanError) -> Self {
        Self::Plan(value)
    }
}

impl From<ExecError> for ServiceError {
    fn from(value: ExecError) -> Self {
        // C31/T09：执行侧中止必须映到正式 Cancelled，冻结批项按 Cancelled 终态
        // 释放票；若留作 Exec，中途取消会被误判 Failed 并走另一套票持有规则。
        match value {
            ExecError::Cancelled => Self::Cancelled("exec"),
            other => Self::Exec(other),
        }
    }
}

impl From<lumicraft_core::LutError> for ServiceError {
    fn from(value: lumicraft_core::LutError) -> Self {
        Self::Lut(value)
    }
}

impl From<lumicraft_io::CubeError> for ServiceError {
    fn from(value: lumicraft_io::CubeError) -> Self {
        Self::Cube(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_io::{IoErrorCode, Stage};

    #[test]
    fn exec_cancelled_maps_to_formal_cancelled() {
        let e = ServiceError::from(ExecError::Cancelled);
        assert_eq!(e, ServiceError::Cancelled("exec"));
        // 真实执行错误仍保留 Exec 分类，不混为取消。
        let other = ServiceError::from(ExecError::Overflow);
        assert!(matches!(other, ServiceError::Exec(_)));
    }

    #[test]
    fn stable_codes_keep_io_identity_and_never_carry_paths() {
        let e = ServiceError::from(IoError::new(Stage::Identity, IoErrorCode::SourceChanged));
        assert_eq!(e.stable_code(), "io.identity.source_changed");
        for e in [
            ServiceError::Busy("export"),
            ServiceError::Document(lumicraft_core::DocumentError::CropEmpty),
            ServiceError::Ledger(LedgerError::StaleGesture),
            ServiceError::Archive(ArchiveError::Busy),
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
