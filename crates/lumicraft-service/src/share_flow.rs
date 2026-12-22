//! V3-26/3.2-3.3 · 分享包的文件级发布与预检闭环。
//!
//! 把 [`share_package`] 的派生结果写成目录包（`share.json` + `resources/`），
//! 并从包里读回派生结果供 [`share_import`] 预检。预览、清单、载荷都绑定同一派生结果：
//! 写出时把派生 JSON 原样落盘，预检时从同一份 JSON 读回，不重算、不重读来源。
//!
//! 资源本体按派生项的 `package_path` 复制到包内；缺失的载荷不阻断，标为仅引用。
//! 字体等环境依赖只写入派生 JSON 的 `dependencies`，不落文件。

use std::fs::{File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};

use crate::backup::bundle::BundleError;
use crate::share_package::ShareDerivation;

/// 分享清单文件名。
pub const SHARE_MANIFEST_FILE: &str = "share.json";

/// 发布分享包：把派生结果与其载荷写到用户选择的目录（尚不存在）。
///
/// `payloads` 是 (派生项 `package_path`, 源文件) 列表；只有派生结果里 `carry_payload` 的项
/// 才会被复制。目录以 `create_dir` 无覆盖发布，清单最后写。
///
/// # Errors
///
/// 目标已存在、载荷路径越界或写出失败。
pub fn publish(
    dest: &Path,
    derivation: &ShareDerivation,
    payloads: &[(String, PathBuf)],
) -> Result<PathBuf, BundleError> {
    if dest.exists() {
        return Err(BundleError::Target("share_exists"));
    }
    let parent = dest
        .parent()
        .ok_or(BundleError::Target("share_no_parent"))?;
    if !parent.exists() {
        return Err(BundleError::Target("share_no_parent"));
    }
    // create_dir 占位，防并发覆盖。
    std::fs::create_dir(dest).map_err(|_| BundleError::Target("share_create"))?;
    let result = write_into(dest, derivation, payloads);
    if result.is_err() {
        let _ = std::fs::remove_dir_all(dest);
    }
    result?;
    Ok(dest.to_path_buf())
}

fn write_into(
    dest: &Path,
    derivation: &ShareDerivation,
    payloads: &[(String, PathBuf)],
) -> Result<(), BundleError> {
    for (package_path, source) in payloads {
        let rel = Path::new(package_path);
        if rel.is_absolute() || rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return Err(BundleError::Scan("share_payload_path"));
        }
        let target = dest.join(rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|_| BundleError::Scan("share_payload_dir"))?;
        }
        copy_file(source, &target)?;
    }
    // 清单最后落盘：只有载荷都写好才成为有效分享包。
    let text = derivation.to_json()?;
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest.join(SHARE_MANIFEST_FILE))
        .map_err(|_| BundleError::Scan("share_manifest_create"))?;
    file.write_all(text.as_bytes())
        .map_err(|_| BundleError::Scan("share_manifest_write"))?;
    file.sync_all()
        .map_err(|_| BundleError::Scan("share_manifest_sync"))?;
    Ok(())
}

fn copy_file(source: &Path, dest: &Path) -> Result<(), BundleError> {
    let mut input = File::open(source).map_err(|_| BundleError::Scan("share_payload_open"))?;
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|_| BundleError::Scan("share_payload_create"))?;
    io::copy(&mut input, &mut out).map_err(|_| BundleError::Scan("share_payload_copy"))?;
    out.sync_all()
        .map_err(|_| BundleError::Scan("share_payload_sync"))?;
    Ok(())
}

/// 从分享包读回派生结果，供预检使用。只读清单，不重算。
///
/// # Errors
///
/// 不是分享包、清单损坏或版本不符。
pub fn read_manifest(dir: &Path) -> Result<ShareDerivation, BundleError> {
    if !dir.is_dir() {
        return Err(BundleError::Incompatible("share_not_dir"));
    }
    let text = std::fs::read_to_string(dir.join(SHARE_MANIFEST_FILE))
        .map_err(|_| BundleError::Incompatible("share_manifest_unreadable"))?;
    ShareDerivation::from_json(&text)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::resource_library::ResourceCategory;
    use crate::share_package::ShareItem;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-shareflow-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn derivation() -> ShareDerivation {
        ShareDerivation {
            format: 1,
            items: vec![ShareItem {
                id: "p1".to_string(),
                category: ResourceCategory::Preset,
                content_id: "cid-p".to_string(),
                derived_content_id: "cid-p".to_string(),
                carry_payload: true,
                package_path: "resources/preset-p1".to_string(),
            }],
            dependencies: vec![],
            preview_key: "share-a".to_string(),
        }
    }

    #[test]
    fn publish_and_read_back_manifest() {
        let dir = temp("round");
        let payload = dir.join("source-preset");
        std::fs::write(&payload, b"preset-bytes").unwrap();
        let dest = dir.join("share-pack");
        let d = derivation();
        publish(
            &dest,
            &d,
            &[("resources/preset-p1".to_string(), payload.clone())],
        )
        .unwrap();
        assert!(dest.join("resources/preset-p1").exists());
        let read = read_manifest(&dest).unwrap();
        assert_eq!(read, d);
    }

    #[test]
    fn publish_rejects_existing_target() {
        let dir = temp("exists");
        std::fs::create_dir(dir.join("pack")).unwrap();
        let result = publish(&dir.join("pack"), &derivation(), &[]);
        assert!(matches!(result, Err(BundleError::Target("share_exists"))));
    }

    #[test]
    fn publish_rejects_traversal_payload_path() {
        let dir = temp("traversal");
        let result = publish(
            &dir.join("pack"),
            &derivation(),
            &[("../escape".to_string(), dir.join("x"))],
        );
        assert!(matches!(
            result,
            Err(BundleError::Scan("share_payload_path"))
        ));
    }

    #[test]
    fn read_non_bundle_is_incompatible() {
        let dir = temp("notbundle");
        assert!(matches!(
            read_manifest(&dir),
            Err(BundleError::Incompatible("share_manifest_unreadable"))
        ));
    }
}
