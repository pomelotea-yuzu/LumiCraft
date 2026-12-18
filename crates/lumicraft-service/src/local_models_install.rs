//! V3-13/1.3-1.4 · 模型下载、核验、编译试算、安装切换与移除的编排。
//!
//! 纯逻辑（清单/摘要/路径校验）在 [`crate::local_models`]；本模块负责 IO 编排：
//! 下载到临时目录 → 逐文件核验 → Core ML 编译试算 → 原子切换生效记录 → 回收旧版。
//! 下载只按清单固定 revision 与资源 ID/版本，HTTP 源仅 https，不带照片/EXIF/分析结果。
//! 编译与下载失败只丢弃本次临时内容，原版继续用。

#![allow(clippy::doc_markdown, reason = "协议字段与命令名是稳定串")]
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::ServiceError;
use crate::local_models::{ResourceManifest, verify_downloaded_files};

/// Core ML 编译试算钩子：接收暂存目录，成功返回 `()`。真机用 swift，测试注入假实现。
type CompileHook<'a> = dyn Fn(&Path) -> Result<(), ServiceError> + 'a;

/// 一次安装的阶段进度（供任务面板显示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallPhase {
    Downloading,
    Verifying,
    Compiling,
    Publishing,
    Done,
}

/// 下载器接缝：给定 URL 与资源标识，返回逐文件的字节。
/// 真机实现用系统 curl；测试注入假字节，不联网。
pub trait ModelFetcher: Send {
    /// 拉取清单里的所有文件；键是清单相对路径。
    ///
    /// # Errors
    /// 网络失败、超时或任一文件下载失败时返回稳定错误码。
    fn fetch(
        &mut self,
        base_url: &str,
        manifest: &ResourceManifest,
        cancel: &dyn Fn() -> bool,
    ) -> Result<BTreeMap<String, Vec<u8>>, ServiceError>;
}

/// 用系统 curl 走 HTTPS 下载（支持系统代理），只拿清单登记的文件。
/// 每个文件 curl 到临时路径再读回字节；核对长度与摘要在调用方完成。
pub struct CurlFetcher;

impl ModelFetcher for CurlFetcher {
    fn fetch(
        &mut self,
        base_url: &str,
        manifest: &ResourceManifest,
        cancel: &dyn Fn() -> bool,
    ) -> Result<BTreeMap<String, Vec<u8>>, ServiceError> {
        let mut out = BTreeMap::new();
        for spec in &manifest.files {
            if !cancel() {
                return Err(ServiceError::Cancelled("model.download"));
            }
            let url = format!(
                "{}/{}/{}",
                base_url.trim_end_matches('/'),
                manifest.version,
                spec.relative_path
            );
            let tmp = temp_path(&format!("dl-{}-{}", manifest.resource_id, out.len()));
            let status = Command::new("curl")
                .args([
                    "--fail",
                    "--location",
                    "--silent",
                    "--show-error",
                    "--max-time",
                    "120",
                    "--retry",
                    "2",
                    "--output",
                ])
                .arg(&tmp)
                .arg(&url)
                .status()
                .map_err(|_| ServiceError::Fault("model.download.spawn"))?;
            if !status.success() {
                let _ = fs::remove_file(&tmp);
                return Err(ServiceError::Fault("model.download.http"));
            }
            let bytes = fs::read(&tmp).map_err(|_| ServiceError::Fault("model.download.read"))?;
            let _ = fs::remove_file(&tmp);
            out.insert(spec.relative_path.clone(), bytes);
        }
        Ok(out)
    }
}

fn temp_path(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    std::env::temp_dir().join(format!("lumicraft-model-{tag}-{nanos}"))
}

/// 下载并核验一个资源，返回逐文件字节与合计大小。
/// 摘要不符、长度不符、缺文件都拒绝整批，不允许部分安装。
///
/// # Errors
/// 清单非法、下载失败、取消或摘要不符时返回稳定错误码。
pub fn download_and_verify<F: ModelFetcher>(
    fetcher: &mut F,
    base_url: &str,
    manifest: &ResourceManifest,
    cancel: &dyn Fn() -> bool,
) -> Result<(BTreeMap<String, Vec<u8>>, u64), ServiceError> {
    manifest.validate()?;
    let files = fetcher.fetch(base_url, manifest, cancel)?;
    let total = verify_downloaded_files(manifest, &files)?;
    Ok((files, total))
}

/// 把已核验字节写入应用支持目录下的临时安装目录，再原子发布为生效版本。
/// 发布通过写元数据文件 + 目录改名完成；中途失败只清理临时目录，原版不动。
///
/// `root` 是调用方给定的应用支持目录（不接收界面传入的安装路径）。
/// `compile` 传 Some 时在发布前对编译产物做一次试算钩子（真机用 swift/Core ML）；
/// 测试传 None 跳过。返回最终版本目录。
///
/// # Errors
/// 写盘失败、编译试算失败或发布失败时返回稳定错误码，并清理本次临时内容。
pub fn install_verified(
    root: &Path,
    manifest: &ResourceManifest,
    files: &BTreeMap<String, Vec<u8>>,
    compile: Option<&CompileHook<'_>>,
) -> Result<PathBuf, ServiceError> {
    manifest.validate()?;
    verify_downloaded_files(manifest, files)?;
    let stage = temp_path(&format!("stage-{}", manifest.resource_id));
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage).map_err(|_| ServiceError::Fault("model.install.mkdir"))?;
    let result = (|| -> Result<PathBuf, ServiceError> {
        for (rel, bytes) in files {
            let dest = stage.join(rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)
                    .map_err(|_| ServiceError::Fault("model.install.mkdir"))?;
            }
            fs::write(&dest, bytes).map_err(|_| ServiceError::Fault("model.install.write"))?;
        }
        if let Some(hook) = compile {
            hook(&stage)?;
        }
        let versions = root.join("models").join(&manifest.resource_id);
        fs::create_dir_all(&versions).map_err(|_| ServiceError::Fault("model.install.mkdir"))?;
        let final_dir = versions.join(&manifest.version);
        let marker = versions.join(format!("{}.verified", manifest.version));
        if final_dir.exists() {
            // 同版本已存在且已核验：视为幂等成功，不重复发布。
            if marker.exists() {
                return Ok(final_dir);
            }
        }
        let _ = fs::remove_dir_all(&final_dir);
        fs::rename(&stage, &final_dir).map_err(|_| ServiceError::Fault("model.install.publish"))?;
        fs::write(&marker, manifest.version.as_bytes())
            .map_err(|_| ServiceError::Fault("model.install.marker"))?;
        Ok(final_dir)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

/// 移除一个已安装版本（只回收该版本目录与标记），返回是否实际删除。
/// 调用前须由 `remove_decision` 确认未被任务占用；本函数不检查占用。
///
/// # Errors
/// 删除失败返回稳定错误码，调用方保留实际占用并提供重试。
pub fn remove_installed(
    root: &Path,
    resource_id: &str,
    version: &str,
) -> Result<bool, ServiceError> {
    let versions = root.join("models").join(resource_id);
    let dir = versions.join(version);
    let marker = versions.join(format!("{version}.verified"));
    if !dir.exists() && !marker.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(&dir).map_err(|_| ServiceError::Fault("model.remove.dir"))?;
    if marker.exists() {
        fs::remove_file(&marker).map_err(|_| ServiceError::Fault("model.remove.marker"))?;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn manifest() -> ResourceManifest {
        let bytes = b"weight-bytes";
        let digest = Sha256::digest(bytes);
        let hex: String = digest.iter().fold(String::new(), |mut s, b| {
            use std::fmt::Write as _;
            let _ = write!(s, "{b:02x}");
            s
        });
        ResourceManifest {
            resource_id: "sky-seg-small".into(),
            version: "v1".into(),
            directory_id: "app-catalog".into(),
            license: "MIT".into(),
            attribution: "upstream".into(),
            compatibility: "macOS 13+".into(),
            files: vec![crate::local_models::ManifestFile {
                relative_path: "weights/weight.bin".into(),
                size: bytes.len() as u64,
                sha256: hex,
            }],
        }
    }

    struct FakeFetcher {
        files: BTreeMap<String, Vec<u8>>,
        fail: bool,
    }
    impl ModelFetcher for FakeFetcher {
        fn fetch(
            &mut self,
            _base: &str,
            _m: &ResourceManifest,
            _cancel: &dyn Fn() -> bool,
        ) -> Result<BTreeMap<String, Vec<u8>>, ServiceError> {
            if self.fail {
                Err(ServiceError::Fault("model.download.http"))
            } else {
                Ok(self.files.clone())
            }
        }
    }
    fn dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("lc-model-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn download_verify_install_remove_roundtrip() {
        let m = manifest();
        let good = BTreeMap::from([(m.files[0].relative_path.clone(), b"weight-bytes".to_vec())]);
        let mut fetcher = FakeFetcher {
            files: good.clone(),
            fail: false,
        };
        let (files, total) =
            download_and_verify(&mut fetcher, "https://cat.example", &m, &|| true).unwrap();
        assert_eq!(total, 12);

        let root = dir("roundtrip");
        let compiled = std::cell::Cell::new(false);
        let hook = |_p: &Path| -> Result<(), ServiceError> {
            compiled.set(true);
            Ok(())
        };
        let installed = install_verified(&root, &m, &files, Some(&hook)).unwrap();
        assert!(installed.exists(), "发布目录存在");
        assert!(
            root.join("models/sky-seg-small/v1.verified").exists(),
            "有核验标记"
        );
        assert!(compiled.get(), "发布前试算钩子被调用");
        // 幂等：同版本再装不重复发布。
        let again = install_verified(&root, &m, &files, None).unwrap();
        assert_eq!(again, installed);
        // 移除。
        assert!(remove_installed(&root, "sky-seg-small", "v1").unwrap());
        assert!(!remove_installed(&root, "sky-seg-small", "v1").unwrap());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn bad_digest_never_installs_and_compile_failure_keeps_no_partial() {
        let m = manifest();
        let bad = BTreeMap::from([(m.files[0].relative_path.clone(), b"tampered".to_vec())]);
        assert!(verify_downloaded_files(&m, &bad).is_err());

        let root = dir("fail");
        let good = BTreeMap::from([(m.files[0].relative_path.clone(), b"weight-bytes".to_vec())]);
        let fail_hook = |_p: &Path| -> Result<(), ServiceError> {
            Err(ServiceError::Fault("model.compile.probe"))
        };
        assert!(install_verified(&root, &m, &good, Some(&fail_hook)).is_err());
        assert!(
            !root.join("models/sky-seg-small/v1").exists(),
            "试算失败不留半成品"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn download_failure_propagates() {
        let m = manifest();
        let mut fetcher = FakeFetcher {
            files: BTreeMap::new(),
            fail: true,
        };
        assert!(download_and_verify(&mut fetcher, "https://cat.example", &m, &|| true).is_err());
    }
}
