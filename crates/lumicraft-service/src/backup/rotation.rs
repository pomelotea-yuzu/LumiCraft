//! V3-02 · 自动轮换的本机近期备份。
//!
//! 只管理应用数据根下独立的 `auto-backups/` 目录：每天首次成功生成一份整库 `.lcbackup`，
//! 回读校验后发布，保留最近七份。手动备份、升级前副本与未决切库文件都不在此目录，
//! 不受轮换影响。快照沿用 `Archive::consistent_snapshot_into`，封装沿用 `format`。

use std::path::{Path, PathBuf};

use super::{BackupError, flow, format};

/// 自动副本目录名（相对应用数据根）。
pub const AUTO_BACKUP_DIR: &str = "auto-backups";
/// 保留份数：最近七个成功备份日。
pub const KEEP_LATEST: usize = 7;
/// 自动副本文件名前缀，便于按日去重与排序。
const FILE_PREFIX: &str = "auto-";

/// 一份自动副本的展示摘要。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RotationEntry {
    pub file_name: String,
    pub created_at: i64,
    pub db_version: u32,
    pub size_bytes: u64,
}

/// 自动副本目录（应用数据根下）。
#[must_use]
pub fn auto_backup_dir(data_root: &Path) -> PathBuf {
    data_root.join(AUTO_BACKUP_DIR)
}

/// UTC 日期键（YYYYMMDD），用于「每天首次」去重。
fn day_key(created_at: i64) -> i64 {
    created_at.div_euclid(86_400)
}

/// 列出当前自动副本，按创建时间从新到旧。坏文件跳过，不阻断列表。
///
/// # Errors
///
/// 目录无法创建／读取时返回 [`BackupError::Io`]。
pub fn list(data_root: &Path) -> Result<Vec<RotationEntry>, BackupError> {
    let dir = auto_backup_dir(data_root);
    if !dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    let entries = std::fs::read_dir(&dir).map_err(|_| BackupError::Io("rotation_read_dir"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file()
            || path
                .file_name()
                .and_then(|n| n.to_str())
                .is_none_or(|n| !n.starts_with(FILE_PREFIX) || !n.ends_with(".lcbackup"))
        {
            continue;
        }
        // 只读头拿元数据；摘要在 restore 的预检里校验，这里只做展示。
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Some(header) = format::peek_header_bytes(&bytes) else {
            continue;
        };
        out.push(RotationEntry {
            file_name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string(),
            created_at: header.created_at,
            db_version: header.db_version,
            size_bytes: bytes.len() as u64,
        });
    }
    out.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then(b.file_name.cmp(&a.file_name))
    });
    Ok(out)
}

/// 当天是否已有成功的自动副本。
///
/// # Errors
///
/// 目录读取失败时返回错误。
pub fn has_backup_for_day(data_root: &Path, now: i64) -> Result<bool, BackupError> {
    let today = day_key(now);
    Ok(list(data_root)?
        .iter()
        .any(|entry| day_key(entry.created_at) == today))
}

/// 生成一份自动副本并返回其摘要；当天已有成功副本时不重复生成，返回 `None`。
///
/// 快照写入应用管理的 staged 目录，封装后先回读校验再发布；发布成功才轮换旧副本。
/// 旋转只删自动目录内本模块生成的文件，且按时间保留最近 [`KEEP_LATEST`] 份。
///
/// # Errors
///
/// 快照、封装、回读校验或轮换失败时返回 [`BackupError`]。失败不淘汰任何旧副本。
pub fn create_if_due(
    snapshot: &Path,
    data_root: &Path,
    now: i64,
) -> Result<Option<RotationEntry>, BackupError> {
    if has_backup_for_day(data_root, now)? {
        return Ok(None);
    }
    let dir = auto_backup_dir(data_root);
    std::fs::create_dir_all(&dir).map_err(|_| BackupError::Io("rotation_dir"))?;
    let op_id = flow::new_id("auto-");
    let file_name = format!("{FILE_PREFIX}{now}.lcbackup");
    let dest = dir.join(&file_name);
    if dest.exists() {
        // 同秒重复：换一个带序号的文件名，仍不覆盖。
        let file_name = format!("{FILE_PREFIX}{now}-{op_id}.lcbackup");
        let dest = dir.join(&file_name);
        return publish(snapshot, &dir, &dest, &op_id, now, &file_name);
    }
    publish(snapshot, &dir, &dest, &op_id, now, &file_name)
}

fn publish(
    snapshot: &Path,
    dir: &Path,
    dest: &Path,
    op_id: &str,
    now: i64,
    file_name: &str,
) -> Result<Option<RotationEntry>, BackupError> {
    // 自动副本在应用数据内，故 forbidden_root 传 None；调用方保证目标就是专用目录。
    let _digest = format::create(
        snapshot,
        dest,
        now,
        crate::archive::ARCHIVE_USER_VERSION as u32,
        None,
        &format!("{op_id}.stage"),
    )?;
    // 回读校验：封装头、长度与摘要都通过才算成功副本。
    let staged_dir = dir.join("verify-staging");
    let verified = format::open_into_staging(dest, &staged_dir, &format!("{op_id}.verify"))?;
    let _ = std::fs::remove_file(&verified.staged_snapshot);
    let entry = RotationEntry {
        file_name: file_name.to_string(),
        created_at: now,
        db_version: crate::archive::ARCHIVE_USER_VERSION as u32,
        size_bytes: std::fs::metadata(dest)
            .map_err(|_| BackupError::Io("rotation_meta"))?
            .len(),
    };
    rotate(dir)?;
    Ok(Some(entry))
}

/// 保留最近 [`KEEP_LATEST`] 份，删除多余的自动副本。只动本模块前缀的文件。
fn rotate(dir: &Path) -> Result<(), BackupError> {
    let mut files: Vec<(PathBuf, i64, String)> = Vec::new();
    let entries = std::fs::read_dir(dir).map_err(|_| BackupError::Io("rotation_rotate_dir"))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        if !path.is_file() || !name.starts_with(FILE_PREFIX) || !name.ends_with(".lcbackup") {
            continue;
        }
        // 用封装头里的创建时间排序，而非文件 mtime（拷贝／同步会改写 mtime）。
        let created = std::fs::read(&path)
            .ok()
            .and_then(|bytes| format::peek_header_bytes(&bytes))
            .map_or(0, |header| header.created_at);
        files.push((path, created, name));
    }
    files.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
    for (path, _, _) in files.into_iter().skip(KEEP_LATEST) {
        let _ = std::fs::remove_file(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn snapshot(dir: &Path, bytes: &[u8]) -> PathBuf {
        let p = dir.join("snap.sqlite3");
        std::fs::write(&p, bytes).unwrap();
        p
    }

    fn envelope(snapshot: &Path, dest: &Path, created_at: i64) {
        format::create(
            snapshot,
            dest,
            created_at,
            11,
            None,
            &format!("s-{created_at}.stage"),
        )
        .unwrap();
    }

    #[test]
    fn creates_then_dedupes_per_day() {
        let root = std::env::temp_dir().join(format!("rot-day-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let snap = snapshot(&root, b"fake sqlite payload for rotation");

        let first = create_if_due(&snap, &root, 1_700_000_000).unwrap().unwrap();
        assert!(first.file_name.starts_with(FILE_PREFIX));
        // 同一天再次调用不生成新副本。
        assert!(
            create_if_due(&snap, &root, 1_700_001_000)
                .unwrap()
                .is_none()
        );
        // 另一天生成新副本。
        let second = create_if_due(&snap, &root, 1_700_100_000).unwrap().unwrap();
        assert_ne!(first.file_name, second.file_name);
        assert_eq!(list(&root).unwrap().len(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn keeps_latest_seven_only() {
        let root = std::env::temp_dir().join(format!("rot-seven-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = auto_backup_dir(&root);
        std::fs::create_dir_all(&dir).unwrap();
        let snap = snapshot(&root, b"x");
        for day in 0..12 {
            envelope(
                &snap,
                &dir.join(format!("auto-{day}.lcbackup")),
                day * 86_400,
            );
        }
        rotate(&dir).unwrap();
        let remaining = list(&root).unwrap();
        assert_eq!(remaining.len(), KEEP_LATEST);
        // 最近七天保留（day 5..11）。
        assert!(remaining.iter().all(|e| e.created_at >= 5 * 86_400));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn manual_and_upgrade_files_are_not_rotated() {
        let root = std::env::temp_dir().join(format!("rot-manual-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = auto_backup_dir(&root);
        std::fs::create_dir_all(&dir).unwrap();
        let snap = snapshot(&root, b"x");
        for day in 0..10 {
            envelope(
                &snap,
                &dir.join(format!("auto-{day}.lcbackup")),
                day * 86_400,
            );
        }
        let manual = dir.join("manual-keep.lcbackup");
        envelope(&snap, &manual, 0);
        rotate(&dir).unwrap();
        assert!(manual.exists(), "手动命名的副本不得被轮换删除");
        std::fs::remove_dir_all(root).unwrap();
    }
}
