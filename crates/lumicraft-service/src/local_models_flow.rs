//! V3-13 · 本机模型能力目录与候选身份的服务编排。
//!
//! 只做只读探测与纯状态变更：能力目录按实际存在/系统能力给出，不靠配置文件报就绪；
//! 候选身份走 [`crate::model_state`]。真正的下载、编译与生效文件切换由更高层编排，
//! 且必须先用 [`crate::local_models`] 核验清单与字节。这里不含路径与照片信息外泄。

use crate::EditorService;
use crate::culling::eyes::VisionEyeProvider;
use crate::local_models::{Capability, builtin_catalog, filter_capabilities};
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
}
