//! V3-26 · 完整备份目录包与资源迁移。
//!
//! 与 C29 的单文件 `.lcbackup`（只含档库快照）互补：目录包额外归集库外受管素材、可选原片
//! 与可迁移偏好，供跨目录／外接盘／换机恢复。[`manifest`] 只做只读归集与声明，写出／预检／
//! 切换在后续任务接入；这里先定义稳定的错误分类，便于上层映射为 [`crate::error::ServiceError`]。

pub mod apply;
pub mod collect;
pub mod creation;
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

/// V4-02：清理快照副本中的机器级外部服务启用状态与运行授权。
///
/// 完整备份在生成清单与摘要前对私有打包快照调用；恢复候选在计算切换身份前复用同一规则，
/// 兼容仍带启用设置的旧包。源活动库、目标机钥匙串与已采用的生成对象／来源记录保持原样，
/// 恢复后由用户从原设置入口主动启用外部服务。
///
/// V4-24：生成尝试记录跟随本机档库实例，不随备份、分享或恢复带到目标库；
/// 快照里的尝试行在此一并清空（表结构保留，接库后由本机重新记录）。
///
/// # Errors
///
/// 快照不可打开或清理失败。
pub fn scrub_service_state(db: &std::path::Path) -> Result<(), BundleError> {
    let conn =
        rusqlite::Connection::open(db).map_err(|_| BundleError::Scan("scrub_service_open"))?;
    let exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'generative_config')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BundleError::Scan("scrub_service_probe"))?;
    if exists {
        // 机器级启用与运行授权一律停用；模型标签与已采用对象不动。
        conn.execute("UPDATE generative_config SET enabled = 0", [])
            .map_err(|_| BundleError::Scan("scrub_service_config"))?;
    }
    let attempts: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'generative_attempt')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BundleError::Scan("scrub_service_probe"))?;
    if attempts {
        scrub_generative_attempts_conn(&conn)?;
    }
    conn.close()
        .map_err(|_| BundleError::Scan("scrub_service_close"))?;
    Ok(())
}

/// V4-24：清空快照副本中的生成尝试记录行；记录跟随本机档库实例，
/// 不随备份、分享或恢复带到目标库。表结构保留，接库后由本机重新记录。
///
/// 完整备份与恢复候选走 [`scrub_service_state`]；C29 单文件备份的预检暂存副本
/// 在摘要与票据生成前单独调用本函数（机器级启用状态按 V4-02 口径另行处理）。
///
/// # Errors
///
/// 快照不可打开或清理失败。
pub fn scrub_generative_attempts(db: &std::path::Path) -> Result<(), BundleError> {
    let conn =
        rusqlite::Connection::open(db).map_err(|_| BundleError::Scan("scrub_service_open"))?;
    scrub_generative_attempts_conn(&conn)?;
    conn.close()
        .map_err(|_| BundleError::Scan("scrub_service_close"))?;
    Ok(())
}

fn scrub_generative_attempts_conn(conn: &rusqlite::Connection) -> Result<(), BundleError> {
    let attempts: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'generative_attempt')",
            [],
            |row| row.get(0),
        )
        .map_err(|_| BundleError::Scan("scrub_service_probe"))?;
    if attempts {
        conn.execute("DELETE FROM generative_attempt", [])
            .map_err(|_| BundleError::Scan("scrub_service_attempt"))?;
    }
    Ok(())
}
