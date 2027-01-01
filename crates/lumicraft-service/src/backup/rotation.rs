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
    /// V4-03：`bundle` 为带受管资源的目录包，`legacy` 为旧 `.lcbackup` 封装。
    pub kind: String,
    /// 副本的实际路径（供选中后走对应预检）。
    pub path: String,
}

fn bundle_entry(path: &Path, file_name: &str) -> Option<RotationEntry> {
    let text = std::fs::read_to_string(path.join(super::bundle::package::MANIFEST_FILE)).ok()?;
    let manifest = super::bundle::package::BundleManifest::from_json(&text).ok()?;
    let size_bytes = manifest
        .payload
        .iter()
        .map(|p| p.bytes)
        .sum::<u64>()
        .saturating_add(manifest.snapshot_bytes);
    Some(RotationEntry {
        file_name: file_name.to_string(),
        created_at: manifest.created_at,
        db_version: manifest.db_version,
        size_bytes,
        kind: "bundle".to_string(),
        path: path.to_string_lossy().to_string(),
    })
}

fn legacy_entry(path: &Path, file_name: &str) -> Option<RotationEntry> {
    let header = format::peek_header(path)?;
    Some(RotationEntry {
        file_name: file_name.to_string(),
        created_at: header.created_at,
        db_version: header.db_version,
        size_bytes: std::fs::metadata(path).ok()?.len(),
        kind: "legacy".to_string(),
        path: path.to_string_lossy().to_string(),
    })
}

/// V4-03：最近一次自动副本尝试失败的可读原因与稳定码。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AutoBackupFailure {
    pub at: i64,
    pub stage: String,
    pub code: String,
    pub message: String,
}

/// V4-03：日常自动副本入口展示的状态；最近成功与最近尝试分开。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AutoBackupStatus {
    pub last_success: Option<RotationEntry>,
    pub last_failure: Option<AutoBackupFailure>,
    pub busy: bool,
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
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with(FILE_PREFIX) {
            continue;
        }
        // V4-03：新目录包只读已发布清单；旧封装只读头部小段，选择恢复时才完整核验。
        let item = if path.is_dir() {
            bundle_entry(&path, name)
        } else if name.ends_with(".lcbackup") {
            legacy_entry(&path, name)
        } else {
            None
        };
        if let Some(item) = item {
            out.push(item);
        }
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
        kind: "legacy".to_string(),
        path: dest.to_string_lossy().to_string(),
    };
    rotate(dir)?;
    Ok(Some(entry))
}

/// 保留最近 [`KEEP_LATEST`] 份可验证的自动副本，删除多余的旧副本与已损坏的目录包。
/// 只动本模块前缀的文件；目录包按完整核验结果计数，损坏副本不得挤掉现有可验证副本。
///
/// # Errors
///
/// 目录不可读时返回 [`BackupError::Io`]。
pub fn rotate(dir: &Path) -> Result<(), BackupError> {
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
        if !name.starts_with(FILE_PREFIX) {
            continue;
        }
        // 用已发布清单或封装头里的创建时间排序，而非文件 mtime（拷贝／同步会改写 mtime）。
        if path.is_dir() {
            // V4-03/FIX10：目录包以完整核验为准（清单、快照、偏好与全部载荷）；
            // 核验失败的自动副本直接清理，不参与保留也不参与淘汰排序。
            match super::bundle::package::verify_bundle_dir(&path) {
                Ok(manifest) => files.push((path, manifest.created_at, name)),
                Err(_) => {
                    let _ = std::fs::remove_dir_all(&path);
                }
            }
            continue;
        }
        if path.is_file()
            && name.ends_with(".lcbackup")
            && let Some(header) = format::peek_header(&path)
        {
            files.push((path, header.created_at, name));
        }
    }
    files.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)));
    for (path, _, _) in files.into_iter().skip(KEEP_LATEST) {
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(path);
        } else {
            let _ = std::fs::remove_file(path);
        }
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

    fn bundle_fixture(path: &Path, created_at: i64, damaged: bool) {
        std::fs::create_dir_all(path.join("payload")).unwrap();
        let snapshot = format!("snapshot-{created_at}").into_bytes();
        let payload = format!("payload-{created_at}").into_bytes();
        std::fs::write(path.join("snapshot.sqlite3"), &snapshot).unwrap();
        std::fs::write(path.join("payload/original-x"), &payload).unwrap();
        let manifest = super::super::bundle::package::BundleManifest {
            format: super::super::bundle::package::BUNDLE_FORMAT_VERSION,
            created_at,
            snapshot_digest: super::super::file_sha256_from_bytes(&snapshot),
            snapshot_bytes: snapshot.len() as u64,
            db_version: crate::archive::ARCHIVE_USER_VERSION as u32,
            payload: vec![super::super::bundle::package::PayloadEntry {
                path: "payload/original-x".into(),
                bytes: payload.len() as u64,
                sha256: super::super::file_sha256_from_bytes(&payload),
            }],
            external: vec![],
            missing: vec![],
            has_preferences: false,
            preferences_bytes: 0,
            preferences_digest: String::new(),
        };
        std::fs::write(path.join("manifest.json"), manifest.to_json().unwrap()).unwrap();
        if damaged {
            std::fs::remove_file(path.join("payload/original-x")).unwrap();
        }
    }

    #[test]
    fn rotate_drops_damaged_bundles_and_keeps_latest_verified() {
        let root = std::env::temp_dir().join(format!("rot-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = auto_backup_dir(&root);
        std::fs::create_dir_all(&dir).unwrap();
        for day in 1..=8 {
            bundle_fixture(&dir.join(format!("auto-{day}000")), day * 1_000, false);
        }
        // 最新但载荷缺失的自动目录包不得挤掉现有可验证副本。
        bundle_fixture(&dir.join("auto-9000"), 9_000, true);
        rotate(&dir).unwrap();
        assert!(!dir.join("auto-9000").exists(), "损坏的自动目录包应被清理");
        assert!(
            !dir.join("auto-1000").exists(),
            "最旧可验证副本超出份数被淘汰"
        );
        for day in 2..=8 {
            assert!(
                dir.join(format!("auto-{day}000")).exists(),
                "可验证副本 day {day} 应保留"
            );
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
