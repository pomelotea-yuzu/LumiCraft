//! V3-26 · 完整备份目录包与资源迁移。
//!
//! 与 C29 的单文件 `.lcbackup`（只含档库快照）互补：目录包额外归集库外受管素材、可选原片
//! 与可迁移偏好，供跨目录／外接盘／换机恢复。[`manifest`] 只做只读归集与声明，写出／预检／
//! 切换在后续任务接入；这里先定义稳定的错误分类，便于上层映射为 [`crate::error::ServiceError`]。

pub mod collect;
pub mod manifest;
pub mod preferences;

/// 目录包层的阶段化错误；对外由 `ServiceError` 的稳定码承载。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleError {
    /// 快照只读扫描失败（不可读、表缺失或字段异常）。
    Scan(&'static str),
}

impl BundleError {
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::Scan(_) => "service.backup.bundle.scan",
        }
    }

    #[must_use]
    pub const fn stage(&self) -> &'static str {
        match self {
            Self::Scan(w) => w,
        }
    }
}

impl From<BundleError> for crate::error::ServiceError {
    fn from(value: BundleError) -> Self {
        // 完整备份沿用备份稳定码族，避免为同一能力引入第二套对外码。
        Self::Backup(crate::backup::BackupError::Rejected(value.stage()))
    }
}
