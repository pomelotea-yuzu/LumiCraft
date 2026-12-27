//! V3-27 · 完整备份恢复的载荷落地：原片与受管素材的无覆盖发布。

use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

/// 包内载荷路径前缀。
pub const PAYLOAD_PREFIX: &str = "payload/";

/// 从包内相对落点解析依赖类别（`payload/<kind>-<prefix>-<ordinal>`）。
#[must_use]
pub fn payload_kind(rel_path: &str) -> Option<&str> {
    let rest = rel_path.strip_prefix(PAYLOAD_PREFIX)?;
    let kind = rest.split('-').next()?;
    matches!(
        kind,
        "original"
            | "lut"
            | "composition_asset"
            | "version_snapshot"
            | "glyph"
            | "font"
            | "model"
            | "generative_object"
    )
    .then_some(kind)
}

/// 将旧记录中的相对位置解析到目标数据根下；绝对路径与越界一概拒绝。
#[must_use]
pub fn safe_relative_target(data_root: &Path, hint: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let text = std::ffi::OsStr::from_bytes(hint);
    let rel = Path::new(text);
    if rel.as_os_str().is_empty() || rel.is_absolute() {
        return None;
    }
    if rel
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return None;
    }
    Some(data_root.join(rel))
}

/// 路径的原生字节（与档库 BLOB 一致的 Unix 表示）。
#[must_use]
pub fn native_path_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

/// 在目标目录下为文件名避开既有同名：`name` 存在时依次尝试 `stem-1.ext` 等。
#[must_use]
pub fn conflict_free_name(dir: &Path, file_name: &str) -> String {
    if !dir.join(file_name).exists() {
        return file_name.to_string();
    }
    let (stem, ext) = match file_name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (file_name.to_string(), String::new()),
    };
    for n in 1..10_000_u32 {
        let candidate = format!("{stem}-{n}{ext}");
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    file_name.to_string()
}

/// 计算文件的 SHA-256（小写十六进制）。
#[must_use]
pub fn file_sha256(path: &Path) -> Option<String> {
    crate::backup::file_sha256(path)
        .ok()
        .map(|s| s.to_ascii_lowercase())
}

/// 无覆盖发布：把已验暂存文件写到目标位置并回读摘要核对。
///
/// 目标已存在且摘要相同时返回 `Ok(false)`（复用，不记为本次发布）；内容不同则拒绝。
/// 成功发布返回 `Ok(true)`。
///
/// # Errors
/// 目标被不同内容占用、目录不可写、写盘或摘要核对失败。
pub fn publish_file_no_overwrite(
    staged: &Path,
    target: &Path,
    expected_sha: &str,
) -> Result<bool, &'static str> {
    let expected = expected_sha.to_ascii_lowercase();
    if target.exists() {
        return if file_sha256(target).as_deref() == Some(expected.as_str()) {
            Ok(false)
        } else {
            Err("bundle.target_conflict")
        };
    }
    let parent = target.parent().ok_or("bundle.target_parent")?;
    std::fs::create_dir_all(parent).map_err(|_| "bundle.target_dir")?;
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("payload");
    let tmp = parent.join(format!(".{file_name}.restore-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    {
        let mut out = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| "bundle.publish_io")?;
        let mut input = std::fs::File::open(staged).map_err(|_| "bundle.publish_staged")?;
        std::io::copy(&mut input, &mut out).map_err(|_| "bundle.publish_io")?;
        out.sync_all().map_err(|_| "bundle.publish_io")?;
    }
    if file_sha256(&tmp).as_deref() != Some(expected.as_str()) {
        let _ = std::fs::remove_file(&tmp);
        return Err("bundle.publish_digest");
    }
    match std::fs::hard_link(&tmp, target) {
        Ok(()) => {
            let _ = std::fs::remove_file(&tmp);
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&tmp);
            return if file_sha256(target).as_deref() == Some(expected.as_str()) {
                Ok(false)
            } else {
                Err("bundle.target_conflict")
            };
        }
        Err(_) => {
            let mut out = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = std::fs::remove_file(&tmp);
                    return if file_sha256(target).as_deref() == Some(expected.as_str()) {
                        Ok(false)
                    } else {
                        Err("bundle.target_conflict")
                    };
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&tmp);
                    return Err("bundle.publish_io");
                }
            };
            let mut input = std::fs::File::open(staged).map_err(|_| "bundle.publish_staged")?;
            let copied = std::io::copy(&mut input, &mut out)
                .and_then(|_| out.flush())
                .and_then(|()| out.sync_all());
            drop(out);
            let _ = std::fs::remove_file(&tmp);
            if copied.is_err() {
                let _ = std::fs::remove_file(target);
                return Err("bundle.publish_io");
            }
        }
    }
    if file_sha256(target).as_deref() != Some(expected.as_str()) {
        let _ = std::fs::remove_file(target);
        return Err("bundle.publish_verify");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v327-apply-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn payload_kind_recognizes_known_prefixes() {
        assert_eq!(payload_kind("payload/original-abc-0001"), Some("original"));
        assert_eq!(payload_kind("payload/lut-abc-0002"), Some("lut"));
        assert_eq!(
            payload_kind("payload/composition_asset-abc-0003"),
            Some("composition_asset")
        );
        assert_eq!(payload_kind("payload/unknown-abc-0004"), None);
        assert_eq!(payload_kind("snapshot.sqlite3"), None);
    }

    #[test]
    fn safe_relative_target_rejects_escape() {
        let root = Path::new("/data");
        assert_eq!(
            safe_relative_target(root, b"local-luts/a/v1.lut"),
            Some(root.join("local-luts/a/v1.lut"))
        );
        assert_eq!(safe_relative_target(root, b"/etc/passwd"), None);
        assert_eq!(safe_relative_target(root, b"../escape"), None);
        assert_eq!(safe_relative_target(root, b""), None);
    }

    #[test]
    fn publish_no_overwrite_reuses_identical_and_rejects_conflict() {
        let dir = temp("publish");
        let staged = dir.join("staged.bin");
        std::fs::write(&staged, b"content").unwrap();
        let sha = file_sha256(&staged).unwrap();
        let target = dir.join("out.bin");
        assert_eq!(publish_file_no_overwrite(&staged, &target, &sha), Ok(true));
        assert_eq!(std::fs::read(&target).unwrap(), b"content");
        // 同摘要已存在 → 复用，不覆盖。
        std::fs::write(&staged, b"content").unwrap();
        assert_eq!(publish_file_no_overwrite(&staged, &target, &sha), Ok(false));
        // 目标被不同内容占用 → 拒绝且不覆盖。
        std::fs::write(&target, b"other").unwrap();
        assert_eq!(
            publish_file_no_overwrite(&staged, &target, &sha),
            Err("bundle.target_conflict")
        );
        assert_eq!(std::fs::read(&target).unwrap(), b"other");
        std::fs::remove_dir_all(&dir).ok();
    }
}
