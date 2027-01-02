//! V4-24/2.5 · 传输临时载荷的专用暂存与清理。
//!
//! 请求体、响应体与响应头只落在权限仅限本机用户的应用专用暂存目录（0700），
//! 文件独占创建并按发起进程归属命名（0600）。完成、失败与取消由守卫统一删除；
//! 接库（重开）时只清理可核验属本应用命名、且归属进程已不存在或超过传输时限的
//! 遗留项。载荷不进档库、备份或诊断；密钥经钥匙串与进程间通道传递，不落盘。

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

const STAGING_DIR_NAME: &str = "lumicraft-generative-staging";
const FILE_PREFIX: &str = "lumicraft-gen";
/// 遗留判定时限：远超提交与下载的超时上限，存活传输的文件不会被误清。
pub(crate) const PAYLOAD_STALE_AFTER_SECS: i64 = 900;

static PAYLOAD_SEQ: AtomicU64 = AtomicU64::new(0);

/// 应用专用暂存目录：按需创建并限制为本机用户可访问；权限每次核对（幂等）。
pub(crate) fn staging_dir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(STAGING_DIR_NAME);
    fs::create_dir_all(&dir)?;
    let meta = fs::metadata(&dir)?;
    let current = meta.permissions().mode() & 0o777;
    if current != 0o700 {
        let mut permissions = meta.permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&dir, permissions)?;
    }
    Ok(dir)
}

/// 独占创建一个本进程归属、仅本机用户可读写的载荷文件。
///
/// 标签只允许小写字母并限长，防止路径拼接逃出暂存目录；同名冲突（理论上
/// 序列号不会复用）换号重试；目录不可建或写入受限即失败，由调用方按本地
/// 准备失败处理，不外发任何内容。
pub(crate) fn create_payload(tag: &str) -> std::io::Result<(PathBuf, fs::File)> {
    if tag.is_empty() || tag.len() > 16 || !tag.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "payload_tag_invalid",
        ));
    }
    let dir = staging_dir()?;
    for _ in 0..8 {
        let seq = PAYLOAD_SEQ.fetch_add(1, Ordering::SeqCst);
        let path = dir.join(format!("{FILE_PREFIX}-{}-{seq}.{tag}", std::process::id()));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "payload_name_exhausted",
    ))
}

/// 传输载荷守卫：作用域结束（完成、失败或取消）时删除全部关联文件。
pub(crate) struct PayloadSet(Vec<PathBuf>);

impl PayloadSet {
    /// 独占创建一组载荷文件并登记到守卫；任何一个失败即整体失败（已建文件随守卫删除）。
    pub(crate) fn create(tags: &[&str]) -> std::io::Result<Self> {
        let mut paths = Vec::with_capacity(tags.len());
        let result = (|| -> std::io::Result<()> {
            for tag in tags {
                let (path, mut file) = create_payload(tag)?;
                file.write_all(b"")?;
                drop(file);
                paths.push(path);
            }
            Ok(())
        })();
        if let Err(error) = result {
            for path in &paths {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
        Ok(Self(paths))
    }

    /// 登记的载荷路径；curl 以路径读写这些文件。
    pub(crate) fn paths(&self) -> &[PathBuf] {
        &self.0
    }
}

impl Drop for PayloadSet {
    fn drop(&mut self) {
        for path in &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

/// 接库（重开）时清理遗留载荷：只处理专用暂存目录内带本应用命名前缀的文件。
///
/// 本进程登记的文件可能仍被在途传输占用，一律跳过；其余文件按修改时间判定——
/// 超过传输时限的按可核验遗留清理，较新的可能是并行实例的在途载荷，保守保留。
/// 返回删除的文件数；目录不可用按无遗留处理。
pub(crate) fn sweep_stale_payloads(now_secs: i64, stale_after_secs: i64) -> usize {
    let Ok(dir) = staging_dir() else {
        return 0;
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return 0;
    };
    let prefix = format!("{FILE_PREFIX}-");
    let own_prefix = format!("{FILE_PREFIX}-{}-", std::process::id());
    let cutoff = now_secs.saturating_sub(stale_after_secs);
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(&prefix) || name.starts_with(&own_prefix) {
            continue;
        }
        let modified_ok = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
            .and_then(|duration| i64::try_from(duration.as_secs()).ok());
        let Some(modified) = modified_ok else {
            continue;
        };
        if modified <= cutoff && fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// 生产入口：按当前时钟与传输时限清理遗留载荷。
pub(crate) fn sweep_stale_payloads_now() -> usize {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(i64::MAX, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        });
    sweep_stale_payloads(now, PAYLOAD_STALE_AFTER_SECS)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::sync::Mutex as StdMutex;

    /// 目录敏感用例串行执行：同进程并发测试共享同一暂存目录与进程归属。
    static STAGING_TEST_LOCK: StdMutex<()> = StdMutex::new(());

    #[test]
    fn staging_dir_is_user_only() {
        let _guard = STAGING_TEST_LOCK.lock().unwrap();
        let dir = staging_dir().unwrap();
        let mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "暂存目录必须仅本机用户可访问");
    }

    #[test]
    fn payloads_are_exclusive_user_owned_and_guarded() {
        let _guard = STAGING_TEST_LOCK.lock().unwrap();
        let (path, mut file) = create_payload("body").unwrap();
        file.write_all(b"payload-bytes").unwrap();
        drop(file);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "载荷文件必须仅本机用户可读写");
        let second = create_payload("body").unwrap().0;
        assert_ne!(path, second, "载荷文件名独占不复用");
        // 守卫作用域结束（完成、失败或取消）后文件全部释放。
        {
            let set = PayloadSet::create(&["body", "reply", "head"]).unwrap();
            assert_eq!(set.paths().len(), 3);
            for path in set.paths() {
                assert!(path.exists());
                assert!(path.to_string_lossy().contains(STAGING_DIR_NAME));
            }
        }
        // 守卫里的文件已随作用域删除；独立创建的两个文件仍由测试自行清理。
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(&second);
    }

    #[test]
    fn guard_creation_failure_cleans_partial_files() {
        let _guard = STAGING_TEST_LOCK.lock().unwrap();
        // 非法标签（路径分隔）使第二个文件创建失败：已建文件必须随守卫清理。
        let result = PayloadSet::create(&["body", "evil/tag"]);
        assert!(result.is_err(), "非法标签应导致创建失败");
        let dir = staging_dir().unwrap();
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                name.starts_with(&format!("{FILE_PREFIX}-{}-", std::process::id()))
            })
            .collect();
        assert!(
            leftovers.is_empty(),
            "创建失败不得遗留半成品载荷: {leftovers:?}"
        );
    }

    #[test]
    fn sweep_removes_stale_foreign_payloads_and_keeps_ours() {
        let _guard = STAGING_TEST_LOCK.lock().unwrap();
        let dir = staging_dir().unwrap();
        let own = dir.join(format!(
            "{FILE_PREFIX}-{}-sweep-own.body",
            std::process::id()
        ));
        let foreign = dir.join(format!("{FILE_PREFIX}-424242-sweep-foreign.reply"));
        let foreign_fresh = dir.join(format!("{FILE_PREFIX}-424242-sweep-fresh.head"));
        let unrelated = dir.join("unrelated-file.tmp");
        for path in [&own, &foreign, &foreign_fresh, &unrelated] {
            let _ = fs::remove_file(path);
            fs::write(path, b"x").unwrap();
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(i64::MAX, |duration| {
                i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
            });
        // 传输时限内的新文件（含并行实例在途载荷）一律保留。
        sweep_stale_payloads(now, PAYLOAD_STALE_AFTER_SECS);
        assert!(
            own.exists() && foreign.exists() && foreign_fresh.exists() && unrelated.exists(),
            "时限内文件不得被清理"
        );
        // 时钟推进超过时限：过期遗留清理；本进程文件始终跳过。
        let future = now
            .saturating_add(PAYLOAD_STALE_AFTER_SECS)
            .saturating_add(60);
        sweep_stale_payloads(future, PAYLOAD_STALE_AFTER_SECS);
        assert!(own.exists(), "本进程文件不得被清理");
        assert!(!foreign.exists(), "超时限遗留应被清理");
        assert!(!foreign_fresh.exists(), "同批过期遗留一并清理");
        assert!(unrelated.exists(), "非本应用命名一律不动");
        for path in [&own, &unrelated] {
            let _ = fs::remove_file(path);
        }
    }
}
