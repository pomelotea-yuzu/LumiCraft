//! 下载已登记的 Core ML 包，逐文件验收后安装到本机版本目录。

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use crate::error::ServiceError;
use crate::local_models::{ResourceManifest, validate_download_source, verify_downloaded_files};

type CompileHook<'a> = dyn Fn(&Path) -> Result<(), ServiceError> + 'a;
pub(crate) const SKY_PACKAGE: &str = "SkySegSmall.mlpackage";
pub(crate) const SKY_COMPILED: &str = "SkySegSmall.mlmodelc";
pub(crate) const VERIFIED: &str = "verified";

pub trait ModelFetcher: Send {
    /// # Errors
    /// 会在取消、文件不可读或网络失败时返回错误。
    fn fetch(
        &mut self,
        base_url: &str,
        manifest: &ResourceManifest,
        still_current: &dyn Fn() -> bool,
    ) -> Result<BTreeMap<String, Vec<u8>>, ServiceError>;
}

pub struct CurlFetcher;

impl ModelFetcher for CurlFetcher {
    fn fetch(
        &mut self,
        base_url: &str,
        manifest: &ResourceManifest,
        still_current: &dyn Fn() -> bool,
    ) -> Result<BTreeMap<String, Vec<u8>>, ServiceError> {
        let temp = TempDir::new(&std::env::temp_dir())?;
        let target = temp.0.join("download");
        manifest
            .files
            .iter()
            .map(|spec| {
                // base_url 已包含发布修订，应用版本只用于本机生效记录。
                let url = format!("{}/{}", base_url.trim_end_matches('/'), spec.relative_path);
                fetch_file(&url, &target, spec.size, still_current)?;
                let bytes = read_bounded(&target, spec.size)?;
                Ok((spec.relative_path.clone(), bytes))
            })
            .collect()
    }
}

pub(crate) struct LocalPackageFetcher(pub PathBuf);

impl ModelFetcher for LocalPackageFetcher {
    fn fetch(
        &mut self,
        _base_url: &str,
        manifest: &ResourceManifest,
        still_current: &dyn Fn() -> bool,
    ) -> Result<BTreeMap<String, Vec<u8>>, ServiceError> {
        let mut root = self
            .0
            .canonicalize()
            .map_err(|_| ServiceError::Fault("model.import.package"))?;
        if root.join(SKY_PACKAGE).is_dir() {
            root = root
                .join(SKY_PACKAGE)
                .canonicalize()
                .map_err(|_| ServiceError::Fault("model.import.package"))?;
        }
        manifest
            .files
            .iter()
            .map(|spec| {
                check_current(still_current)?;
                let relative = spec
                    .relative_path
                    .strip_prefix("SkySegSmall.mlpackage/")
                    .ok_or(ServiceError::Fault("model.import.package"))?;
                let path = root.join(relative);
                if path.canonicalize().ok().as_ref() != Some(&path) {
                    return Err(ServiceError::Fault("model.import.package"));
                }
                Ok((spec.relative_path.clone(), read_bounded(&path, spec.size)?))
            })
            .collect()
    }
}

fn read_bounded(path: &Path, size: u64) -> Result<Vec<u8>, ServiceError> {
    let meta = fs::symlink_metadata(path).map_err(|_| ServiceError::Fault("model.install.read"))?;
    if !meta.is_file() || meta.len() != size {
        return Err(ServiceError::Fault("model.install.size"));
    }
    let mut data = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(size.saturating_add(1)).read_to_end(&mut data))
        .map_err(|_| ServiceError::Fault("model.install.read"))?;
    Ok(data)
}

fn allowed_url(url: &str) -> bool {
    let Some((host, _path)) = url.strip_prefix("https://").and_then(|u| u.split_once('/')) else {
        return false;
    };
    matches!(
        host,
        "huggingface.co"
            | "cas-bridge.xethub.hf.co"
            | "cdn-lfs.huggingface.co"
            | "cdn-lfs-us-1.hf.co"
            | "cdn-lfs-eu-1.hf.co"
            | "cdn-lfs.hf.co"
    ) && !url.chars().any(char::is_control)
}

fn fetch_file(
    url: &str,
    target: &Path,
    max_bytes: u64,
    still_current: &dyn Fn() -> bool,
) -> Result<(), ServiceError> {
    let mut url = url.to_string();
    let reply = target.with_extension("status");
    for _ in 0..6 {
        check_current(still_current)?;
        if !allowed_url(&url) {
            return Err(ServiceError::Fault("model.download.host"));
        }
        let response =
            fs::File::create(&reply).map_err(|_| ServiceError::Fault("model.download.write"))?;
        let mut child = Command::new("/usr/bin/curl")
            .args([
                "--disable",
                "--fail",
                "--silent",
                "--show-error",
                "--proto",
                "=https",
                "--connect-timeout",
                "15",
                "--speed-limit",
                "1",
                "--speed-time",
                "30",
                "--max-filesize",
            ])
            .arg(max_bytes.to_string())
            .args(["--write-out", "%{http_code}\n%{redirect_url}", "--output"])
            .arg(target)
            .arg(&url)
            .stdout(Stdio::from(response))
            .spawn()
            .map_err(|_| ServiceError::Fault("model.download.spawn"))?;
        loop {
            if !still_current() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ServiceError::Cancelled("model.download"));
            }
            match child.try_wait() {
                Ok(Some(status)) if status.success() => break,
                Ok(Some(_)) => return Err(ServiceError::Fault("model.download.http")),
                Ok(None) => std::thread::sleep(Duration::from_millis(75)),
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ServiceError::Fault("model.download.http"));
                }
            }
        }
        let status =
            fs::read_to_string(&reply).map_err(|_| ServiceError::Fault("model.download.http"))?;
        let (code, redirect) = status
            .split_once('\n')
            .ok_or(ServiceError::Fault("model.download.http"))?;
        match code {
            "200" => return Ok(()),
            "301" | "302" | "303" | "307" | "308" => url = redirect.to_string(),
            _ => return Err(ServiceError::Fault("model.download.http")),
        }
    }
    Err(ServiceError::Fault("model.download.redirect"))
}

pub(crate) fn check_current(current: &dyn Fn() -> bool) -> Result<(), ServiceError> {
    if current() {
        Ok(())
    } else {
        Err(ServiceError::Cancelled("model.prepare"))
    }
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(parent: &Path) -> Result<Self, ServiceError> {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let tag = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(
            ".lumicraft-model-{}-{now}-{tag}",
            std::process::id()
        ));
        fs::create_dir(&path).map_err(|_| ServiceError::Fault("model.install.mkdir"))?;
        Ok(Self(path))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// # Errors
/// 拒绝非登记文件、长度或摘要错误，以及取消和读取失败。
pub fn download_and_verify<F: ModelFetcher>(
    fetcher: &mut F,
    base_url: &str,
    manifest: &ResourceManifest,
    still_current: &dyn Fn() -> bool,
) -> Result<(BTreeMap<String, Vec<u8>>, u64), ServiceError> {
    validate_download_source(manifest, base_url)?;
    check_current(still_current)?;
    let files = fetcher.fetch(base_url, manifest, still_current)?;
    check_current(still_current)?;
    let total = verify_downloaded_files(manifest, &files)?;
    Ok((files, total))
}

pub(crate) fn versions_dir(root: &Path, manifest: &ResourceManifest) -> PathBuf {
    root.join("models").join(&manifest.resource_id)
}

/// # Errors
/// 暂存、编译或发布失败时保留上次成功的版本。
pub fn install_verified(
    root: &Path,
    manifest: &ResourceManifest,
    files: &BTreeMap<String, Vec<u8>>,
    compile: Option<&CompileHook<'_>>,
) -> Result<PathBuf, ServiceError> {
    manifest.validate()?;
    verify_downloaded_files(manifest, files)?;
    let versions = versions_dir(root, manifest);
    fs::create_dir_all(&versions).map_err(|_| ServiceError::Fault("model.install.mkdir"))?;
    let stage = TempDir::new(&versions)?;
    for (rel, bytes) in files {
        let dest = stage.0.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|_| ServiceError::Fault("model.install.mkdir"))?;
        }
        fs::write(&dest, bytes).map_err(|_| ServiceError::Fault("model.install.write"))?;
    }
    if let Some(hook) = compile {
        hook(&stage.0)?;
    }
    let final_dir = versions.join(&manifest.version);
    if final_dir.join(VERIFIED).is_file() && compile.is_none() {
        return Ok(final_dir);
    }
    // 暂存目录与安装目录同卷。核验记录与编译产物一同发布。
    let marker = stage.0.join(VERIFIED);
    fs::File::create(&marker)
        .and_then(|mut f| {
            f.write_all(manifest.version.as_bytes())?;
            f.sync_all()
        })
        .map_err(|_| ServiceError::Fault("model.install.marker"))?;
    // 不覆盖就绪版本。损坏版本由用户明确移除后重试。
    fs::rename(&stage.0, &final_dir).map_err(|_| ServiceError::Fault("model.install.publish"))?;
    Ok(final_dir)
}

pub(crate) fn write_active(versions: &Path, version: &str) -> Result<(), ServiceError> {
    let stage = TempDir::new(versions)?;
    let record = stage.0.join("active");
    fs::File::create(&record)
        .and_then(|mut f| {
            f.write_all(version.as_bytes())?;
            f.sync_all()
        })
        .and_then(|()| fs::rename(record, versions.join("active")))
        .map_err(|_| ServiceError::Fault("model.install.activate"))
}

/// # Errors
/// 目录回收失败时报告错误，保留可重试入口。
pub fn remove_installed(
    root: &Path,
    resource_id: &str,
    version: &str,
) -> Result<bool, ServiceError> {
    if !crate::local_models::safe_segment(resource_id)
        || !crate::local_models::safe_segment(version)
    {
        return Err(ServiceError::Fault("model.remove.version"));
    }
    let path = root.join("models").join(resource_id).join(version);
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(true),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err(ServiceError::Fault("model.remove.dir")),
    }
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
            root.join("models/sky-seg-small/v1/verified").exists(),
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
