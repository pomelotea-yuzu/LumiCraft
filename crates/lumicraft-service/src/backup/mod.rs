//! C29 · 本地备份与恢复。
//!
//! 权威数据只有一份 SQLite 档库。本模块做三件事：取得门位后的事务一致快照并封装成
//! `.lcbackup`（[`format`]），先校验候选再签发一次性票（[`validate`]），以及在同一
//! `workspace.lock` guard 下把旧库换成候选、持久化可回退记录并支持启动判定（[`switch`]）。
//! 不备份原片与私有素材本体、缓存、草稿、成片或发布账本。

/// V3-26 · 完整备份目录包与资源迁移。
pub mod bundle;
/// V3-02 · `.lcedit` 单版本编辑副本。
pub mod edit_copy;
pub mod flow;
pub mod format;
pub mod gate;
pub mod inspect;
/// V3-02 · 自动轮换的本机近期备份。
pub mod rotation;
pub mod schema;
/// V4-22 · 选择性恢复：候选读取、依赖预检与结果查询。
pub mod selective;
pub mod stage;
pub mod switch;
/// V3-02 · 升级前保护与副本迁移。
pub mod upgrade;

use crate::error::ServiceError;

/// 备份层的阶段化错误；对外由 [`ServiceError`] 的稳定码承载，这里保留可判定的分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackupError {
    /// 候选文件损坏、裸库、版本不兼容、尾随内容或摘要不符。
    Rejected(&'static str),
    /// 目标路径被占、落在应用数据内部或不可写。
    Target(&'static str),
    /// 结构白名单之外（额外表／视图／触发器／虚拟表）。
    Schema(&'static str),
    /// 字段长度／尺寸乘积超预算，物化前拒绝。
    Budget(&'static str),
    /// 内部引用断链（当前方案指针、上次成员、文档内引用）。
    BrokenRef(&'static str),
    /// 写入未能落定、有未解决的失败、门位被占。
    Unsettled(&'static str),
    /// 切换中断且不可自动裁决，阻写并保全双方。
    Undecidable(&'static str),
    /// 用户取消、票过期或重复消费。
    Stale(&'static str),
    /// 磁盘／权限／空间故障。
    Io(&'static str),
}

impl BackupError {
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::Rejected(_) => "service.backup.rejected",
            Self::Target(_) => "service.backup.target",
            Self::Schema(_) => "service.backup.schema",
            Self::Budget(_) => "service.backup.budget",
            Self::BrokenRef(_) => "service.backup.broken_ref",
            Self::Unsettled(_) => "service.backup.unsettled",
            Self::Undecidable(_) => "service.backup.undecidable",
            Self::Stale(_) => "service.backup.stale",
            Self::Io(_) => "service.backup.io",
        }
    }

    #[must_use]
    pub const fn stage(&self) -> &'static str {
        match self {
            Self::Rejected(w)
            | Self::Target(w)
            | Self::Schema(w)
            | Self::Budget(w)
            | Self::BrokenRef(w)
            | Self::Unsettled(w)
            | Self::Undecidable(w)
            | Self::Stale(w)
            | Self::Io(w) => w,
        }
    }
}

impl From<BackupError> for ServiceError {
    fn from(value: BackupError) -> Self {
        Self::Backup(value)
    }
}

/// 计算普通文件的 SHA-256（小写十六进制），用于档库位身份核对。
///
/// # Errors
///
/// 文件不可读或读取失败。
pub fn file_sha256(path: &std::path::Path) -> Result<String, BackupError> {
    use sha2::Digest as _;
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|_| BackupError::Io("sha_open"))?;
    let mut buf = vec![0_u8; 64 * 1024];
    let mut hasher = sha2::Sha256::new();
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|_| BackupError::Io("sha_read"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format::hex_digest(hasher.finalize()))
}

/// 计算字节切片的 SHA-256（小写十六进制），用于清单摘要与内存视图核对。
#[must_use]
pub fn file_sha256_from_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format::hex_digest(Sha256::digest(bytes))
}

impl From<format::FormatError> for BackupError {
    fn from(value: format::FormatError) -> Self {
        match value {
            format::FormatError::Malformed(s) => Self::Rejected(s),
            format::FormatError::Length => Self::Rejected("length"),
            format::FormatError::Digest => Self::Rejected("digest"),
            format::FormatError::Target(s) => Self::Target(s),
            format::FormatError::Io(s) => Self::Io(s),
        }
    }
}
