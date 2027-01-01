//! V4-22/任务 8 · 选择性恢复发布意图、暂存与原子无覆盖发布。
//!
//! 发布意图与逐文件证据写在选择性恢复专用暂存区；文件在各自目标卷先写临时普通文件并
//! 复核摘要，再以同卷硬链接原子无覆盖发布。失败保留意图供核对与重试；复用同字节既有
//! 文件返回明确复用，不覆盖不同内容。

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::ServiceError;

/// 选择性恢复操作专用区域（相对工作区）。
pub const SELECTIVE_OPS_DIR: &str = "backup-staging/selective/ops";

/// 目标卷发布条件（测试可注入模拟空间不足、不可写、断盘与不支持无覆盖发布）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishEnvironment {
    pub available_bytes: Option<u64>,
    pub writable: bool,
    pub supports_no_overwrite: bool,
    pub online: bool,
}

impl PublishEnvironment {
    /// 真实目标卷条件：探针目录可写、可读空间与硬链接支持由实际发布验证。
    #[must_use]
    pub fn probe(parent: &Path) -> Self {
        let meta = std::fs::metadata(parent);
        let online = meta.is_ok();
        let writable = online && probe_writable(parent);
        Self {
            available_bytes: available_space(parent),
            writable,
            supports_no_overwrite: true,
            online,
        }
    }

    /// 核对空间与可写条件；错误返回稳定原因码。
    ///
    /// # Errors
    ///
    /// 卷离线、不可写、空间不足或不支持无覆盖发布。
    pub fn check(&self, needed_bytes: u64) -> Result<(), &'static str> {
        if !self.online {
            return Err("selective.volume_offline");
        }
        if !self.writable {
            return Err("selective.target_not_writable");
        }
        if !self.supports_no_overwrite {
            return Err("selective.volume_unsupported");
        }
        if let Some(available) = self.available_bytes
            && needed_bytes > available
        {
            return Err("selective.space_insufficient");
        }
        Ok(())
    }
}

fn probe_writable(parent: &Path) -> bool {
    let probe = parent.join(format!(
        ".lumicraft-selective-probe-{}-{}",
        std::process::id(),
        crate::backup::flow::new_id("p")
    ));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[allow(unsafe_code, reason = "仅调用 libc::statfs 读取目标卷可用空间")]
fn available_space(parent: &Path) -> Option<u64> {
    let path = std::ffi::CString::new(parent.to_string_lossy().as_bytes()).ok()?;
    let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statfs(path.as_ptr(), &raw mut stat) } != 0 {
        return None;
    }
    Some(u64::from(stat.f_bsize).saturating_mul(stat.f_bavail))
}

/// 计算文件 SHA-256（小写十六进制）。
#[must_use]
pub fn file_sha256(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Some(hex_digest(hasher.finalize()))
}

fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in bytes.as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// 同卷原子无覆盖发布：临时文件写齐并回读摘要后硬链接到最终名。
///
/// 目标已存在同字节返回 `Ok(false)`（明确复用）；不同内容返回目标占用错误。
///
/// # Errors
///
/// 空间不足、不可写、目标被占用、卷不可用或不支持无覆盖发布。
pub fn publish_file_no_overwrite(
    source: &Path,
    target: &Path,
    expected_sha256: &str,
) -> Result<bool, &'static str> {
    let expected = expected_sha256.to_ascii_lowercase();
    let parent = target.parent().ok_or("selective.target_path")?;
    if target.exists() {
        return match file_sha256(target) {
            Some(digest) if digest.eq_ignore_ascii_case(&expected) => Ok(false),
            Some(_) => Err("selective.target_occupied"),
            None => Err("selective.volume_offline"),
        };
    }
    std::fs::create_dir_all(parent).map_err(|error| io_code(&error))?;
    let temp = parent.join(format!(
        ".lumicraft-selective-{}-{}.tmp",
        std::process::id(),
        crate::backup::flow::new_id("f")
    ));
    let mut input = std::fs::File::open(source).map_err(|_| "selective.source_missing")?;
    let mut output = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|error| io_code(&error))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|_| "selective.source_missing")?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        output
            .write_all(&buffer[..read])
            .map_err(|error| io_code(&error))?;
    }
    output.sync_all().map_err(|error| io_code(&error))?;
    drop(output);
    if !hex_digest(hasher.finalize()).eq_ignore_ascii_case(&expected) {
        let _ = std::fs::remove_file(&temp);
        return Err("selective.payload_changed");
    }
    match std::fs::hard_link(&temp, target) {
        Ok(()) => {
            let _ = std::fs::remove_file(&temp);
            Ok(true)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&temp);
            match file_sha256(target) {
                Some(digest) if digest.eq_ignore_ascii_case(&expected) => Ok(false),
                Some(_) => Err("selective.target_occupied"),
                None => Err("selective.volume_offline"),
            }
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(io_code(&error))
        }
    }
}

fn io_code(error: &std::io::Error) -> &'static str {
    match error.raw_os_error() {
        Some(libc::ENOSPC | libc::EDQUOT) => "selective.space_insufficient",
        Some(libc::EACCES | libc::EPERM | libc::EROFS) => "selective.target_not_writable",
        Some(libc::ENOENT | libc::ENOTDIR | libc::EIO) => "selective.volume_offline",
        Some(libc::EOPNOTSUPP | libc::EXDEV) => "selective.volume_unsupported",
        _ => match error.kind() {
            std::io::ErrorKind::PermissionDenied => "selective.target_not_writable",
            std::io::ErrorKind::NotFound => "selective.volume_offline",
            _ => "selective.publish_failed",
        },
    }
}

/// 计划发布的单个文件及其证据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IntentFile {
    pub role: String,
    pub identity: String,
    pub final_path: String,
    pub expected_sha256: String,
    pub published: bool,
    pub reused: bool,
}

/// 持久化的发布意图（位于选择性恢复专用暂存区）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishIntent {
    pub op_id: String,
    pub candidate_id: String,
    pub target_generation: String,
    pub target_db_path: String,
    pub plan_digest: String,
    /// `planned` / `files_published` / `committed` / `abandoned`。
    pub status: String,
    pub created_at: i64,
    pub files: Vec<IntentFile>,
}

impl PublishIntent {
    /// 意图落点目录（按操作 ID 隔离）。
    #[must_use]
    pub fn dir(workspace: &Path, op_id: &str) -> PathBuf {
        workspace.join(SELECTIVE_OPS_DIR).join(op_id)
    }

    /// 意图文件路径。
    #[must_use]
    pub fn path(workspace: &Path, op_id: &str) -> PathBuf {
        Self::dir(workspace, op_id).join("intent.json")
    }

    /// 写入或更新意图文件。
    ///
    /// # Errors
    ///
    /// 目录或文件不可写。
    pub fn save(&self, workspace: &Path) -> Result<PathBuf, ServiceError> {
        let dir = Self::dir(workspace, &self.op_id);
        std::fs::create_dir_all(&dir).map_err(|_| ServiceError::Fault("selective.stage_dir"))?;
        let path = dir.join("intent.json");
        let json = serde_json::to_vec(self).map_err(|_| ServiceError::Fault("selective.intent"))?;
        let tmp = dir.join(format!(".intent-{}.tmp", crate::backup::flow::new_id("i")));
        std::fs::write(&tmp, &json).map_err(|_| ServiceError::Fault("selective.stage_write"))?;
        std::fs::rename(&tmp, &path).map_err(|_| ServiceError::Fault("selective.stage_write"))?;
        Ok(path)
    }

    /// 读取专用区域中的未决意图（坏文件跳过）。
    #[must_use]
    pub fn list_pending(workspace: &Path) -> Vec<Self> {
        let root = workspace.join(SELECTIVE_OPS_DIR);
        let Ok(entries) = std::fs::read_dir(root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path().join("intent.json");
            if let Ok(bytes) = std::fs::read(path)
                && let Ok(intent) = serde_json::from_slice::<Self>(&bytes)
            {
                out.push(intent);
            }
        }
        out.sort_by(|left, right| left.op_id.cmp(&right.op_id));
        out
    }

    /// 发布前核对目标卷空间与可写条件。
    ///
    /// # Errors
    ///
    /// 卷离线、不可写、空间不足或不支持无覆盖发布。
    pub fn check_volume(&self, parent: &Path, needed_bytes: u64) -> Result<(), ServiceError> {
        PublishEnvironment::probe(parent)
            .check(needed_bytes)
            .map_err(ServiceError::Fault)
    }
}
