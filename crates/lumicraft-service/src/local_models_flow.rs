//! V3-13 · 本机模型能力目录与候选身份的服务编排。
//!
//! 只做只读探测与纯状态变更：能力目录按实际存在/系统能力给出，不靠配置文件报就绪；
//! 候选身份走 [`crate::model_state`]。真正的下载、编译与生效文件切换由更高层编排，
//! 且必须先用 [`crate::local_models`] 核验清单与字节。这里不含路径与照片信息外泄。

use std::path::PathBuf;
use std::process::Command;

use crate::EditorService;
use crate::culling::eyes::VisionEyeProvider;
use crate::error::ServiceError;
use crate::local_models::{
    Capability, builtin_catalog, catalog_manifest, filter_capabilities, remove_decision,
};
use crate::local_models_install::{
    CurlFetcher, download_and_verify, install_verified, remove_installed,
};
use crate::lock;
use crate::model_state::{CandidateConfirm, PendingCandidate};

impl EditorService {
    /// 能力目录：内置规则 + Vision + 随包模型按实际探测，不联网、不需照片。
    /// 随包模型按 bundle 内实际文件存在判定；缺文件标 Missing，不冒充就绪。
    #[must_use]
    pub fn local_model_catalog(&self) -> serde_json::Value {
        let vision = VisionEyeProvider::available();
        let bundled_sky = Self::bundled_resource_exists("SkySegSmall.mlmodelc");
        let items = builtin_catalog(vision, bundled_sky);
        serde_json::json!({
            "capabilities": items,
            "visionVersion": VisionEyeProvider::version(),
        })
    }

    /// 按用途/就绪筛选能力目录（模型页查找用）。
    #[must_use]
    pub fn local_model_filter(&self, query: &str, only: Option<&str>) -> serde_json::Value {
        let vision = VisionEyeProvider::available();
        let bundled_sky = Self::bundled_resource_exists("SkySegSmall.mlmodelc");
        let items = builtin_catalog(vision, bundled_sky);
        let only =
            only.and_then(|s| serde_json::from_str::<crate::local_models::Readiness>(s).ok());
        let filtered: Vec<Capability> = filter_capabilities(&items, query, only);
        serde_json::json!({ "capabilities": filtered })
    }

    /// 随包资源是否实际存在（只读探测，不加载、不下载）。
    /// 依次查 bundle Resources 与可执行文件同级 resources/，兼容开发与打包布局。
    fn bundled_resource_exists(name: &str) -> bool {
        let exe = std::env::current_exe().ok();
        let Some(exe) = exe else { return false };
        let dir = exe.parent().unwrap_or(std::path::Path::new("."));
        let candidates = [
            dir.join("Resources").join(name),
            dir.join("resources").join(name),
            dir.join(name),
        ];
        candidates.iter().any(|p| p.exists())
    }

    /// 记录一个展示中的未确认候选（工具识别完成后调用）。
    #[must_use]
    pub fn model_present_candidate(
        &self,
        photo_id: &str,
        activation_generation: u64,
    ) -> PendingCandidate {
        lock(&self.model_state).map_or_else(
            |_| PendingCandidate {
                candidate_id: String::new(),
                photo_id: photo_id.to_string(),
                resource_generation: 0,
                activation_generation,
                recognize_seq: 0,
            },
            |mut st| st.present(photo_id, activation_generation),
        )
    }

    /// 生效资源版本（工具与状态页共用解析结果）。
    #[must_use]
    pub fn model_active_version(&self, resource_id: &str) -> Option<String> {
        lock(&self.model_state)
            .ok()
            .and_then(|st| st.active(resource_id).map(|a| a.version.clone()))
    }

    /// 发布已核验版本为生效版（下载/编译/试算通过后调用）。换版使旧候选失效。
    #[must_use]
    pub fn model_activate(&self, resource_id: &str, version: &str) -> u64 {
        lock(&self.model_state).map_or(0, |mut st| st.activate(resource_id, version))
    }

    /// 核对候选确认请求：所见身份与当前一致才允许应用（R4）。
    #[must_use]
    pub fn model_confirm_candidate(&self, req: &CandidateConfirm) -> bool {
        lock(&self.model_state).is_ok_and(|st| st.confirm(req))
    }

    /// 应用成功后消费待确认候选。
    pub fn model_consume_candidate(&self, photo_id: &str) {
        if let Ok(mut st) = lock(&self.model_state) {
            st.consume(photo_id);
        }
    }

    /// 移除/换版后显式失效某生效代次的相关候选。
    #[must_use]
    pub fn model_invalidate_generation(&self, generation: u64) -> usize {
        lock(&self.model_state).map_or(0, |mut st| st.invalidate_pending_for_generation(generation))
    }

    /// 应用支持目录（模型安装与创作数据分离）。只在此目录下安装，界面不传安装路径。
    fn app_support_dir() -> PathBuf {
        std::env::var("LUMICRAFT_MODEL_ROOT").map_or_else(
            |_| {
                let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
                PathBuf::from(home).join("Library/Application Support/LumiCraft")
            },
            PathBuf::from,
        )
    }

    /// 备齐一个已审核资源：按内置清单下载、逐文件核验、Core ML 编译试算、原子安装并激活。
    /// 界面只传资源 ID 与版本；下载源与安装路径都由服务决定，不带照片信息。
    ///
    /// # Errors
    /// 资源未登记、清单未完整核准（缺字节数）、网络/摘要/编译/安装失败时返回稳定错误码；
    /// 任一失败都不改变当前生效版本。
    pub fn model_prepare(&self, resource_id: &str, version: &str) -> Result<(), ServiceError> {
        let (manifest, base_url) =
            catalog_manifest(resource_id).ok_or(ServiceError::Fault("model.catalog.unknown"))?;
        if manifest.version != version {
            return Err(ServiceError::Stale("model.catalog.version"));
        }
        // 清单必须登记每个文件的字节数，否则不能核对内容，明确拒绝而非做假安装。
        if manifest.files.iter().any(|f| f.size == 0) {
            return Err(ServiceError::Fault("model.catalog.incomplete"));
        }
        let yes = || true;
        let mut fetcher = CurlFetcher;
        let (files, _) = download_and_verify(&mut fetcher, base_url, &manifest, &yes)?;
        let root = Self::app_support_dir();
        // 真机编译试算：调用 swift 编译 .mlpackage 并校验输入输出，与 build_sky_model.sh 同口径。
        let compiled = install_verified(&root, &manifest, &files, Some(&Self::compile_probe));
        match compiled {
            Ok(_) => {
                let _ = self.model_activate(resource_id, version);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }

    /// Core ML 编译与试算钩子：在暂存目录内编译并核对输入输出结构。
    /// 沙箱无 swift/模型时由上层清单检查与下载阶段先行失败，不会走到这里。
    fn compile_probe(stage: &std::path::Path) -> Result<(), ServiceError> {
        let package = stage.join("SkySegSmall.mlpackage");
        if !package.exists() {
            return Err(ServiceError::Fault("model.compile.missing_source"));
        }
        let status = Command::new("swift")
            .arg("-e")
            .arg(
                "import CoreML; import Foundation; \
                 let a = CommandLine.arguments; \
                 let c = try MLModel.compileModel(at: URL(fileURLWithPath: a[1])); \
                 let m = try MLModel(contentsOf: c); \
                 guard m.modelDescription.inputDescriptionsByName[\"image\"] != nil, \
                       m.modelDescription.outputDescriptionsByName[\"sky\"] != nil else { \
                     throw NSError(domain: \"lc.model\", code: 2) \
                 }",
            )
            .arg(package)
            .status()
            .map_err(|_| ServiceError::Fault("model.compile.spawn"))?;
        if status.success() {
            Ok(())
        } else {
            Err(ServiceError::Fault("model.compile.probe"))
        }
    }

    /// 移除一个下载副本：先判占用与回退，再回收。正在使用时拒绝且不删文件。
    ///
    /// # Errors
    /// 仍被任务占用、无此版本或回收失败时返回稳定错误码。
    pub fn model_remove(
        &self,
        resource_id: &str,
        version: &str,
        in_use: bool,
    ) -> Result<(), ServiceError> {
        let bundled = self.model_active_version(resource_id);
        let decision = remove_decision(in_use, bundled.as_deref());
        if !decision.allowed {
            return Err(ServiceError::Fault(
                decision.reason.unwrap_or("model.remove.denied"),
            ));
        }
        let root = Self::app_support_dir();
        if remove_installed(&root, resource_id, version)? {
            let _ = self.model_invalidate_by_version(version);
        }
        Ok(())
    }

    /// 按版本失效相关候选（移除/换版后要求重新识别）。
    fn model_invalidate_by_version(&self, _version: &str) -> usize {
        // 生效代次失效由 activate 处理；移除时清掉全部未确认候选更安全。
        lock(&self.model_state).map_or(0, |mut st| {
            let before = st.present_count();
            st.clear_pending();
            before
        })
    }
}
