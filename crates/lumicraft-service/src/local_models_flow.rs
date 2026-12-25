//! 本机模型目录、安装任务和工具使用同一个资源解析结果。

use std::path::{Path, PathBuf};
use std::sync::{Arc, MutexGuard};

use crate::culling::eyes::VisionEyeProvider;
use crate::error::ServiceError;
use crate::local_models::{CapabilitySource, Readiness, builtin_catalog, catalog_manifest};
use crate::local_models_install::{
    CurlFetcher, LocalPackageFetcher, ModelFetcher, SKY_COMPILED, SKY_PACKAGE, VERIFIED,
    check_current, download_and_verify, install_verified, remove_installed, versions_dir,
    write_active,
};
use crate::{EditorService, lock};

pub(crate) const SKY_ID: &str = "sky-seg-small";

#[derive(Debug)]
pub(crate) struct SkyResource {
    pub path: Option<PathBuf>,
    pub version: String,
    pub generation: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelTask {
    pub id: u64,
    pub phase: &'static str,
    pub reason: Option<String>,
    pub cancelled: bool,
}

impl ModelTask {
    fn running(&self) -> bool {
        matches!(
            self.phase,
            "queued" | "downloading" | "verifying" | "compiling"
        )
    }
}

#[derive(Debug, Default)]
pub(crate) struct ModelRuntime {
    root: Option<PathBuf>,
    restored: bool,
    current: Option<Arc<SkyResource>>,
    bundled: Option<i32>,
    depth: Option<i32>,
    generation: u64,
    task: Option<ModelTask>,
    task_seq: u64,
}

impl ModelRuntime {
    fn restore(&mut self) {
        if self.restored {
            return;
        }
        self.restored = true;
        let Some(root) = &self.root else { return };
        let Some((manifest, _)) = catalog_manifest(SKY_ID) else {
            return;
        };
        let dir = versions_dir(root, &manifest);
        let Ok(version) = std::fs::read_to_string(dir.join("active")) else {
            return;
        };
        // 旧已核验版可以继续运行，更新失败不会清掉已生效的模型。
        if version.is_empty()
            || version == "."
            || version.contains("..")
            || !version
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            return;
        }
        let installed = dir.join(&version);
        let path = installed.join(SKY_COMPILED);
        if std::fs::read_to_string(installed.join(VERIFIED)).is_ok_and(|v| v == version)
            && sky_probe(Some(&path)) == 0
        {
            self.activate(version, path);
        }
    }

    fn activate(&mut self, version: String, path: PathBuf) {
        self.generation += 1;
        self.current = Some(Arc::new(SkyResource {
            path: Some(path),
            version,
            generation: self.generation,
        }));
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn bump_generation_for_test(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}

impl EditorService {
    pub fn set_model_root(&self, root: PathBuf) {
        if let Ok(mut runtime) = self.model_runtime.lock() {
            runtime.root = Some(root);
            runtime.restored = false;
            runtime.current = None;
        }
    }

    pub(crate) fn lock_models(&self) -> Result<MutexGuard<'_, ModelRuntime>, ServiceError> {
        let mut runtime = lock(&self.model_runtime)?;
        runtime.restore();
        Ok(runtime)
    }

    pub(crate) fn sky_resource(&self) -> Result<Arc<SkyResource>, ServiceError> {
        let mut runtime = self.lock_models()?;
        if let Some(model) = &runtime.current {
            return Ok(Arc::clone(model));
        }
        if *runtime.bundled.get_or_insert_with(|| sky_probe(None)) != 0 {
            return Err(ServiceError::Fault("auto.provider_unavailable"));
        }
        Ok(Arc::new(SkyResource {
            path: None,
            version: "随包版 1".into(),
            generation: runtime.generation,
        }))
    }

    #[must_use]
    pub fn local_model_catalog(&self) -> serde_json::Value {
        let Ok(mut runtime) = self.lock_models() else {
            return serde_json::json!({ "capabilities": [] });
        };
        let bundled = *runtime.bundled.get_or_insert_with(|| sky_probe(None));
        let depth = *runtime.depth.get_or_insert_with(depth_probe);
        let vision = VisionEyeProvider::version();
        let mut items = builtin_catalog(vision.is_some(), bundled == 0);
        if let Some(cap) = items.iter_mut().find(|cap| cap.id == "culling.eye") {
            cap.version = vision;
        }
        let manifest = catalog_manifest(SKY_ID);
        let downloaded = runtime.current.as_ref();
        if let Some(cap) = items.iter_mut().find(|cap| cap.id == "mask.sky") {
            cap.version = None;
            if let Some(active) = downloaded {
                cap.source = CapabilitySource::Downloadable;
                cap.version = Some(active.version.clone());
                cap.readiness = Readiness::Ready;
                cap.reason = None;
                cap.bytes_on_disk = active
                    .path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(directory_bytes);
            } else if bundled == 0 {
                cap.version = Some("随包版 1".into());
                cap.bytes_on_disk = bundled_bytes(SKY_COMPILED);
            } else if bundled != 1 {
                cap.readiness = Readiness::Incompatible;
                cap.reason = Some("model.sky.load");
            }
        }
        items.push(crate::local_models::Capability {
            id: "mask.depth",
            purpose: "深度与景深",
            source: CapabilitySource::Bundled,
            readiness: match depth {
                0 => Readiness::Ready,
                1 => Readiness::Missing,
                _ => Readiness::Incompatible,
            },
            version: (depth == 0).then(crate::depth::CoreMlDepthProvider::version),
            bytes_on_disk: (depth == 0)
                .then(|| bundled_bytes("DepthSmall.mlmodelc"))
                .flatten(),
            reason: match depth {
                0 => None,
                1 => Some("model.depth.bundled_missing"),
                _ => Some("model.depth.load"),
            },
        });
        let download = manifest.map(|(m, _)| {
            let version_matches = downloaded.is_some_and(|d| d.version == m.version);
            let can_prepare = runtime.root.is_some()
                && cfg!(target_os = "macos")
                && !version_matches
                && (downloaded.is_some() || bundled != 0);
            serde_json::json!({
                "resourceId": m.resource_id,
                "version": m.version,
                "source": "Hugging Face · twistlabs/fotometis-sky",
                "license": m.license,
                "downloadBytes": m.files.iter().map(|f| f.size).sum::<u64>(),
                "fallback": bundled == 0,
                "canPrepare": can_prepare,
                "isUpdate": downloaded.is_some() && !version_matches,
                "installedVersion": downloaded.map(|d| &d.version),
            })
        });
        serde_json::json!({ "capabilities": items, "download": download, "task": runtime.task })
    }

    /// # Errors
    /// 资源未登记、存储目录不可用或设备不支持。
    pub fn model_begin(
        &self,
        resource_id: &str,
        version: &str,
    ) -> Result<(ModelTask, bool), ServiceError> {
        let (manifest, _) =
            catalog_manifest(resource_id).ok_or(ServiceError::Fault("model.catalog.unknown"))?;
        if manifest.version != version || !cfg!(target_os = "macos") {
            return Err(ServiceError::Fault("model.catalog.version"));
        }
        let mut runtime = self.lock_models()?;
        if runtime.root.is_none() {
            return Err(ServiceError::Fault("model.install.root"));
        }
        if let Some(task) = &runtime.task
            && task.running()
        {
            return Ok((task.clone(), false));
        }
        runtime.task_seq += 1;
        let task = ModelTask {
            id: runtime.task_seq,
            phase: "queued",
            reason: None,
            cancelled: false,
        };
        runtime.task = Some(task.clone());
        Ok((task, true))
    }

    #[must_use]
    pub fn model_task(&self) -> Option<ModelTask> {
        self.model_runtime.lock().ok()?.task.clone()
    }

    pub fn model_stop(&self, id: u64) {
        if let Ok(mut runtime) = self.model_runtime.lock()
            && let Some(task) = &mut runtime.task
            && task.id == id
            && task.running()
        {
            task.cancelled = true;
        }
    }

    fn model_phase(&self, id: u64, phase: &'static str) -> Result<(), ServiceError> {
        let mut runtime = lock(&self.model_runtime)?;
        let task = runtime
            .task
            .as_mut()
            .filter(|t| t.id == id)
            .ok_or(ServiceError::Stale("model.task"))?;
        check_current(&|| !task.cancelled)?;
        task.phase = phase;
        Ok(())
    }

    pub fn model_execute(&self, id: u64, package: Option<PathBuf>) {
        let result = if let Some(package) = package {
            self.prepare_model(id, &mut LocalPackageFetcher(package))
        } else {
            self.prepare_model(id, &mut CurlFetcher)
        };
        if let Ok(mut runtime) = self.model_runtime.lock()
            && let Some(task) = &mut runtime.task
            && task.id == id
        {
            match result {
                Ok(()) => task.phase = "ready",
                Err(ServiceError::Cancelled(_)) => task.phase = "cancelled",
                Err(error) => {
                    task.phase = "failed";
                    task.reason = Some(error.stable_code());
                }
            }
        }
    }

    fn prepare_model(&self, id: u64, fetcher: &mut impl ModelFetcher) -> Result<(), ServiceError> {
        let (manifest, base) =
            catalog_manifest(SKY_ID).ok_or(ServiceError::Fault("model.catalog.unknown"))?;
        let root = {
            let runtime = self.lock_models()?;
            if runtime
                .current
                .as_ref()
                .is_some_and(|r| r.version == manifest.version)
            {
                return Ok(());
            }
            runtime
                .root
                .clone()
                .ok_or(ServiceError::Fault("model.install.root"))?
        };
        let current = || {
            self.model_task()
                .is_some_and(|task| task.id == id && !task.cancelled)
        };
        self.model_phase(id, "downloading")?;
        let (files, _) = download_and_verify(fetcher, base, &manifest, &current)?;
        self.model_phase(id, "verifying")?;
        let versions = versions_dir(&root, &manifest);
        let existing = versions.join(&manifest.version);
        let existing_model = existing.join(SKY_COMPILED);
        let installed = if std::fs::read_to_string(existing.join(VERIFIED))
            .is_ok_and(|v| v == manifest.version)
            && sky_probe(Some(&existing_model)) == 0
        {
            existing
        } else {
            self.model_phase(id, "compiling")?;
            if existing.exists() {
                remove_installed(&root, SKY_ID, &manifest.version)?;
            }
            install_verified(
                &root,
                &manifest,
                &files,
                Some(&|stage| {
                    check_current(&current)?;
                    compile_sky(stage)?;
                    check_current(&current)
                }),
            )?
        };
        let mut runtime = self.lock_models()?;
        check_current(&|| {
            runtime
                .task
                .as_ref()
                .is_some_and(|task| task.id == id && !task.cancelled)
        })?;
        write_active(&versions, &manifest.version)?;
        runtime.activate(manifest.version, installed.join(SKY_COMPILED));
        // 让取消只作用于发布前的任务。
        if let Some(task) = &mut runtime.task {
            task.phase = "ready";
        }
        Ok(())
    }

    /// # Errors
    /// 版本已变化、仍有推理使用此版本或磁盘回收失败。
    pub fn model_remove(&self, resource_id: &str, version: &str) -> Result<(), ServiceError> {
        let (manifest, _) =
            catalog_manifest(resource_id).ok_or(ServiceError::Fault("model.catalog.unknown"))?;
        let mut runtime = self.lock_models()?;
        let root = runtime
            .root
            .as_ref()
            .ok_or(ServiceError::Fault("model.install.root"))?;
        let active = runtime
            .current
            .as_ref()
            .filter(|r| r.version == version)
            .ok_or(ServiceError::Stale("model.remove.version"))?;
        if Arc::strong_count(active) > 1 || runtime.task.as_ref().is_some_and(ModelTask::running) {
            return Err(ServiceError::Busy("model.remove.in_use"));
        }
        let versions = versions_dir(root, &manifest);
        if let Err(error) = remove_installed(root, resource_id, version) {
            runtime.generation += 1;
            return Err(error);
        }
        let _ = std::fs::remove_file(versions.join("active"));
        runtime.current = None;
        runtime.generation += 1;
        Ok(())
    }
}

fn bundled_bytes(name: &str) -> Option<u64> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let candidates = [
        dir.join("resources").join(name),
        dir.join("../Resources/resources").join(name),
        dir.join("../Resources").join(name),
    ];
    candidates
        .iter()
        .find(|p| p.is_dir())
        .map(|p| directory_bytes(p))
}

fn directory_bytes(path: &Path) -> u64 {
    std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let ty = e.file_type().ok()?;
            if ty.is_dir() {
                Some(directory_bytes(&e.path()))
            } else if ty.is_file() {
                e.metadata().ok().map(|m| m.len())
            } else {
                None
            }
        })
        .fold(0, u64::saturating_add)
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
unsafe extern "C" {
    fn lc_sky_probe(path: *const std::ffi::c_char) -> i32;
    fn lc_depth_probe() -> i32;
    fn lc_sky_install_model(
        package: *const std::ffi::c_char,
        output: *const std::ffi::c_char,
    ) -> i32;
}

#[cfg(target_os = "macos")]
pub(crate) fn native_path(path: &Path) -> Result<std::ffi::CString, ServiceError> {
    std::ffi::CString::new(path.as_os_str().as_encoded_bytes())
        .map_err(|_| ServiceError::Fault("model.install.path"))
}

fn sky_probe(path: Option<&Path>) -> i32 {
    #[cfg(target_os = "macos")]
    {
        let Ok(path) = path.map(native_path).transpose() else {
            return 2;
        };
        #[allow(unsafe_code)]
        unsafe {
            lc_sky_probe(path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()))
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        1
    }
}

fn depth_probe() -> i32 {
    #[cfg(target_os = "macos")]
    #[allow(unsafe_code)]
    unsafe {
        lc_depth_probe()
    }
    #[cfg(not(target_os = "macos"))]
    {
        1
    }
}

fn compile_sky(stage: &Path) -> Result<(), ServiceError> {
    #[cfg(target_os = "macos")]
    {
        let package = native_path(&stage.join(SKY_PACKAGE))?;
        let output = native_path(&stage.join(SKY_COMPILED))?;
        #[allow(unsafe_code)]
        let code = unsafe { lc_sky_install_model(package.as_ptr(), output.as_ptr()) };
        if code == 0 {
            return Ok(());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = (stage, SKY_PACKAGE);
    Err(ServiceError::Fault("model.compile.probe"))
}
