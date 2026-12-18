//! C28 · 离线辅助选片：按当前组图对未编辑原片给出可忽略的四类建议。
//!
//! 这一层只读、只在用户显式发起时运行；建议身份绑定工作区、绑定代次、请求意图与
//! 实际读取的原片字节，不进编辑方案、项目或导出清单。规则与几何在 `rules`，平台
//! 眼部观测在 `eyes`，状态接纳在 `state`，只读源准备在 `source`。

pub mod analyze;
pub mod eyes;
pub mod flow;
pub mod proxy;
pub mod rules;
pub mod source;
pub mod state;

pub use analyze::{AnalysisMember, MemberEyes, RuleSet, analyze_group, member_eyes_from_vision};
pub use eyes::{EyeProvider, EyeVision, FaceEyes, VisionEyeProvider};
pub use flow::{CheckCancel, CullingRuntime};
pub use proxy::{MAX_PROXY_EDGE, proxy_extent, proxy_from_srgb8};
pub use rules::{
    BlurConfig, CheckOptions, EyeObservation, FaceEyeHit, ItemState, OverexposureConfig, Proxy,
    SimilarityConfig, SimilarityFeature, Suggestion, SuggestionKind, capture_time_seconds,
    feature_distance, judge_blur, judge_closed_eyes, judge_closed_eyes_faces, judge_overexposure,
    judge_similarities, similarity_feature, similarity_feature_with_meta,
};
pub use source::{SourceTicket, SourceVerification};
pub use state::{
    CullingAccepted, CullingIntent, CullingPage, CullingStatus, CullingView, ResultRevision,
};
