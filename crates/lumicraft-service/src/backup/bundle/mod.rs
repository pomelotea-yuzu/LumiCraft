//! V3-26 · 完整备份目录包与资源迁移。
//!
//! 与 C29 的单文件 `.lcbackup`（只含档库快照）互补：目录包额外归集库外受管素材、可选原片
//! 与可迁移偏好，供跨目录／外接盘／换机恢复。[`manifest`] 只做只读归集与声明，写出／预检／
//! 切换在后续任务接入；这里先定义稳定的错误分类，便于上层映射为 [`crate::error::ServiceError`]。

pub mod apply;
pub mod collect;
pub mod manifest;
pub mod migration;
pub mod package;
pub mod preferences;
pub mod provenance;
pub mod queue_migration;
pub mod rebind;
pub mod restore;

/// 目录包层的阶段化错误；对外由 `ServiceError` 的稳定码承载。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleError {
    /// 快照只读扫描失败（不可读、表缺失或字段异常）。
    Scan(&'static str),
    /// 目录包损坏：声明携带的载荷未通过核验、快照摘要不符或结构错误。
    Damaged(&'static str),
    /// 格式不兼容：版本不受支持或不是本目录包。
    Incompatible(&'static str),
    /// 目标路径被占、落在应用数据内部或不可写。
    Target(&'static str),
    /// 票失效、取消或重复消费。
    Stale(&'static str),
}

impl BundleError {
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::Scan(_) => "service.backup.bundle.scan",
            Self::Damaged(_) => "service.backup.bundle.damaged",
            Self::Incompatible(_) => "service.backup.bundle.incompatible",
            Self::Target(_) => "service.backup.bundle.target",
            Self::Stale(_) => "service.backup.bundle.stale",
        }
    }

    #[must_use]
    pub const fn stage(&self) -> &'static str {
        match self {
            Self::Scan(w)
            | Self::Damaged(w)
            | Self::Incompatible(w)
            | Self::Target(w)
            | Self::Stale(w) => w,
        }
    }
}

impl From<BundleError> for crate::error::ServiceError {
    fn from(value: BundleError) -> Self {
        use crate::backup::BackupError;
        // 完整备份沿用备份稳定码族，避免为同一能力引入第二套对外码。
        let mapped = match value {
            BundleError::Scan(w) | BundleError::Damaged(w) | BundleError::Incompatible(w) => {
                BackupError::Rejected(w)
            }
            BundleError::Target(w) => BackupError::Target(w),
            BundleError::Stale(w) => BackupError::Stale(w),
        };
        Self::Backup(mapped)
    }
}
