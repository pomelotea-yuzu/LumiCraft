//! V4-22 · 选择性恢复：候选读取、依赖预检、发布与结果查询。
//!
//! 与整库替换分开：只从备份取回选定的照片方案或排版作品，保留当前档库其他编辑。
//! 当前模块先接通候选读取与身份核对（[`candidate`]），后续任务在同一目录按职责拆分。

pub mod candidate;
pub mod catalog;
pub mod deps;
pub mod plan;
pub mod preview;
pub mod verify;

pub use candidate::{
    CandidateKind, CandidateView, OpenedCandidate, VerificationBasis, open_candidate,
};
pub use catalog::{CatalogItem, CatalogPage};
pub use deps::{
    DepReference, DependencyAvailability, DependencyCandidate, DependencyIssue, DependencyKind,
    DependencyResolution, DependencySource, ResolvedComponent, ResolvedDependency, ResolvedItem,
    ResolvedPhotoInput, resolve_dependencies,
};
pub use plan::{
    ItemPlan, PhotoInputPlan, PlanAction, PlanDiagnostic, PlanRename, ResourcePlan, SelectivePlan,
    SelectivePlanReq, build_plan,
};
pub use preview::{PreviewCandidate, SelectivePreviewMeta, SelectivePreviewReq, render_preview};
pub use verify::{
    DependencyBlocker, ItemVerificationStatus, SelectiveReconnect, SelectiveVerification,
    SelectiveVerifyReq, verify_selection,
};
