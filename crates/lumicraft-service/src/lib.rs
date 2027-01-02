//! 普通 Rust 服务：会话、预览、导出、缓存与资源调度（C03 任务 5.x）。
//!
//! 这一层**不依赖 Tauri**：桌面壳只把选文件、视口、参数和错误显示接过来，不在这里重算
//! 曝光／方向／颜色。所有方法都接 `&self`，内部状态用短临界区的 mutex 保护，便于 6.x
//! 放到后台线程；渲染不持状态锁，因此一个导出在跑时草稿、视图与取消仍可推进。
//!
//! 边界：core 不含路径与平台对象；io 不依赖 Tauri；Apple FFI 只存在于 io 的 `raw/apple.rs`。

pub mod analysis;
pub mod archive;
pub mod auto_mask;
pub mod background_candidate;
/// C29 · 本地备份与恢复：一致快照、候选预检与可回退整库切换。
pub mod backup;
pub mod batch_export;
pub mod blemish_repair;
pub mod block_cache;
#[cfg(test)]
mod br03_tests;
pub mod budget;
/// C23 D3 · 只观测的逐项绝对时钟事件日志（默认关闭）。
pub mod c23_observe;
/// C33 T11 · 受控生命周期回归（取消/作废与完成错开、失败重试、拒交无 ACK）。
#[cfg(test)]
mod c33_lifecycle_tests;
pub mod cache;
mod compare_flow;
#[doc(hidden)]
pub mod composite_test;
/// FIX10 · 确认点统一身份、回执与保存票。
mod confirm;
pub use confirm::{ConfirmContext, ConfirmReceipt, SaveTicket};
/// C28 · 辅助选片的服务编排（只读，不进编辑/出片状态）。
pub mod cli_archive;
pub mod cli_export;
/// C19 · 合成素材绑定与方案内确认（与 C06 构图回执模块分开）。
pub mod compositing;
pub mod composition;
/// C29/R10 · 私有合成图层的正式本机文件 provider。
pub mod composition_asset;
/// V3-20 · 创意风格的会话编辑入口（草稿／确认／撤销）。
pub mod creative_style;
/// C28 · 离线辅助选片：只读、按需的四类建议。
pub mod culling;
pub mod culling_flow;
/// V3-06 · 选片标记与命名组图的服务编排。
pub mod curation_flow;
pub mod depth;
/// V4-12/10–11 · 工作图与导出目标曝光/色域诊断。
pub mod diagnostics;
pub mod error;
/// C22 D4 · 统一退出意图与出片/保存两道门。
pub mod exit_flow;
pub mod export;
mod export_bands;
mod export_exec;
pub mod export_finish;
/// C22 D4 · 默认关闭的领取前真机验证接缝。
pub mod export_gate;
pub mod export_manifest;
pub mod export_preflight;
/// V3-10 · 导出隐私白名单投影。
pub mod export_privacy;
#[cfg(test)]
mod export_probe;
/// V3-10 · 可继续导出队列的服务层。
pub mod export_queue;
pub mod external;
pub mod face_person;
pub mod faults;
/// C20 · 胶片效果的会话编辑入口（草稿／确认／撤销）。
pub mod film;
#[cfg(test)]
mod fix03_tests;
#[cfg(test)]
mod fix05_tests;
pub mod frame;
mod frame_flow;
/// C32 · 帧传输一次性登记与 ACK/到期原子仲裁。
pub mod frame_ledger;
pub mod generative;
mod generative_candidate;
mod generative_flow;
mod generative_mask;
mod generative_net;
mod generative_openai;
mod generative_package;
mod generative_temp;
/// V4-09 · 组图候选备图、指定版本预览与交接编排。
pub mod photo_set_flow;
pub use generative_flow::{
    GenerativeAdoptView, GenerativeBackgroundAdoptView, GenerativeExpansionAdoptView,
    GenerativePlacementConflict,
};
pub use generative_net::CurlGenerativeTransport;
pub mod gesture;
mod history_flow;
pub mod layer_add;
pub mod layer_adjustment;
pub mod layer_diagnostics;
pub mod layer_thumbnails;
pub mod layer_tree;
pub mod layout_assets;
pub mod layout_batch_flow;
pub mod layout_builtin;
pub mod layout_caption;
pub mod layout_export;
pub mod layout_export_flow;
mod layout_flow;
pub mod layout_foreground;
pub mod layout_glyphs;
pub mod layout_render;
pub mod layout_slice_plan;
pub mod layout_ticket;
pub mod layout_ticket_flow;
pub mod legacy_convert;
/// V3-13 · 本机模型与离线能力的纯逻辑核心。
pub mod local_models;
/// V3-13 · 本机模型能力目录与候选身份的服务编排。
pub mod local_models_flow;
/// V3-13 · 模型下载、核验、编译试算、安装切换与移除编排。
pub mod local_models_install;
pub mod object_select;
/// V3-20 · 参考图会话（外部只读文件、取景与取色）。
pub mod reference_flow;
/// V4-21 · 个人资源目录的真实投影与元数据服务（设置 → 个人资源）。
pub mod resource_catalog;
/// V3-26 · 个人资源目录的统一投影与元数据操作。
pub mod resource_library;
pub use resource_catalog::{
    ResourceCatalogEntry, ResourceCatalogPage, ResourceRenameRequest, WatermarkSaveRequest,
};
pub use share_derive::{
    SHARE_FORMAT_V2, ShareAssetEntry, ShareAuthorization, ShareDeriveRequest, ShareManifestV2,
    SharePrepared, ShareRow,
};
/// V4-21 · 使用保护登记（备份/出片/导入/恢复装配依赖）。
pub mod resource_protection;
/// V4-21 · 无引用受管对象的永久回收与退休账本。
pub mod resource_reclaim;
/// V4-21 · 资源移除前的引用核对扫描（真实档库与备份位置）。
pub mod resource_reference_check;
/// V3-26 · 资源移除的影响预览与保留决策。
pub mod resource_removal;
/// V4-21 · 服务端分享派生、正式预检与按预检身份发布（格式 2）。
pub mod share_derive;
/// V3-26 · 分享包的文件级发布与预检闭环。
pub mod share_flow;
/// V3-26 · 分享包预检与确认导入。
pub mod share_import;
/// V4-21 · 目标档库真实索引的导入预检与确认导入（格式 2）。
pub mod share_import_v2;
/// V3-26 · 分享包的显式派生与发布清单。
pub mod share_package;
/// V4-21 · 存储清单与磁盘缓存管理（位置、限额、换位置、清理）。
pub mod storage_inventory;
/// V3-26 · 选片缩略图可重建磁盘缓存。
pub mod thumbnail_cache;
/// V4-21 · 本机持久偏好快照、白名单校验与按组恢复默认值。
pub mod user_preferences;
pub mod version_snapshot;
pub mod version_snapshot_flow;
/// V3-13/R4 · 资源生效代次与候选身份绑定。
pub use history_flow::{HistoryEntry, HistoryView};
/// V3-19 · 原生 EDR 呈现视图（CAMetalLayer + RGBA16Float）。
pub mod edr_view;
pub mod ledger;
pub mod lens;
pub mod lens_metal;
pub mod lut;
pub mod lut_stack;
mod lut_trial;
pub mod makeup;
/// V3-11 · 固定颜色／亮度范围候选、确认与附件解析。
pub mod manual_mask_range;
pub mod mask_overlay;
/// V3-05/3.1 · RAW + JPEG 自动配对规则。
pub mod pairing;
pub mod patch;
pub mod person;
pub mod person_parts;
pub mod photo_blur;
pub mod photo_blur_candidate;
pub mod photo_layer;
/// V4-05 · 交互适窗候选的全局逐像素链 Metal 执行后端。
pub mod pointwise_metal;
pub mod portrait;
pub mod portrait_coverage;
pub mod portrait_features;
pub mod portrait_range;
pub mod portrait_shared;
pub mod preset;
pub mod preset_convert;
mod preset_flow;
pub mod preview;
mod preview_flow;
/// V4-5.5 · 预览 GPU 资源与 RAW→Metal 纹理显影（2.1）。
pub mod preview_metal;
mod project_flow;
pub mod publish_flow;
pub mod quick_retouch;
pub mod refine;
pub mod refine_candidates;
pub mod sampled_repair;
pub mod save;
/// C32 · 三类任务统一准入与生命周期。
pub mod scheduler;
mod session_flow;
pub mod shaping_support;
pub use session_flow::ExpectedBrowseVariant;
pub(crate) use session_flow::PreparedOpen;
pub mod skin;
pub mod style_catalog;
mod style_catalog_service;
pub mod style_import;
mod style_preflight;
pub mod style_thumbnail;
pub mod sync;
/// V3-10 · RAW 显影与几何构图段的按项同步。
pub mod sync_segments;
pub mod trace;
pub mod trial;
mod variant_flow;
pub mod verify;
pub mod warp;
pub mod warp_analysis;
pub mod workspace;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use lumicraft_core::neighborhood::{SourceStages, source_stage_scratch_bytes};
use lumicraft_core::{BoundInput, ExternalRef, WorkKey};
pub use lumicraft_core::{
    Domain, EditDocument, Extent, FrameGeometry, ImagingSnapshot, LensSharedFrame, ParamKey,
    ParamSet, ParamValue, RenderPlan, RenderTarget, SourceKind, band_from_lens_frame, execute,
    execute_full_band, execute_full_band_with_stages, execute_plan, execute_plan_with_stages,
    produce_lens_shared_frame,
};
use lumicraft_io::{
    Limits, OrientationState, OutcomeJournal, PublishIntent, PublishJournal, PublishSettlement,
    RawAxes, RawDeveloper, RawRequest, RawSettings, ReadOnlyInput, SourceRef, Staged,
    TerminalState, UnsettledPublish, VerifiedBytes, exposure_plan, inspect, platform_developer,
    reuse_session, to_display_p3_8, to_srgb8, working_with_axes,
};

/// RGBA 每像素样本数。
const SAMPLES: usize = 4;

use analysis::AnalysisState;
#[cfg(test)]
use analysis::{AnalysisDecision, AnalysisProvider, AnalysisTicket};
use archive::{Archive, Lookup, TxBarrier};
use batch_export::{ActiveBatch, OutputSize};
use budget::{BudgetConfig, BudgetKind, BudgetLease, BudgetSnapshot, ResourceBudget};
use cache::CachedImage;
use cache::{CacheStats, WorkCache};
use export::{ExportGate, ExportTask};
use external::ExternalBinder;
use faults::{FaultInjector, FaultPoint};

/// 工作输出随实际最后消费者持租（转 sRGB 后才归还）。
struct RenderedWork {
    image: lumicraft_core::WorkingImage,
    _lease: Option<BudgetLease>,
    /// GPU 直接交付的 sRGB 像素与直方图（交互候选快路）；存在时预览流程不再做 CPU 编码/统计。
    fast: Option<preview_metal::FastPreview>,
}

fn fast_rendered_work(
    fast: preview_metal::FastPreview,
    lease: Option<BudgetLease>,
) -> Option<RenderedWork> {
    let image = lumicraft_core::WorkingImage::zeros(1, 1).ok()?;
    Some(RenderedWork {
        image,
        _lease: lease,
        fast: Some(fast),
    })
}

use preview::{PreviewGate, PreviewIdentity};
pub use save::{AbandonOutcome, AckOutcome, FailedSave, RetryReject, SaveGate, SaveState};
use save::{SaveQueue, SaveWorker};
pub use scheduler::{Permit as TaskPermit, Priority as TaskPriority, Scheduler, TaskClass, TaskId};
use sync::ActiveSync;

pub use archive::LayoutAssetKind;
pub use archive::LayoutNavigate;
pub use archive::LutQuery;
pub use archive::{
    HeaderStatus, IncompatibleReason, PresetIssue, PresetListEntry, PresetRecord, SourceBinding,
    StoredRecord, VariantEntry, VariantHeaderSnapshot, WorkspaceLock,
};
pub use archive::{StyleKind, StyleMeta};
use block_cache::BlockCacheStats;
pub use block_cache::BlockCacheStats as TileCacheStats;
pub use budget::{BudgetSnapshot as ResourceSnapshot, LeaseSource};
pub use cache::CacheStats as WorkCacheStats;
pub use compare_flow::{BrowseCompareFrame, BrowseCompareFrameReq, CompareOpen, CompareViewInfo};
pub use composition::{CompositionWire, CropWire, FramingWire, SizeWire};
pub use error::ServiceError;
pub use error::ServiceError as Error;
pub use export::{CancelOutcome, ExportSpec, ExportStart, OutputFormat};
pub use export::{CancelOutcome as ExportCancel, ExportStart as StartResult};
pub use frame::{
    COMPARE_FRAME_VERSION, CompareFrameMeta, DisplayTarget, FRAME_COLOR_DISPLAY_P3,
    FRAME_COLOR_SRGB, FRAME_KIND_C18_TOOL, FRAME_KIND_COMPOSITE, FRAME_VERSION, FrameMeta,
    FramePacket, decode_compare, is_known_frame_color_space,
};
pub use gesture::{
    CommitOutcome, EditLedger, EditPatch, FreezeReason, GestureToken, IntentSettlement,
    LedgerError, MAX_UNDO_HISTORY, RevisionRecord,
};
pub use layout_assets::{
    LayoutAssetProvider, assemble_layout_inputs, assemble_layout_inputs_with_masks,
};
pub use layout_batch_flow::{
    BatchCaptionOverride, BatchConfirmCreated, BatchConfirmSkipped, BatchEditedWork, BatchRowEdit,
    LayoutBatchConfirmReport, LayoutBatchWithdrawReport, new_batch_creation_id, new_batch_draft_id,
};
pub use layout_caption::{
    AutoFieldState, CAPTION_SEPARATOR, CaptionFieldReceipt, CaptionGlyphInfo, CaptionPreflight,
    CaptionResolution, CaptionResolver, CaptionScope, FrozenField, FrozenFieldStatus,
    ResolvedCaptionField, field_state_from_meta, freeze_caption, glyph_info, identity_field_text,
    receipt_from_meta, render_caption_line, requested_font_missing, resolve_caption,
    resolver_from_states, verified_cache_entry,
};
pub use layout_export::{
    LayoutExportFormat, LayoutExportSpec, compose_scene_linear, export_layout_bytes,
    export_slice_bytes, matches_canvas_aspect,
};
pub use layout_export_flow::{
    ExportPreflightRow, LayoutExportPlan, LayoutExportPreflight, LayoutPreflightConfirmation,
    plan_layout_export, plan_layout_export_resolved,
};
pub use layout_flow::{
    LayoutOpen, TemplateCleanupPreview, TemplatePreview, new_layout_asset_id, pending_from_binding,
};
pub use layout_foreground::{ForegroundCandidate, ForegroundCandidateList, ForegroundDiagnostic};
pub use layout_glyphs::{
    CoreTextAssembler, GlyphAssembleRequest, GlyphLayout, GlyphLine, GlyphPlacement, GlyphRaster,
    GlyphRasterRequest, GlyphRasterizer, layout_identity, parse_glyph_raster, rasterize_glyphs,
    resolve_coretext_binary,
};
pub use layout_render::{FrozenLayoutAsset, FrozenLayoutRow, partition_rows, render_frozen_row};
pub use layout_slice_plan::{
    SliceConflictInfo, SlicePlan, SlicePlanError, SlicePlanRow, SlicePreflight, build_slice_plan,
    build_slice_preflight,
};
pub use layout_ticket::{
    FrozenCaptionGlyph, FrozenCaptionText, FrozenScene, LayoutTicket, LayoutTicketRow, RowState,
    begin_row, cancel_row, cancel_ticket, fail_row, publish_row, retry_unfinished,
    scene_objects_verified,
};
pub use layout_ticket_flow::{
    accept_layout_ticket, advance_row, cancel_all, cancel_one_row, finish_row, freeze_scene,
    load_layout_ticket, mark_row_failed, new_layout_ticket_id, resume_ticket, start_row,
    ticket_rows, unfinished_tickets,
};
pub use ledger::{LedgerEvent, LedgerLog, LedgerPhase, OwnerKind as LedgerOwner};
pub use lumicraft_core::{CropRect, GradientEnd, ImageVersions, LinearGradient, ParamScope};
pub use lut::LutImport;
pub use lut_stack::{LutStackEntryView, LutStackView};
pub use lut_trial::LutTrialAck;
pub use patch::{
    AdjustmentPatch, ApplyOutcome, FilmPatch, FilmPatchSelection, LutPatch, LutPatchSelection,
    PATCH_FORMAT_VERSION, PATCH_FORMAT_VERSION_V2, PATCH_FORMAT_VERSION_V3,
    PATCH_FORMAT_VERSION_V4, PatchError, PatchValue,
};
pub use person::{PersonCandidateWire, PersonConfirmWire, PersonDetectionWire};
pub use photo_blur_candidate::{
    BlurDepthOverlay, PhotoBlurAdoptRequest, PhotoBlurAdoptSettlement, PhotoBlurCandidateAck,
    PhotoBlurCandidateUpdate, PhotoBlurRefocus,
};
pub use preset::PresetThumb;
pub use preview::{
    GestureScope, Observation, PreviewCompletion, PreviewDecision, PreviewEvent, PreviewFrame,
    PreviewTask, ViewportSignature,
};
pub use style_catalog::{
    BuiltinStyle, StyleCatalogDetail, StyleCatalogEntry, StyleCatalogPage, StyleCatalogRequest,
};
pub use style_catalog_service::{ImportOutcome, ReportWire};
pub use style_import::{StyleImportRow, StyleImportStatus, StyleImportWarning};
pub use style_thumbnail::{StyleThumbRequest, StyleThumbnail};
pub use sync::{
    SyncBatch, SyncConfirmReceipt, SyncItem, SyncJob, SyncOutcome, SyncPrecheck,
    SyncPrecheckRequest, SyncPrecheckRow, SyncPrepareOutcome, SyncRequest, SyncSourceConfirmation,
    SyncTarget, SyncTargetChoice, SyncTargetExpectation, SyncUndoCredential, SyncUndoExecution,
    SyncUndoPreview, SyncUndoRow, SyncUndoRowResult,
};
pub use trial::{TrialAck, TrialEffectWire, TrialState};
pub use variant_flow::{VariantRequest, VariantSwitch};

pub use trace::{
    IPC_BOUNDARY, MEMORY_BOUNDARY, TraceContext, TraceEvent, TraceLog, TraceLog as ServiceTrace,
    TraceSummary,
};
pub use workspace::{
    Discovery, EntryWire, OpenSource, Workspace, WorkspaceEntry, discover, discover_with_limit,
};

/// 一个已打开、已核对不可变字节的会话。路径只用于导出前的重新核对。
#[derive(Debug)]
pub struct Session {
    path: PathBuf,
    source: SourceRef,
    input: ReadOnlyInput,
    limits: Limits,
    /// 会话持有源字节的实际占用；换源或关闭时随 `Arc` 归还。
    _source_lease: BudgetLease,
}

impl Session {
    #[must_use]
    pub const fn source(&self) -> &SourceRef {
        &self.source
    }

    /// 把当前版本手动指定的输入配置写进会话源解释（V3-03/3.2）。
    ///
    /// 只在会话刚建立、尚未被共享时调用；之后 source 的色域解释随文档走，
    /// 保证重开/切版/恢复后解码与缓存身份都按该版本的配置。
    pub(crate) fn set_input_profile(&mut self, profile: Option<lumicraft_core::InputProfile>) {
        self.source.input_profile = profile;
    }

    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    /// 会话内预览复用已核对缓冲：不逐帧重读磁盘，也不接受换了内容的同路径文件。
    ///
    /// # Errors
    ///
    /// 缓冲身份与会话基准不符时返回 `identity/source_changed`。
    pub fn verified(&self) -> Result<VerifiedBytes, ServiceError> {
        Ok(reuse_session(&self.input, self.source.identity)?)
    }
}

/// C31/T09 · C32 接续入口：单次执行的工作集、计费与回收边界（D4）。
///
/// 纯只读快照，把已有分项账本、两级缓存统计和阶段检查点汇到一处，供 C32 在**同一**
/// 账本上决定跨任务准入；不新增调度状态、不改任何上限。分项字节见 `budget`，工作图
/// 与准确目标块的持有/回收见 `work_cache`／`tile_cache`，阶段检查点见 `stages`。
#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionBudgetView {
    /// 各分项当前占用、峰值与拒绝数。
    pub budget: BudgetSnapshot,
    /// 显影工作图缓存的命中/驱逐/驻留字节。
    pub work_cache: CacheStats,
    /// 准确目标块缓存的命中/驱逐/驻留字节。
    pub tile_cache: BlockCacheStats,
    /// 阶段计数与耗时（open/decode/execute/output/encode/publish/cache/ipc/draw）。
    pub stages: Vec<TraceSummary>,
}

/// C32 D4：出片界面可见的发布核对项。只含状态与文件名，不含完整路径或私有内容。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishView {
    pub key: String,
    /// 目标文件名（不含目录）。
    pub file_name: String,
    /// `settling` / `published` / `needs_review`。
    pub status: &'static str,
    pub in_flight: bool,
    /// V4-03：已确认发布的成功时间、实际成片路径，或待核对原因。
    pub published_at: Option<i64>,
    pub path: Option<String>,
    pub reason: Option<String>,
}

impl PublishView {
    #[must_use]
    pub fn from(item: UnsettledPublish, status: &'static str) -> Self {
        let file_name = item
            .intent
            .target
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        Self {
            key: item.intent.key,
            file_name,
            status,
            in_flight: item.in_flight,
            published_at: None,
            path: None,
            reason: match status {
                "settling" => Some("成片正在落定，等待发布者退出".to_string()),
                "needs_review" => Some("成片证据未吻合或目标不可核实，保持待核对".to_string()),
                _ => None,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInfo {
    pub source_id: String,
    pub identity: String,
    pub source_kind: SourceKind,
    pub effective_size: (u32, u32),
    /// V3-03/3.1：「文件与色彩」详情判定，随打开回执交给界面。
    pub color_info: lumicraft_io::ColorInfo,
    /// V3-04：RAW 显影来源、逐片能力与系统初值（普通图为 None）。
    /// 全用可 Eq 的展示值，让「文件与色彩/显影」面板能说明实际解码器与受限项。
    pub develop_info: Option<RawDevelopInfo>,
}

/// V3-04 打开回执里的 RAW 显影能力（从已核对源字节的解码器回读得到）。
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDevelopInfo {
    /// 实际解码器标识（UTI + decoderVersion）。
    pub decoder: String,
    /// 白平衡依据：拍摄值 / 估算值。
    pub wb_basis: lumicraft_core::WhiteBalanceBasis,
    /// 中性基准温度（开尔文，四舍五入供展示；用户偏移仍以原值为原点换算）。
    pub neutral_temperature_k: u32,
    /// 各项基础显影旋钮是否可调（受限项据此显示原因，不给无效滑杆）。
    pub highlight_recovery_supported: bool,
    pub luminance_denoise_supported: bool,
    pub color_denoise_supported: bool,
    pub sharpen_supported: bool,
    pub lens_correction_supported: bool,
    /// V4-12：镜头校正的实际依据；证据不足为 `Unknown`。
    pub lens_correction_state: lumicraft_core::LensCorrectionState,
    /// V4-12：横向色差是否有可独立执行的可靠算子；当前为 `false`（缺少分通道数据）。
    pub lateral_ca_supported: bool,
    /// 系统初值（整数百分比或开关），供面板显示"本片初值"。
    pub highlight_recovery_default: bool,
    pub luminance_denoise_default: u8,
    pub color_denoise_default: u8,
    pub sharpen_default: u8,
    /// V4-12：镜头/拍摄数据来源（来自同一份已核验字节的 EXIF）。
    pub camera: Option<String>,
    pub lens_model: Option<String>,
    pub shooting: lumicraft_io::exif::ShootingMeta,
}

/// V3-04/2.4：文档是否含依赖源位置、会因畸变切换而错位的编辑。
/// 只把真正有内容的项算作落点（空表/停用槽不算），避免过度拒绝。
fn has_position_bound_edits(doc: &EditDocument) -> bool {
    !doc.repair_spots.is_empty()
        || !doc.local_regions.is_empty()
        || doc.crop.is_some()
        || doc.warp.is_some()
        || doc.refine.is_some()
        || doc.skin.is_some()
        || doc.makeup.is_some()
        || doc.composition.as_ref().is_some_and(|s| !s.is_empty())
        || doc.lens_blur.as_ref().is_some_and(|s| s.enabled)
}

impl RawDevelopInfo {
    /// 从源结论构造；非 RAW 源返回 None。
    #[must_use]
    pub fn from_source(source: &lumicraft_io::SourceRef) -> Option<Self> {
        let raw = source.raw.as_ref()?;
        let caps = raw.develop_caps;
        Some(Self {
            decoder: format!("{}|{}", raw.uti, raw.decoder_version),
            wb_basis: raw.wb_basis,
            // neutral 已在解码器回读处校验为有限且 > 0，round+max 后转 u32 安全。
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            neutral_temperature_k: raw.neutral.temperature.round().max(0.0) as u32,
            highlight_recovery_supported: caps.highlight_recovery_supported,
            luminance_denoise_supported: caps.luminance_denoise_supported,
            color_denoise_supported: caps.color_denoise_supported,
            sharpen_supported: caps.sharpen_supported,
            lens_correction_supported: caps.lens_correction_supported,
            lens_correction_state: caps.lens_correction_state,
            // V4-12：当前没有可靠的独立分通道数据与算子，不宣称可自动校正。
            lateral_ca_supported: false,
            highlight_recovery_default: caps.highlight_recovery_default,
            luminance_denoise_default: caps.luminance_denoise_default,
            color_denoise_default: caps.color_denoise_default,
            sharpen_default: caps.sharpen_default,
            camera: match (raw.make.as_deref(), raw.model.as_deref()) {
                (Some(make), Some(model)) => Some(format!("{make} {model}")),
                (Some(make), None) => Some(make.to_string()),
                (None, Some(model)) => Some(model.to_string()),
                (None, None) => None,
            },
            lens_model: raw.lens_model.clone(),
            shooting: raw.shooting,
        })
    }
}

/// 源读取与验证结果：不查档、不分配代次、不碰会话（C10 D4 的共享准备段）。
pub(crate) struct PreparedSource {
    pub(crate) session: Arc<Session>,
    pub(crate) binding: SourceBinding,
    pub(crate) info: OpenInfo,
}

fn is_retryable(error: &ServiceError) -> bool {
    // C25 D4：单项超过硬上限（BudgetOverLimit）释放别的占用也装不下，不可重试；
    // 只有共享额度被暂时占用的 Budget 才可重试。
    matches!(
        error,
        ServiceError::Budget(_) | ServiceError::Busy(_) | ServiceError::Cancelled(_)
    )
}

/// 已发布的视口：预览请求只认这一份代次与几何。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PublishedView {
    pub intent: u64,
    pub generation: u64,
    pub viewport: ViewportSignature,
}

/// 当前确认修订的归属身份。它隔离任务与回执，但不进任何成像身份。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct VariantIdentity {
    pub(crate) variant_id: String,
    pub(crate) name: String,
    pub(crate) revision_token: String,
}

/// 当前照片／方案的就地重试投影。只含一次性凭据与归属判定所需的最小信息，
/// 不含原片路径、存档路径或文档内容。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRetryProjection {
    pub available: bool,
    pub token: u64,
    pub revision: u64,
    pub code: String,
    pub activation_id: u64,
    pub pending: bool,
    pub in_flight: bool,
}

/// 保存区消费的同一激活／确认快照。
#[derive(Debug)]
pub struct SaveView {
    pub activation: u64,
    pub revision: Option<u64>,
    pub state: SaveState,
    pub retry: Option<SaveRetryProjection>,
    pub pending: bool,
    pub in_flight: bool,
    /// V4-03：已提交版本头的更新时间（Unix 秒），与当前绑定和方案对应。
    pub last_saved_at: Option<i64>,
    /// V4-03：当前档库目录，供界面展示"编辑保存到了哪里"。
    pub archive_path: Option<String>,
    /// V4-03：失败时的可读文案；稳定码仍在 `state.code` / `retry.code`。
    pub failure_reason: Option<String>,
}

impl SaveView {
    fn detached() -> Self {
        Self {
            activation: 0,
            revision: None,
            state: SaveState::Detached,
            retry: None,
            pending: false,
            in_flight: false,
            last_saved_at: None,
            archive_path: None,
            failure_reason: None,
        }
    }
}

/// V4-03：把存档稳定码翻成可操作的中文提示，不向用户暴露路径或内部阶段名。
#[must_use]
pub fn save_failure_message(code: &str) -> String {
    match code {
        "service.archive.write_failed" => {
            "档库写入失败，修改仍保留在内存中；可重试保存，或另存编辑副本到其他位置".into()
        }
        "service.archive.unavailable" => {
            "无法打开档库，检查磁盘与权限后可重试保存或另存编辑副本".into()
        }
        "service.archive.busy" => "档库正被其他进程占用，稍后重试或另存编辑副本".into(),
        "service.archive.sealed" => "档库已封存，无法写入；请另存编辑副本".into(),
        "service.archive.stale_write" | "service.archive.rejected" => {
            "存档版本已变化，请重新载入后再保存".into()
        }
        "service.archive.init_failed" | "service.archive.unknown_schema" => {
            "档库结构无法初始化或版本过新，请另存编辑副本并保留原档库".into()
        }
        _ => "保存未完成，修改仍保留在内存中；可重试保存或另存编辑副本".into(),
    }
}

/// V4-03：写入许可的结算口径，区分"无变更拒绝"和"已确认但尚未落定"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AdmissionOutcome {
    /// 过期激活、同值提交或校验拒绝：没有推进确认头，释放许可。
    NoChange,
    /// 已接纳并落定（提交成功或入队完成）。
    Accepted,
    /// 确认头已推进但落盘未定：保留失败位，直到按原修订重试或明确放弃。
    Unsettled,
}

#[derive(Debug)]
struct ServiceState {
    session: Option<Arc<Session>>,
    /// 草稿镜像：C03 的逐字段入口仍按 `ParamSet` 读写，真正的事实来源是 `ledger`。
    draft: ParamSet,
    committed: Option<ImagingSnapshot>,
    revision: u64,
    view_generation: u64,
    /// 会话内已接纳的最大视图意图号（单调）。
    view_intent_high: u64,
    /// 已发布的权威视口；预览请求必须与它一致。
    published_viewport: Option<ViewportSignature>,
    seq: u64,
    /// 编辑账本：修订、草稿、撤销／重做历史（任务 1.2）。
    ledger: Option<EditLedger>,
    /// 本次会话绑定的原片身份（规范路径 + 已验证摘要，任务 1.3）。
    binding: Option<SourceBinding>,
    /// 当前确认修订所属方案与不可复用修订标识（C26）。
    variant: Option<VariantIdentity>,
    /// 同一会话内刚确认出的修订在保存落盘前交给客户端的会话令牌。保存完成后档库会
    /// 为新修订签发新令牌，但客户端可能仍持有确认时刷到的旧值；两者对同一修订都有效。
    variant_token_aliases: Vec<(u64, String)>,
    /// 默认方案首次成功写盘后由存档指针解析出的方案身份。只在本次激活内可用，
    /// 用来证明「首次写失败时的空方案键」与当前已建档方案是同一归属。
    default_alias: Option<(u64, VariantIdentity)>,
    /// 查档结论，供 UI 提示"原片已变化／存档不可解释"。
    archive_note: Option<ArchiveNote>,
    /// 每次成功接纳递增；A→B→A 也不复用。手势、导出与前端队列都认它。
    activation_id: u64,
    /// 当前临时组（只持有定位与失败状态，不持有文档或像素）。
    workspace: Option<Workspace>,
    /// C10 试用候选：只进预览，不进账本与导出快照。
    trial: Option<TrialState>,
    /// 同一激活内已接纳的最大试用意图号；取消也推进。
    trial_intent_high: u64,
    /// V3-09：本次激活以"无 LUT 临时配方"打开（原确认文档引用的表失联）。
    /// 画布明确标注未应用 LUT；正式导出仍核验原引用并报缺失，重连成功后清除。
    lut_recovery: bool,
    /// BR03：分析输入键、在途与就绪结果；与账本同锁失效。
    analysis: AnalysisState,
}

impl Default for ServiceState {
    fn default() -> Self {
        Self {
            session: None,
            draft: ParamSet::new(),
            committed: None,
            revision: 0,
            view_generation: 0,
            view_intent_high: 0,
            published_viewport: None,
            seq: 0,
            ledger: None,
            binding: None,
            variant: None,
            variant_token_aliases: Vec::new(),
            default_alias: None,
            archive_note: None,
            activation_id: 0,
            workspace: None,
            trial: None,
            trial_intent_high: 0,
            lut_recovery: false,
            analysis: AnalysisState::default(),
        }
    }
}

impl ServiceState {
    /// 为刚确认出的修订记录保存落盘前客户端可见的会话令牌（有界，每修订只增不改）。
    fn remember_variant_token_alias(&mut self, revision: u64, token: &str) {
        const LIMIT: usize = 8;
        if revision == 0 || token.is_empty() {
            return;
        }
        if self
            .variant_token_aliases
            .iter()
            .any(|(known_revision, known)| *known_revision == revision && known == token)
        {
            return;
        }
        if self.variant_token_aliases.len() >= LIMIT {
            self.variant_token_aliases.remove(0);
        }
        self.variant_token_aliases
            .push((revision, token.to_string()));
    }
}

/// 打开照片时关于存档的结论。四种情况必须能区分（W04）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArchiveNote {
    /// 命中已保存修订，从该修订继续编辑。
    Restored { revision: u64 },
    /// 无档：建立可预览／可导出的默认基线，不写库。
    Fresh,
    /// 同路径但内容变了：不加载也不覆盖旧记录。
    SourceChanged { records: u64 },
    /// 记录存在但这份构建无法安全解释：保留记录，禁止自动重存。
    Incompatible(IncompatibleReason),
    /// 存档未接入（诊断入口）。
    Detached,
}

/// V4-02：排版核对写回前测试钩子（手动 Debug，不输出闭包内容）。
#[derive(Clone)]
pub(crate) struct ReconcileHook(pub(crate) Arc<dyn Fn() + Send + Sync>);

impl std::fmt::Debug for ReconcileHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ReconcileHook")
    }
}

/// V4-02：启动裁决／升级与接库的结果摘要。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BootReport {
    pub recovered: bool,
    pub upgraded: bool,
    pub archive_attached: bool,
}

/// V3-27：完整备份恢复的结果摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRestoreOutcome {
    pub op_id: String,
    pub published_files: usize,
    pub reused_files: usize,
    pub rebound_rows: u64,
    pub migration_batches: usize,
}

/// V3-27：迁移目标确认的结果摘要。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationConfirmOutcome {
    pub queue_kind: String,
    pub batch_id: String,
    pub target_dir: String,
    /// 已完成或核实发布后补结算的行。
    pub settled: Vec<String>,
    /// 仍待核对或缺件的行（不自动调度）。
    pub attention: Vec<String>,
    /// 确认目标后实际续跑并发布成功的行。
    pub continued: Vec<String>,
    /// 照片队列续跑安装的批次号（排版续跑为票号本身，不填）。
    pub continued_batch: Option<String>,
    /// 续跑失败的行与原因。
    pub failed: Vec<(String, String)>,
}

/// 小于 0.1MP 的 SDR 普通图沿用 CPU 工作缓存路径；HDR 原生 EDR 直出不受此限。
const GPU_PREVIEW_MIN_PIXELS: u64 = 100_000;

fn gpu_preview_eligible(source: &SourceRef, hdr_headroom: Option<f32>) -> bool {
    let pixels = u64::from(source.effective_size.0) * u64::from(source.effective_size.1);
    pixels >= GPU_PREVIEW_MIN_PIXELS || (source.is_hdr() && hdr_headroom.is_some())
}

/// V4-13：一次风格候选确认的结算结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleCandidateOutcome {
    Applied { revision: u64 },
    Rejected { reason: String },
}

/// 风格候选确认结算记录；按原身份核对，不重复写历史。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleCandidateSettlement {
    pub activation_id: u64,
    pub token: u64,
    pub intent: u64,
    pub candidate: u64,
    pub outcome: StyleCandidateOutcome,
}

#[derive(Debug)]
pub struct EditorService {
    budget: Arc<ResourceBudget>,
    /// C32 D5 · 结构化账本事件日志：预算预留/拆借/归还与任务生命周期共用一份。
    ledger: Arc<LedgerLog>,
    /// C23 D3 · 只观测逐项绝对时钟事件（默认关闭）；与账本共进程、同单调原点族。
    observe: Arc<c23_observe::ObserveLog>,
    /// C32 · 三类正式工作统一准入：与 `budget` 共用同一账本，交互/交付/分析各有
    /// 独立有界工作位；重工作开始前在此取得凭证，排队不占工作位。
    scheduler: Arc<Scheduler>,
    cache: Mutex<WorkCache>,
    /// V3-01/T01：普通图曝光前线性底图缓存。键为 `base_develop_key`（不含 EV），
    /// 0 EV 工作图 = 底图 + 一次线性增益，故改曝光只 clone 底图施加增益，不重解码整图。
    /// 只服务普通图；与显影缓存共用 Work 分项预算，驻留上限同源，预算不足即降级到解码路径。
    base_cache: Mutex<WorkCache>,
    /// V3-01/T01：适窗曝光前底图缓存。键 = `base_develop_key` + 输出尺寸；值是已经
    /// 面积采样到适窗尺寸的 0 EV 线性图。纯曝光适窗拖动时每帧只 clone 这张小图并施加
    /// 一次增益，跳过对全尺寸工作图的 f64 面积累加（那是 119ms 的真正大头）。
    /// 只服务普通图纯曝光 Fit；其余路径原样执行。与其余缓存共用 Work 预算。
    fit_base_cache: Mutex<WorkCache>,
    /// V4-05：交互适窗候选的 GPU 逐像素链上下文（单会话复用一个尺寸的输入缓冲）。
    pointwise_gpu: pointwise_metal::PointwiseGpu,
    /// V4-5.5：预览 GPU 资源（常驻 f32 纹理 + Core Image→Metal 纹理 RAW 显影）。
    #[allow(dead_code, reason = "2.2–2.3 预览 GPU 链接入后读取")]
    preview_gpu: preview_metal::PreviewGpu,
    /// C31 目标块／前缀块复用缓存：与显影缓存分工，共用 Work 分项预算。
    /// 初始驻留上限取 `max_work_bytes` 的 1/8（D1），锁定实测配置后再定是否调整。
    block_cache: Mutex<block_cache::BlockCache>,
    faults: FaultInjector,
    state: Mutex<ServiceState>,
    preview: Mutex<PreviewGate>,
    export: Mutex<ExportGate>,
    /// V4-15/4：自动景深候选的临时深度与所见参数（只供预览，不写编辑）。
    photo_blur_candidate: Mutex<Option<photo_blur_candidate::PhotoBlurCandidateState>>,
    /// FIX10 · 换底草稿候选（只供预览与按呈现凭据采用，不改确认头）。
    background_candidate: Mutex<Option<background_candidate::BackgroundCandidateState>>,
    background_seq: AtomicU64,
    /// V4-24/3.1：生成候选的画布呈现槽（只供预览，不写编辑）。
    generative_present: Mutex<Option<generative::GenerativePresentSlot>>,
    /// V4-24/3.1：呈现代次计数；每次装配递增，旧预览帧按代次拒绝。
    generative_present_seq: AtomicU64,
    /// V4-24/3.3：采用提交后丢回执时的有界回放记录。
    generative_adopt_log: Mutex<Vec<generative::GenerativeAdoptSettlement>>,
    /// V4-15/4：按原事务身份可查的采用结算（有界）。
    photo_blur_adopt_log: Mutex<Vec<PhotoBlurAdoptSettlement>>,
    /// C11 唯一批次工作位：准备即占用，所有终态在此归还。
    batch: Mutex<Option<ActiveBatch>>,
    /// 已终态但保留冻结票的批次：只服务针对性重试。
    retired_batch: Mutex<Option<batch_export::RetiredBatch>>,
    last_batch: Mutex<Option<batch_export::ExportBatch>>,
    pub(crate) batch_seq: AtomicU64,
    /// FIX05 · 一次性确认清单、代次门与接纳核验位；不占批次工作位。
    manifest: Mutex<export_manifest::ManifestState>,
    queue_resume: Mutex<()>,
    output_review: Mutex<(u64, Option<export_preflight::PreparedExport>)>,
    /// V4-11：同一份计划的最近预检基线；用于标出单行修订或冲突变化。
    review_baselines: Mutex<std::collections::HashMap<String, export_preflight::ReviewBaseline>>,
    /// V4-11：确认标识 → 接纳状态（正在接纳/确定未接纳/已持久接纳）；支持重发与回执查询。
    accept_log: Mutex<std::collections::HashMap<u64, export_preflight::AcceptRecord>>,
    /// C27 D4：绑定迁移代次与已失效的旧绑定集合。清单发布、装批与当前／单张入槽
    /// 在最终点核对代次与旧绑定，旧票只认原冻结定位。
    binding_generation: AtomicU64,
    invalidated_bindings: Mutex<std::collections::HashSet<SourceBinding>>,
    /// C22 D4 · 统一退出意图；与出片接纳共用短仲裁。
    exit: Mutex<exit_flow::ExitState>,
    /// C29 · 备份／恢复与写入的短仲裁；确认头推进前领取许可，持到结算。
    backup_gate: backup::gate::WriteGate,
    /// C29 · 当前候选恢复票；取消、换选、过期与确认消费都由它仲裁。
    backup_ticket: Mutex<Option<backup::flow::RestoreTicket>>,
    /// V3-26 · 当前完整备份目录包恢复票；与单文件备份票分开仲裁。
    bundle_ticket: Mutex<Option<backup::bundle::restore::BundleTicket>>,
    /// V4-22 · 当前选择性恢复候选（已核对身份并落在私有暂存）；换选或关闭即释放暂存。
    selective_candidate: Mutex<Option<Box<backup::selective::OpenedCandidate>>>,
    selective_plan_ticket: Mutex<Option<Box<backup::selective::PlanTicket>>>,
    /// V4-03：日常自动副本的最近成功、最近失败与在途状态。
    auto_backup_status: Mutex<backup::rotation::AutoBackupStatus>,
    auto_backup_busy: AtomicBool,
    /// V4-02：最近一次启动／重新检查受阻的原因与涉及位置（未受阻为 None）。
    boot_block: Mutex<Option<backup::bundle::restore::BootBlock>>,
    /// V4-02：测试／诊断用的恢复中断点与故障注入；生产路径默认全空。
    restore_hooks: Mutex<backup::bundle::restore::RestoreHooks>,
    /// V4-02：测试／诊断用的排版核对写回前钩子（模拟确认与核对交错）；生产为 None。
    layout_reconcile_hook: Mutex<Option<ReconcileHook>>,
    /// V4-20 任务13：出片逐行派工前钩子（仅测试/诊断，用于模拟中途停止）。
    layout_dispatch_hook: Mutex<Option<ReconcileHook>>,
    /// FIX10：测试／诊断用的历史读盘前钩子（模拟读盘期间切图/切版/新确认）。
    history_read_hook: Mutex<Option<ReconcileHook>>,
    /// V4-21：按 `preview_key` 保留的服务端分享派生结果（有界 FIFO；发布与丢回执核对共用）。
    share_prepared: Mutex<std::collections::VecDeque<(String, crate::share_derive::SharePrepared)>>,
    /// V4-21：按稳定 key 保留的导入预检结果与操作记录（有界 FIFO）。
    share_import_prepared:
        Mutex<std::collections::VecDeque<(String, crate::share_import_v2::ImportPrecheckV2)>>,
    share_import_log:
        Mutex<std::collections::VecDeque<(String, crate::share_import_v2::ImportOutcomeV2)>>,
    /// V4-21：缓存偏好状态缓存（懒加载自数据根 storage-prefs.json；命令写穿落盘）。
    thumb_cache_prefs: Mutex<Option<crate::storage_inventory::StoragePrefs>>,
    /// V4-21：回收操作结果（按 `op_id` 去重，有界 FIFO）。
    reclaim_log:
        Mutex<std::collections::VecDeque<(String, crate::resource_reclaim::ReclaimOutcome)>>,
    trace: Arc<TraceLog>,
    /// 已接入的本机存档（`None` = 只读诊断路径）。
    archive: Mutex<Option<Arc<Archive>>>,
    /// 保存队列＋后台写入线程（任务 1.3）。
    queue: Arc<SaveQueue>,
    writer: Mutex<Option<SaveWorker>>,
    /// 保存线程写库前的可控闸门；产品路径无暂停，测试用来固定在途/待办时序。
    save_gate: Arc<SaveGate>,
    /// 用户已明确放弃待保存编辑：此后的离页请求一律放行，否则"放弃并继续"会被
    /// 自己刚清空的队列重新拦下（设计 §1）。
    leave_granted: AtomicBool,
    /// 接纳代次与临时组编号；只增不复用。
    activation_seq: AtomicU64,
    workspace_seq: AtomicU64,
    /// 一次只运行一个激活事务：排队中的重复切图在入口被拒。
    switching: AtomicBool,
    /// V4-04：选片标记提交与撤回的短提交区，与工作区替换和重连互斥。
    curation_commit: Mutex<()>,
    /// V4-09：组图草稿候选引用池（已验绑定、展示名与相对路径；保存前备图与提交复核共用）。
    photo_set_refs: Mutex<photo_set_flow::PhotoSetDraftRefs>,
    /// V4-09：组图成员精修打开意图代次；换组或关闭使尚未接纳的旧意图失效。
    photo_set_open_seq: AtomicU64,
    /// C10 同步批次：与激活门共用接纳边界，占用目标直到事务终态。
    sync: Mutex<Option<ActiveSync>>,
    /// 最近一批终态：让前端在占用释放后仍能读到真实结果。
    last_sync: Mutex<Option<crate::sync::SyncBatch>>,
    /// FIX09 T07：最近一批的冻结作业，供「重试未完成」按同一参考与选项重跑失败行。
    last_sync_job: Mutex<Option<crate::sync::SyncJob>>,
    sync_seq: AtomicU64,
    sync_preview: Mutex<Option<sync::PendingSyncPreview>>,
    sync_preview_intent: AtomicU64,
    /// V4-10/10：确认前已知标识的接纳状态机（预览／接纳中／已接纳／已完成／未接纳）。
    sync_admission: Mutex<sync::SyncAdmissions>,
    /// V4-10/13：撤回预查展示与待确认行凭据。
    sync_undo_preview: Mutex<Option<sync::PendingUndoPreview>>,
    sync_undo_seq: AtomicU64,
    /// V4-10/10 测试／诊断：接纳阶段暂停点（模拟确认与取消/查询交错；生产为 None）。
    sync_accept_hook: Mutex<Option<ReconcileHook>>,
    /// V4-10/12 测试／诊断：逐行结算后的暂停点（模拟部分成功后停止；生产为 None）。
    sync_row_hook: Mutex<Option<ReconcileHook>>,
    /// 试用令牌只增不复用。
    trial_seq: AtomicU64,
    /// UI02 参考小图的在途 IPC 租约：前端明确归还才释放。
    preset_thumbs: Mutex<std::collections::HashMap<u64, BudgetLease>>,
    preset_thumb_seq: AtomicU64,
    /// V4-13：风格目录当前照片小图的有界缓存、在途租约与同键合并锁。
    style_thumb_cache: Mutex<style_thumbnail::StyleThumbCache>,
    style_thumb_leases: Mutex<std::collections::HashMap<u64, BudgetLease>>,
    style_thumb_seq: AtomicU64,
    style_thumb_locks: Mutex<std::collections::HashMap<String, Arc<std::sync::Mutex<()>>>>,
    /// C31/T08：画布帧与比较帧的在途 IPC 租约。桌面桥在移交字节前按**请求身份**
    /// 登记，前端原始 invoke Promise 收全包后按同一身份归还；命令返回不等于已
    /// 消费（D3/R02）。key 带类型前缀，画布帧与比较帧不能互相释放。
    frame_leases: Mutex<std::collections::HashMap<String, BudgetLease>>,
    /// C32 D3/R07：帧传输的一次性 token 与登记时刻。同一 key 不可覆盖；ACK 与到期
    /// 在同一把锁下原子仲裁。租约仍由 `frame_leases` 持有到 ACK/隔离。
    frame_ledger: Mutex<frame_ledger::FrameAckLedger>,
    /// C31/T08：整帧从未应答时隔离本实例的新帧接纳。只置位不复位：
    /// 租约不靠超时归还，旧进程退出后由系统回收，新实例从干净状态启动。
    frame_quarantined: AtomicBool,
    /// V4-05：近期显式意图结算（原激活/会话/令牌/意图），有界保留，供回执丢失后的
    /// 按身份核对与安全重试；`unsettled` 可补齐发布但不重复入历史。
    settlements: Mutex<std::collections::VecDeque<IntentSettlement>>,
    /// FIX10：结构确认的意图回执（原激活/完整身份/请求摘要），供重复确认与丢回执回放。
    confirm_log: Mutex<std::collections::VecDeque<confirm::ConfirmSettlement>>,
    /// V4-13：风格候选确认结算记录（激活/令牌/意图/候选号），供丢回执后按原身份核对。
    style_settlements: Mutex<std::collections::VecDeque<StyleCandidateSettlement>>,
    /// V4-05 测试专用：模拟「账本已推进、确认快照发布失败」的次数（产品默认 0）。
    settle_publish_failures: AtomicUsize,
    /// V3-25 · 生成式处理运行时：凭据接口、传输与待确认代次；启动与开图不触发它。
    generative: Arc<Mutex<generative::GenerativeRuntime>>,
    /// C13 本机 LUT 库：接入存档后建立，孤立诊断路径下为空。
    lut: Mutex<Option<Arc<lut::LutLibrary>>>,
    /// V4-13：当前风格批量导入作业；后台线程逐文件提交与报告。
    style_import: Mutex<Option<Arc<style_import::StyleImportJob>>>,
    style_import_seq: AtomicU64,
    /// V4-13：档库挂载／切换代次；导入作业据此停止接纳剩余文件。
    archive_epoch: Arc<AtomicU64>,
    /// BR02 测试／C13 接线：外部输入提供者。产品构建没有安装者。
    external: Mutex<Option<ExternalBinder>>,
    /// 分配探针：只在真正要分配样点缓冲时递增。
    external_allocations: Arc<AtomicU64>,
    /// BR03 隔离测试接线：合成分析供应者。产品构建没有安装者。
    #[cfg(test)]
    analysis_provider: Mutex<Option<Arc<dyn AnalysisProvider>>>,
    /// C14 当前代次的人物候选集；确认提交成功后才转成存档对象。
    person_slot: Mutex<person::PersonSlot>,
    /// V4-17/3：人物部位派生的有界观测缓存（源/显影/供应者/本人覆盖/部位为键）。
    part_observations: Mutex<person_parts::PartObservationCache>,
    /// V4-17/4：人像临时范围暂存槽与采用结算（显式采用前不写档库）。
    portrait_stage: Mutex<portrait_range::PortraitStageState>,
    /// V4-17/8：快速精修采用结算（同请求幂等、丢回执核对）。
    quick_retouch_log: Mutex<quick_retouch::QuickRetouchLog>,
    /// C14 隔离测试接线：合成人物供应者；产品构建没有安装入口。
    person_provider: Mutex<Option<Arc<dyn person::PersonProvider>>>,
    /// C15 当前代次的皮肤候选集；确认提交后才转成档库中的不可变对象。
    skin_slot: Mutex<skin::SkinSlotState>,
    /// C15 隔离测试接线：合成皮肤供应者；产品路径只使用 Vision 适配。
    skin_provider: Mutex<Option<Arc<dyn skin::SkinProvider>>>,
    /// C18 当前代次的主体／天空候选集；确认提交后才转成档库中的不可变对象。
    auto_slot: Mutex<auto_mask::AutoSlot>,
    /// V3-14/2.2 当前代次的前景分离实例候选；命中确认后才转成档库对象。
    object_slot: Mutex<object_select::ObjectSlot>,
    /// V3-11 当前代次的固定范围候选；确认提交后才转成档库中的不可变对象。
    range_slot: Mutex<Option<manual_mask_range::RangeCandidate>>,
    /// V4-16：范围采用结算记录（原请求身份），供确认回执丢失后核对。
    range_adopt_log: Mutex<Vec<manual_mask_range::RangeAdoptSettlement>>,
    /// V4-16：当前范围候选计算的请求代次与活跃请求（取消/新请求可中止后台求值）。
    range_generation: AtomicU64,
    range_active: Mutex<Option<String>>,
    /// C18 隔离测试接线：产品路径只使用系统 Vision 与随包模型。
    auto_provider: Mutex<Option<Arc<dyn auto_mask::AutoProvider>>>,
    /// C21 当前代次的深度候选；确认提交后才转成档库中的不可变对象。
    depth_slot: Mutex<depth::DepthSlot>,
    /// C21 隔离测试接线：产品路径只使用随包 Core ML 深度模型。
    depth_provider: Mutex<Option<Arc<dyn depth::DepthProvider>>>,
    /// C17 当前代次的美妆候选集；确认提交后才转成档库中的不可变对象。
    makeup_slot: Mutex<makeup::MakeupSlotState>,
    /// C17 隔离测试接线：合成美妆供应者；产品路径只使用 Vision 适配。
    makeup_provider: Mutex<Option<Arc<dyn makeup::MakeupProvider>>>,
    /// C16 当前代次的形变候选集；确认提交后才转成档库中的不可变对象。
    warp_slot: Mutex<crate::warp::WarpSlotState>,
    /// C16 隔离测试接线：合成形变供应者；产品路径只使用 Vision 适配。
    warp_provider: Mutex<Option<crate::warp_analysis::SharedWarpProvider>>,
    /// C19 合成素材提供者；产品路径按档库与本机定位，测试注入隔离实现。
    composition_provider: Mutex<Option<Arc<dyn compositing::CompositionAssetProvider>>>,
    /// C26 同图比较会话：只持有不可变快照与独立侧别意图。
    compare: Mutex<Option<compare_flow::CompareState>>,
    /// V3-20 参考图会话：外部只读文件 + 基线快照 + 缓存线性帧；与编辑状态分离。
    reference: Mutex<Option<reference_flow::ReferenceState>>,
    /// V4-14/10：有界单槽临时参考，首帧解码成功前不替换当前参考。
    reference_pending: Mutex<Option<reference_flow::ReferenceState>>,
    /// V3-20 参考会话单调 id。
    reference_seq: AtomicU64,
    /// C28 辅助选片运行时：只读检查的状态门、意图水位与取消信号；与编辑状态分离。
    culling: Mutex<culling::CullingRuntime>,
    /// V3-13/R4：模型生效代次与未确认候选身份。
    model_runtime: Mutex<local_models_flow::ModelRuntime>,
    /// V3-27：应用数据根（系统分配）；完整备份恢复在未接库时也据此定位工作区。
    data_root: Mutex<Option<PathBuf>>,
    /// V3-27：Core Text 辅助程序显式注入（测试／诊断）；空时按随包资源解析。
    coretext_bin: Mutex<Option<std::path::PathBuf>>,
    /// V3-27：排版整幅出片的逐票串行执行锁。
    layout_export_lock: Mutex<()>,
    /// C32 D4：发布尝试键的进程内单调源，与时间组合成跨重启不复用键。
    publish_seq: AtomicU64,
    /// FIX03 隔离测试接线：出片相位握手。产品构建没有安装者。
    #[cfg(test)]
    export_probe: Mutex<export_probe::ExportProbeSlot>,
    /// 仅调试构建开放：让屏障测试停在「开始已校验、尚未安装候选」之间。
    #[cfg(debug_assertions)]
    trial_barrier: Mutex<Option<std::sync::Arc<std::sync::Barrier>>>,
    #[cfg(debug_assertions)]
    trial_resume_barrier: Mutex<Option<std::sync::Arc<std::sync::Barrier>>>,
    #[cfg(debug_assertions)]
    trial_apply_barrier: Mutex<Option<std::sync::Arc<std::sync::Barrier>>>,
    #[cfg(debug_assertions)]
    trial_apply_resume_barrier: Mutex<Option<std::sync::Arc<std::sync::Barrier>>>,
}

/// V4-02 · 本机上次确认的日常导出目录（本机偏好，不随完整备份迁移，也不作为迁移授权）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDirectoryDefault {
    pub path: String,
    pub available: bool,
    /// V4-11：规范路径 + 卷/目录身份（dev:ino）；仅有路径的旧偏好为 `None`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// V4-11：记录的目录身份是否与当前同路径目录一致；旧偏好或换绑为 false。
    pub identity_matches: bool,
}

/// V4-11：计算规范路径与卷/目录身份（dev:ino），供导出计划与队列复核同路径换绑。
pub(crate) fn directory_identity(path: &Path) -> Result<(PathBuf, String), ServiceError> {
    use std::os::unix::fs::MetadataExt as _;
    let canonical = std::fs::canonicalize(path)
        .map_err(|_| ServiceError::Fault("export_directory.unavailable"))?;
    let meta = std::fs::metadata(&canonical)
        .map_err(|_| ServiceError::Fault("export_directory.unavailable"))?;
    if !meta.is_dir() {
        return Err(ServiceError::Fault("export_directory.unavailable"));
    }
    let canonical_text = canonical.to_string_lossy().to_string();
    let identity = format!("{canonical_text}:{}:{}", meta.dev(), meta.ino());
    Ok((canonical, identity))
}

impl EditorService {
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(BudgetConfig::default(), FaultInjector::none())
    }

    #[must_use]
    pub fn with_config(config: BudgetConfig, faults: FaultInjector) -> Self {
        Self::with_config_and_observe(config, faults, None)
    }

    /// C23 D3：带显式逐项观测开关的构造（默认配置、无故障注入）。
    /// 集成测试用它避免进程级 `set_var` 的并行竞争；产品路径走 [`Self::new`]。
    #[must_use]
    pub fn with_observe(observe_enabled: bool) -> Self {
        Self::with_config_and_observe(
            BudgetConfig::default(),
            FaultInjector::none(),
            Some(observe_enabled),
        )
    }

    /// 带显式逐项观测开关与配置／故障注入的构造。`None` 走环境变量门控。
    #[must_use]
    #[allow(clippy::too_many_lines, reason = "集中初始化服务字段与预算配置")]
    pub fn with_config_and_observe(
        config: BudgetConfig,
        faults: FaultInjector,
        observe_enabled: Option<bool>,
    ) -> Self {
        let config = faults.budget_override.unwrap_or(config);
        let ledger = Arc::new(LedgerLog::new());
        let observe_enabled = observe_enabled
            .unwrap_or_else(|| std::env::var("LUMICRAFT_C23_TRACE").as_deref() == Ok("1"));
        let observe = Arc::new(c23_observe::ObserveLog::new(observe_enabled));
        let budget = Arc::new(ResourceBudget::new(config).with_ledger(Arc::clone(&ledger)));
        // C23 T05/Q-009：真实额度下显影工作图缓存驻留上限收至 1/3（≈366 MB，
        // 容纳一张 RAW 330 MB），给"在途工作图 + 执行块"留 Work 余量，避免
        // execute.block 被纯驻留条目挤到 99.9% 而 squeeze。小额度（诊断/单测，
        // < 512 MB）保持全额，避免连一张工作图都放不下而改变其测试前提。
        // 只动驻留上限，不改 develop_key/显影参数/精度/输出。
        let cache_bytes = if config.max_work_bytes >= 512 * 1024 * 1024 {
            config.max_work_bytes / 3
        } else {
            config.max_work_bytes
        };
        let block_cache_bytes = config.max_work_bytes / 8;
        // 曝光前底图（base_cache）必须能驻留「一张最大工作图」：它一旦因单张超过
        // 驻留上限被 register 跳过，快路径就每帧失效、退回整图解码（实测一张
        // 4020×6028 竖图工作图 388MB > 366MB 时连续拖动从 9ms 劣化到 1.2s）。
        // 三个缓存共享同一 Work 预算，真实内存由 try_acquire 兜底；这里只放宽
        // base_cache 的**登记**上限，允许单张超额驻留，不突破总预算。
        let base_cache_bytes = config.max_work_bytes;
        Self {
            cache: Mutex::new(WorkCache::new(&budget, cache_bytes)),
            base_cache: Mutex::new(WorkCache::new(&budget, base_cache_bytes)),
            fit_base_cache: Mutex::new(WorkCache::new(&budget, cache_bytes)),
            pointwise_gpu: pointwise_metal::PointwiseGpu::new(),
            preview_gpu: preview_metal::PreviewGpu::with_budget(Arc::clone(&budget)),
            block_cache: Mutex::new(block_cache::BlockCache::new(&budget, block_cache_bytes)),
            scheduler: Arc::new(Scheduler::new(Arc::clone(&budget))),
            ledger,
            observe,
            budget,
            faults,
            state: Mutex::new(ServiceState::default()),
            preview: Mutex::new(PreviewGate::new()),
            export: Mutex::new(ExportGate::new()),
            photo_blur_candidate: Mutex::new(None),
            background_candidate: Mutex::new(None),
            background_seq: AtomicU64::new(1),
            generative_present: Mutex::new(None),
            generative_present_seq: AtomicU64::new(0),
            generative_adopt_log: Mutex::new(Vec::new()),
            photo_blur_adopt_log: Mutex::new(Vec::new()),
            batch: Mutex::new(None),
            retired_batch: Mutex::new(None),
            last_batch: Mutex::new(None),
            batch_seq: AtomicU64::new(1),
            manifest: Mutex::new(export_manifest::ManifestState::default()),
            queue_resume: Mutex::default(),
            output_review: Mutex::default(),
            review_baselines: Mutex::default(),
            accept_log: Mutex::default(),
            binding_generation: AtomicU64::new(1),
            invalidated_bindings: Mutex::new(std::collections::HashSet::new()),
            exit: Mutex::new(exit_flow::ExitState::default()),
            backup_gate: backup::gate::WriteGate::new(),
            backup_ticket: Mutex::new(None),
            bundle_ticket: Mutex::new(None),
            selective_candidate: Mutex::new(None),
            selective_plan_ticket: Mutex::new(None),
            auto_backup_status: Mutex::new(backup::rotation::AutoBackupStatus::default()),
            auto_backup_busy: AtomicBool::new(false),
            boot_block: Mutex::new(None),
            restore_hooks: Mutex::new(backup::bundle::restore::RestoreHooks::default()),
            layout_reconcile_hook: Mutex::new(None),
            layout_dispatch_hook: Mutex::new(None),
            history_read_hook: Mutex::new(None),
            share_prepared: Mutex::new(std::collections::VecDeque::new()),
            share_import_prepared: Mutex::new(std::collections::VecDeque::new()),
            share_import_log: Mutex::new(std::collections::VecDeque::new()),
            thumb_cache_prefs: Mutex::new(None),
            reclaim_log: Mutex::new(std::collections::VecDeque::new()),
            trace: Arc::new(TraceLog::new()),
            archive: Mutex::new(None),
            queue: Arc::new(SaveQueue::new()),
            writer: Mutex::new(None),
            save_gate: Arc::new(SaveGate::new()),
            leave_granted: AtomicBool::new(false),
            activation_seq: AtomicU64::new(1),
            workspace_seq: AtomicU64::new(1),
            switching: AtomicBool::new(false),
            curation_commit: Mutex::default(),
            photo_set_refs: Mutex::new(photo_set_flow::PhotoSetDraftRefs::default()),
            photo_set_open_seq: AtomicU64::new(1),
            sync: Mutex::new(None),
            last_sync: Mutex::new(None),
            last_sync_job: Mutex::new(None),
            sync_seq: AtomicU64::new(1),
            sync_preview: Mutex::new(None),
            sync_preview_intent: AtomicU64::new(0),
            sync_admission: Mutex::new(sync::SyncAdmissions::default()),
            sync_undo_preview: Mutex::new(None),
            sync_undo_seq: AtomicU64::new(0),
            sync_accept_hook: Mutex::new(None),
            sync_row_hook: Mutex::new(None),
            trial_seq: AtomicU64::new(1),
            style_import: Mutex::new(None),
            style_import_seq: AtomicU64::new(1),
            archive_epoch: Arc::new(AtomicU64::new(0)),
            preset_thumbs: Mutex::new(std::collections::HashMap::new()),
            preset_thumb_seq: AtomicU64::new(1),
            style_thumb_cache: Mutex::new(style_thumbnail::StyleThumbCache::default()),
            style_thumb_leases: Mutex::new(std::collections::HashMap::new()),
            style_thumb_seq: AtomicU64::new(1),
            style_thumb_locks: Mutex::new(std::collections::HashMap::new()),
            frame_leases: Mutex::new(std::collections::HashMap::new()),
            frame_ledger: Mutex::new(frame_ledger::FrameAckLedger::new()),
            frame_quarantined: AtomicBool::new(false),
            settlements: Mutex::new(std::collections::VecDeque::new()),
            confirm_log: Mutex::new(std::collections::VecDeque::new()),
            style_settlements: Mutex::new(std::collections::VecDeque::new()),
            settle_publish_failures: AtomicUsize::new(0),
            generative: Arc::new(Mutex::new(generative::GenerativeRuntime::default())),
            lut: Mutex::new(None),
            external: Mutex::new(None),
            external_allocations: Arc::new(AtomicU64::new(0)),
            compare: Mutex::new(None),
            reference: Mutex::new(None),
            reference_pending: Mutex::new(None),
            reference_seq: AtomicU64::new(1),
            culling: Mutex::new(culling::CullingRuntime::default()),
            model_runtime: Mutex::new(local_models_flow::ModelRuntime::default()),
            data_root: Mutex::new(None),
            coretext_bin: Mutex::new(None),
            layout_export_lock: Mutex::new(()),
            #[cfg(test)]
            analysis_provider: Mutex::new(None),
            person_slot: Mutex::new(person::PersonSlot::default()),
            part_observations: Mutex::new(person_parts::PartObservationCache::default()),
            portrait_stage: Mutex::new(portrait_range::PortraitStageState::default()),
            quick_retouch_log: quick_retouch::new_quick_retouch_log(),
            person_provider: Mutex::new(None),
            skin_slot: Mutex::new(skin::SkinSlotState::default()),
            skin_provider: Mutex::new(None),
            auto_slot: Mutex::new(auto_mask::AutoSlot::default()),
            object_slot: Mutex::new(object_select::ObjectSlot::default()),
            range_slot: Mutex::new(None),
            range_adopt_log: Mutex::new(Vec::new()),
            range_generation: AtomicU64::new(0),
            range_active: Mutex::new(None),
            auto_provider: Mutex::new(None),
            depth_slot: Mutex::new(depth::DepthSlot::default()),
            depth_provider: Mutex::new(None),
            makeup_slot: Mutex::new(makeup::MakeupSlotState::default()),
            makeup_provider: Mutex::new(None),
            warp_slot: Mutex::new(crate::warp::WarpSlotState::default()),
            warp_provider: Mutex::new(None),
            composition_provider: Mutex::new(None),
            publish_seq: AtomicU64::new(1),
            #[cfg(test)]
            export_probe: Mutex::new(export_probe::ExportProbeSlot::default()),
            #[cfg(debug_assertions)]
            trial_barrier: Mutex::new(None),
            #[cfg(debug_assertions)]
            trial_resume_barrier: Mutex::new(None),
            #[cfg(debug_assertions)]
            trial_apply_barrier: Mutex::new(None),
            #[cfg(debug_assertions)]
            trial_apply_resume_barrier: Mutex::new(None),
        }
    }

    #[must_use]
    pub const fn budget(&self) -> &Arc<ResourceBudget> {
        &self.budget
    }

    /// C32 · 为三类正式工作之一请求准入凭证。重工作开始前调用，凭证离开作用域
    /// 归还工作位与预留；排队不占工作位（D1/D2）。
    ///
    /// `demand` 是一次执行同时需要的分项额度；`key` 用于同类 Latest 合并。
    ///
    /// # Errors
    ///
    /// 队列满、单项硬超限、等待超时、取消或锁损坏。
    pub fn admit_task(
        &self,
        class: TaskClass,
        key: impl Into<String>,
        demand: Vec<(BudgetKind, u64)>,
        priority: TaskPriority,
        timeout: std::time::Duration,
    ) -> Result<TaskPermit, ServiceError> {
        self.scheduler.admit(class, key, demand, priority, timeout)
    }

    /// C32 · 一次显影工作图的冷路径峰值：工作图 +（普通图的）原生样本。
    /// 与 `working_for_with` 的实际分配口径一致，用于准入预留，不高估也不漏项。
    ///
    /// # Errors
    ///
    /// 尺寸非法或算术溢出。
    pub fn work_peak_bytes(&self, source: &SourceRef) -> Result<u64, ServiceError> {
        let needed =
            ResourceBudget::estimate_work_bytes(source.effective_size.0, source.effective_size.1)?;
        let samples = if source.source_kind() == lumicraft_core::SourceKind::Ordinary {
            u64::from(source.effective_size.0)
                .checked_mul(u64::from(source.effective_size.1))
                .and_then(|p| p.checked_mul(if source.is_hdr() { 32 } else { 8 }))
                .ok_or(ServiceError::Budget("work_overflow"))?
        } else {
            0
        };
        needed
            .checked_add(samples)
            .ok_or(ServiceError::Budget("work_overflow"))
    }

    #[must_use]
    pub const fn scheduler(&self) -> &Arc<Scheduler> {
        &self.scheduler
    }

    /// C32-04：账本事件日志的只读引用，供核对阶段、短峰、退租与缺段。
    #[must_use]
    pub const fn ledger(&self) -> &Arc<LedgerLog> {
        &self.ledger
    }

    /// C23 D3：逐项绝对时钟事件日志的只读引用（默认关闭）。
    #[must_use]
    pub const fn observe_log(&self) -> &Arc<c23_observe::ObserveLog> {
        &self.observe
    }

    /// FIX03 隔离测试：安装相位握手探针。产品构建没有这个方法。
    #[cfg(test)]
    pub(crate) fn install_export_probe_for_test(
        &self,
        probe: Arc<export_probe::ExportProbe>,
    ) -> Result<(), ServiceError> {
        *lock(&self.export_probe)? = export_probe::ExportProbeSlot(Some(probe));
        Ok(())
    }

    /// 在既有取消／重试边界短暂停住；未装探针时立即返回。
    #[cfg(test)]
    pub(crate) fn probe_wait(&self, point: export_probe::ExportProbePoint) {
        if let Ok(slot) = lock(&self.export_probe) {
            slot.wait(point);
        }
    }

    /// 安装外部输入提供者。当前只有隔离测试接线会调用；产品没有入口。
    pub fn set_external_provider_for_test(&self, provider: Arc<dyn external::ExternalProvider>) {
        if let Ok(mut slot) = self.external.lock() {
            *slot = Some(ExternalBinder::new(
                Arc::clone(&self.budget),
                provider,
                Arc::clone(&self.external_allocations),
            ));
        }
    }

    /// 实际分配探针的累计次数；额度拒绝前不应递增。
    #[must_use]
    pub fn external_allocations(&self) -> u64 {
        self.external_allocations.load(Ordering::SeqCst)
    }

    /// 从**同一把 state 锁里的**会话与确认账本导出分析输入键。
    /// 不读异步发布的 `committed` 镜像，也不看草稿、视口或修订号。
    #[cfg(test)]
    fn analysis_key_locked(
        service: &EditorService,
        state: &ServiceState,
    ) -> Option<lumicraft_core::AnalysisRequestKey> {
        let provider = {
            let slot = lock(&service.analysis_provider).ok()?;
            Arc::clone(slot.as_ref()?)
        };
        let session = state.session.as_ref()?;
        let ledger = state.ledger.as_ref()?;
        let snapshot = lumicraft_io::snapshot_with_document(
            &session.source,
            ledger.confirmed(),
            ledger.revision(),
        );
        if snapshot.validate_params().is_err() {
            return None;
        }
        Some(analysis::canonical_request(
            snapshot.source.as_hex(),
            &snapshot.develop_key(),
            session.source.effective_size,
            &provider.version(),
        ))
    }

    #[cfg(not(test))]
    fn analysis_key_locked(
        _service: &EditorService,
        _state: &ServiceState,
    ) -> Option<lumicraft_core::AnalysisRequestKey> {
        None
    }

    /// 每个真实账本写点在同一把锁内调用。键或激活真变了才推进分析代次并清可见结果，
    /// 不等 `publish_committed`，因此镜像尚未发布的那段窗口也不会安装旧回执。
    pub(crate) fn analysis_invalidate_locked(&self, state: &mut ServiceState) {
        self.drop_stale_warp_candidate(state);
        self.drop_stale_makeup_candidate(state);
        let activation = state.activation_id;
        match Self::analysis_key_locked(self, state) {
            Some(key) => state.analysis.invalidate(Some(&key), activation),
            None => state.analysis.reset(),
        }
    }

    /// BR03 隔离测试：装入合成供应者，并在同一权威边界让旧结果失效。
    #[cfg(test)]
    pub(crate) fn install_analysis_provider_for_test(
        &self,
        provider: Arc<dyn AnalysisProvider>,
    ) -> Result<(), ServiceError> {
        let mut state = lock(&self.state)?;
        *lock(&self.analysis_provider)? = Some(provider);
        self.analysis_invalidate_locked(&mut state);
        Ok(())
    }

    /// 登记一次分析请求；同键就绪直接复用，同键在途只回报同一张票。
    #[cfg(test)]
    pub(crate) fn request_analysis_for_test(&self) -> Result<AnalysisDecision, ServiceError> {
        let mut state = lock(&self.state)?;
        let key = Self::analysis_key_locked(self, &state)
            .ok_or(ServiceError::Fault("analysis.provider"))?;
        let activation = state.activation_id;
        Ok(state.analysis.request(key, activation))
    }

    /// 锁外跑合成分析：先按声明核算并租好缓冲，供应者只填服务给的有限空间；
    /// 回到同一接纳边界安装，迟到回执不会越过当前代次。
    #[cfg(test)]
    pub(crate) fn run_analysis_for_test(
        &self,
        ticket: &AnalysisTicket,
    ) -> Result<(), ServiceError> {
        let provider = {
            let slot = lock(&self.analysis_provider)?;
            slot.as_ref()
                .map(Arc::clone)
                .ok_or(ServiceError::Fault("analysis.provider"))?
        };
        let (session, snapshot) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            (session, snapshot)
        };
        let bytes = session.verified()?;
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full)?;
        let working = self.working_for(&session.source, &bytes, &plan)?;
        if (working.image.width(), working.image.height()) != ticket.key.source_size {
            return self.analysis_fail_for_test(ticket, "analysis.source_size");
        }
        let declared = match provider.declare(&ticket.key) {
            Ok(declared) => declared,
            Err(error) => return self.analysis_fail_for_test(ticket, &error.stable_code()),
        };
        let needed = match declared.validate(ticket.key.source_size) {
            Ok(needed) => needed,
            Err(error) => return self.analysis_fail_for_test(ticket, &error.stable_code()),
        };
        let lease = match self.budget.try_acquire(BudgetKind::Work, needed) {
            Ok(lease) => Arc::new(lease),
            Err(error) => return self.analysis_fail_for_test(ticket, &error.stable_code()),
        };
        let count =
            usize::try_from(needed / u64::try_from(std::mem::size_of::<f32>()).unwrap_or(4))
                .map_err(|_| ServiceError::Budget("analysis_overflow"))?;
        let mut samples = vec![0.0f32; count];
        if let Err(error) = provider.fill(&ticket.key, &mut samples) {
            return self.analysis_fail_for_test(ticket, &error.stable_code());
        }
        let coverage = match lumicraft_core::CoverageMap::new(
            ticket.key.clone(),
            declared.width,
            declared.height,
            declared.rect,
            samples.into(),
        ) {
            Ok(coverage) => coverage,
            Err(error) => {
                return self.analysis_fail_for_test(ticket, &error.to_string());
            }
        };
        let mut state = lock(&self.state)?;
        let _ = state.analysis.install(ticket, Ok((coverage, lease)));
        Ok(())
    }

    #[cfg(test)]
    fn analysis_fail_for_test(
        &self,
        ticket: &AnalysisTicket,
        code: &str,
    ) -> Result<(), ServiceError> {
        let mut state = lock(&self.state)?;
        let _ = state.analysis.install(ticket, Err(code.to_string()));
        Ok(())
    }

    /// 在同一状态边界核对待消费的票、冻结实际消费快照与期望键；不符只拒绝这一次，
    /// 不清掉仍对应确认态的分析。编译和执行在锁外，按既有帧门复核接纳代次。
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    #[allow(
        clippy::needless_pass_by_value,
        reason = "测试入口保持按值传入观察配方，兼容既有调用方"
    )]
    pub(crate) fn consume_analysis_for_test(
        &self,
        ticket: &AnalysisTicket,
        seq: u64,
        viewport: ViewportSignature,
        target: RenderTarget,
        observation: Observation,
    ) -> Result<PreviewDecision, ServiceError> {
        let (session, ready, view, edit, snapshot) = {
            let state = lock(&self.state)?;
            let ready = state
                .analysis
                .ready
                .as_ref()
                .ok_or(ServiceError::Stale("analysis.ready"))?
                .clone();
            if ready.activation != ticket.activation || ready.generation != ticket.generation {
                return Err(ServiceError::Stale("analysis.generation"));
            }
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let candidate = state.trial.as_ref().map_or_else(
                || ledger.candidate().clone(),
                |trial| trial.document.clone(),
            );
            let observed = observed_document(&candidate, &observation);
            let snapshot =
                lumicraft_io::snapshot_with_document(&session.source, &observed, ledger.revision());
            (
                session,
                ready,
                state.view_generation,
                ledger.render_generation(),
                snapshot,
            )
        };
        let provider_version = {
            let slot = lock(&self.analysis_provider)?;
            slot.as_ref()
                .ok_or(ServiceError::Fault("analysis.provider"))?
                .version()
        };
        let expected = analysis::canonical_request(
            snapshot.source.as_hex(),
            &snapshot.develop_key(),
            session.source.effective_size,
            &provider_version,
        );
        if expected != ticket.key {
            return Err(ServiceError::Stale("analysis.input"));
        }
        let plan =
            RenderPlan::compile_with_analysis(&snapshot, target, &[], &expected, &ready.binding)?;
        let identity = PreviewIdentity {
            source_id: session.source.log_label(),
            view_generation: view,
            viewport,
            edit_generation: edit,
            gesture: None,
            observation: Observation::After.identity_key(),
        };
        let mut gate = lock(&self.preview)?;
        gate.observe(identity.clone());
        gate.request(
            identity,
            seq,
            plan.plan_id,
            target,
            snapshot,
            Vec::new(),
            Some((ticket.generation, Arc::clone(&ready.lease))),
            Some(ready.binding),
        )
    }

    fn external_binder(&self) -> Option<ExternalBinder> {
        lock(&self.external).ok()?.clone()
    }

    #[must_use]
    pub(crate) fn capture_external(&self, snapshot: &ImagingSnapshot) -> ImagingSnapshot {
        self.external_binder()
            .map_or_else(|| snapshot.clone(), |binder| binder.capture(snapshot))
    }

    /// 按原票引用重新准备绑定值；终态重试的锁外核验段调用。
    pub(crate) fn prepare_external(
        &self,
        refs: &[ExternalRef],
    ) -> Result<Vec<Arc<BoundInput>>, ServiceError> {
        match self.external_binder() {
            Some(binder) => binder.prepare(refs),
            None if refs.is_empty() => Ok(Vec::new()),
            None => Err(ServiceError::External("provider_missing".to_string())),
        }
    }

    #[must_use]
    pub const fn trace(&self) -> &Arc<TraceLog> {
        &self.trace
    }

    #[must_use]
    pub fn trace_events(&self) -> Vec<TraceEvent> {
        self.trace.events()
    }

    /// C23 D4 · Q-009：一次 Work 申请被拒后记下申请点（站点、请求／在用／上限、稳定码）。
    /// 只在失败路径调用，成功时零开销；详情是受控值，无路径／像素。
    fn emit_work_reject(&self, site: &'static str, bytes: u64, error: &ServiceError) {
        let snap = self.budget.snapshot();
        let detail = work_reject_detail(
            site,
            bytes,
            snap.work,
            self.budget.limit(BudgetKind::Work),
            &error.stable_code(),
        );
        self.trace
            .emit("work.reject", TraceContext::source("budget"), 0, &detail);
    }

    #[must_use]
    pub fn trace_summary(&self) -> Vec<TraceSummary> {
        self.trace.summary()
    }

    /// 5.1：写草稿参数（C03 兼容入口）。表外 key、越界、非有限和 RAW 专用参数落到
    /// 普通图都在这里被拒。写进的是**当前隐式手势**的草稿，因此与新手势入口共用一套
    /// 修订与历史语义，不会出现两条写入路径各自的"提交"规则。
    ///
    /// # Errors
    ///
    /// 没有会话、未知 key、值不合法或不适用。
    pub fn set_param(&self, key: &str, value: ParamValue) -> Result<(), ServiceError> {
        self.invalidate_trial();
        let mut state = lock(&self.state)?;
        let kind = state
            .session
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .source
            .source_kind();
        let spec = lumicraft_core::spec_for_str(key).ok_or_else(|| {
            ServiceError::Plan(lumicraft_core::PlanError::UnknownParameter(key.to_string()))
        })?;
        spec.validate(&value, kind)
            .map_err(|e| lumicraft_io::error::param_error(&e))?;
        let patch = EditPatch::Global {
            key: spec.key.as_str().to_string(),
            value,
        };
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let draft = ledger.apply_implicit(&[patch])?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// V3-11：设置命名蒙版段（命名、启停、删除、复制与组件编辑由调用方构造整段提交）。
    /// 段的版本/几何/参数在账本落地前严格校验，中性段归一为缺段。
    ///
    /// # Errors
    ///
    /// 无会话、坏段（未知版本/重复 ID/几何越界/参数越界）或账本拒绝时返回对应错误。
    pub fn set_manual_masks(
        &self,
        segment: Option<lumicraft_core::ManualMaskSegment>,
    ) -> Result<(), ServiceError> {
        self.invalidate_trial();
        let mut state = lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let draft = ledger.apply_implicit(&[EditPatch::ManualMasks(segment)])?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// V3-12：设置取样修复段（新建、换源、移动、启停、删除与兼容转换由调用方构造整段提交）。
    /// 段的版本/几何/参数在账本落地前严格校验，空段归一为缺段；首次写入会把旧圆点按原序收进段首。
    ///
    /// # Errors
    ///
    /// 无会话、坏段（未知版本/重复 ID/形状不匹配/几何越界）或账本拒绝时返回对应错误。
    pub fn set_sampled_repairs(
        &self,
        segment: Option<lumicraft_core::SampledRepairSegment>,
    ) -> Result<(), ServiceError> {
        self.invalidate_trial();
        let mut state = lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let draft = ledger.apply_implicit(&[EditPatch::SampledRepairs(segment)])?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// V3-04：设置 RAW 显影段的手动覆盖（基础恢复/降噪/锐化 + 镜头/暗角/紫边）。
    ///
    /// 逐片初值由服务从当前会话的解码器回读后锁定，前端只提交覆盖意图：
    /// 若该版本已有段则沿用其初值（起点不漂移），否则新建段并写入回读初值。
    /// 覆盖经账本草稿走同一套确认/撤销路径；坏值（未知段版本/越界强度）不落地。
    ///
    /// # Errors
    ///
    /// 无会话、源不是 RAW、源未带显影能力、值越界或账本拒绝时返回对应错误。
    pub fn set_raw_develop(
        &self,
        overrides: lumicraft_core::RawOverrides,
        lens: lumicraft_core::LensManuals,
    ) -> Result<(), ServiceError> {
        use lumicraft_core::RawDevelopSegment;
        self.invalidate_trial();
        let mut state = lock(&self.state)?;
        // 先克隆出 RAW 诊断信息再取 ledger 可变借用，避免同一次 state 借用的别名冲突。
        let raw = state
            .session
            .as_ref()
            .ok_or(ServiceError::NoSession)?
            .source
            .raw
            .clone()
            .ok_or(ServiceError::Fault("raw_develop.not_raw"))?;
        let caps = raw.develop_caps;

        // 起点锁定：已有段沿用其 baseline，避免重开后系统默认值变化导致起点漂移。
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        let baseline = ledger.confirmed().raw_develop.as_ref().map_or_else(
            || lumicraft_core::RawBaseline {
                version: lumicraft_core::RAW_DEVELOP_SEGMENT_VERSION,
                decoder_id: format!("{}|{}", raw.uti, raw.decoder_version),
                wb_basis: raw.wb_basis,
                neutral_temperature: raw.neutral.temperature,
                neutral_tint: raw.neutral.tint,
                highlight_recovery: caps.highlight_recovery_default,
                luminance_denoise: caps.luminance_denoise_default,
                color_denoise: caps.color_denoise_default,
                sharpen: caps.sharpen_default,
                lens_state: caps.lens_correction_state,
            },
            |seg| seg.baseline.clone(),
        );

        // 只保留与继承值不同的覆盖；等值写法归一后不制造假修订。
        let segment = RawDevelopSegment {
            version: lumicraft_core::RAW_DEVELOP_SEGMENT_VERSION,
            baseline,
            overrides,
            lens,
        }
        .normalized();
        segment
            .validate()
            .map_err(|_| ServiceError::Fault("raw_develop.invalid"))?;

        // V3-04/2.4：畸变会移动画面内容，Apple 未给出可换算的坐标映射。
        // 若本版已有依赖源位置的编辑（修补点/局部/形变/精修/美妆/合成/虚化/裁框），
        // 切换畸变会让落点错位——按 design 限制这次切换，提示从原片另建版本先校正。
        let before = ledger
            .confirmed()
            .raw_develop
            .as_ref()
            .is_some_and(|seg| seg.effective().distortion_correction);
        let after = segment.effective().distortion_correction;
        if before != after && has_position_bound_edits(ledger.confirmed()) {
            return Err(ServiceError::Fault(
                "raw_develop.distortion_conflicts_with_edits",
            ));
        }

        let patch = EditPatch::RawDevelop(Some(segment));
        let draft = ledger.apply_implicit(&[patch])?;
        state.draft = draft.global.clone();
        Ok(())
    }

    /// V4-5.5/3.2：RAW 显影滑杆手势草稿；参数与校验同 [`Self::set_raw_develop`]，
    /// 拖动期间不推进修订，松手后由 `draft_commit` 一次确认。
    ///
    /// # Errors
    ///
    /// 无会话、非 RAW、坏段、畸变冲突、冻结或令牌失效。
    pub fn draft_raw_develop(
        &self,
        token: crate::gesture::GestureToken,
        overrides: lumicraft_core::RawOverrides,
        lens: lumicraft_core::LensManuals,
    ) -> Result<EditDocument, ServiceError> {
        use lumicraft_core::RawDevelopSegment;
        self.invalidate_trial();
        let draft = {
            let mut state = lock(&self.state)?;
            let raw = state
                .session
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .source
                .raw
                .clone()
                .ok_or(ServiceError::Fault("raw_develop.not_raw"))?;
            let caps = raw.develop_caps;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let baseline = ledger.confirmed().raw_develop.as_ref().map_or_else(
                || lumicraft_core::RawBaseline {
                    version: lumicraft_core::RAW_DEVELOP_SEGMENT_VERSION,
                    decoder_id: format!("{}|{}", raw.uti, raw.decoder_version),
                    wb_basis: raw.wb_basis,
                    neutral_temperature: raw.neutral.temperature,
                    neutral_tint: raw.neutral.tint,
                    highlight_recovery: caps.highlight_recovery_default,
                    luminance_denoise: caps.luminance_denoise_default,
                    color_denoise: caps.color_denoise_default,
                    sharpen: caps.sharpen_default,
                    lens_state: caps.lens_correction_state,
                },
                |seg| seg.baseline.clone(),
            );
            let segment = RawDevelopSegment {
                version: lumicraft_core::RAW_DEVELOP_SEGMENT_VERSION,
                baseline,
                overrides,
                lens,
            }
            .normalized();
            segment
                .validate()
                .map_err(|_| ServiceError::Fault("raw_develop.invalid"))?;
            let before = ledger
                .confirmed()
                .raw_develop
                .as_ref()
                .is_some_and(|seg| seg.effective().distortion_correction);
            let after = segment.effective().distortion_correction;
            if before != after && has_position_bound_edits(ledger.confirmed()) {
                return Err(ServiceError::Fault(
                    "raw_develop.distortion_conflicts_with_edits",
                ));
            }
            let draft = ledger.apply(token, &[EditPatch::RawDevelop(Some(segment))])?;
            if draft.content_key() != ledger.confirmed().content_key() {
                state.draft = draft.global.clone();
            }
            draft
        };
        self.sync_preview_generations();
        Ok(draft)
    }

    /// 当前已确认的成像快照（导出与预览的唯一入口）。
    #[must_use]
    pub fn committed(&self) -> Option<ImagingSnapshot> {
        self.state.lock().ok()?.committed.clone()
    }

    /// 一次手势的起点令牌（任务 1.2）。同一次拖动内的所有预览共用它，确认只算一次修订。
    ///
    /// # Errors
    ///
    /// 没有会话，或账本处于离页冻结。
    pub fn begin_gesture(&self) -> Result<GestureToken, ServiceError> {
        let mut state = lock(&self.state)?;
        state
            .ledger
            .as_mut()
            .ok_or(ServiceError::NoSession)?
            .begin_gesture()
            .map_err(Into::into)
    }

    /// 把手势补丁应用到草稿，返回候选文档（渲染用）。整批校验后才落地。
    ///
    /// # Errors
    ///
    /// 令牌过期、内容非法。
    pub fn draft_apply(
        &self,
        token: GestureToken,
        patches: &[EditPatch],
    ) -> Result<EditDocument, ServiceError> {
        self.invalidate_trial();
        {
            let mut state = lock(&self.state)?;
            state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let draft = ledger.apply(token, patches)?;
            if draft.content_key() != ledger.confirmed().content_key() {
                state.draft = draft.global.clone();
            }
            Ok(draft)
        }
        .inspect(|_| self.sync_preview_generations())
    }

    /// 确认手势：有效变更才递增修订并入队保存。
    ///
    /// # Errors
    ///
    /// 令牌过期或已冻结。
    pub fn draft_commit(&self, token: GestureToken) -> Result<CommitOutcome, ServiceError> {
        self.invalidate_trial();
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            backup::BackupError::Unsettled("maintenance"),
        ))?;
        let outcome = {
            let mut state = lock(&self.state)?;
            let outcome = {
                let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
                let outcome = ledger.commit(token)?;
                (
                    outcome,
                    ledger.revision(),
                    ledger.confirmed().global.clone(),
                )
            };
            state.revision = outcome.1;
            state.draft = outcome.2;
            self.analysis_invalidate_locked(&mut state);
            outcome.0
        };
        self.sync_preview_generations();
        if matches!(outcome, CommitOutcome::Committed { .. }) {
            match self.publish_committed_with_ticket() {
                Ok(_) => permit.settle(true),
                Err(error) => {
                    permit.settle(false);
                    return Err(error);
                }
            }
        }
        Ok(outcome)
    }

    /// 取消手势草稿：令牌立即失效，迟到的确认会被拒（Esc／pointercancel）。
    ///
    /// # Errors
    ///
    /// 令牌过期。
    pub fn draft_cancel(&self, token: GestureToken) -> Result<EditDocument, ServiceError> {
        self.invalidate_trial();
        let restored = {
            let mut state = lock(&self.state)?;
            let restored = state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .cancel(token)?;
            state.draft = restored.global.clone();
            restored
        };
        self.sync_preview_generations();
        Ok(restored)
    }

    /// 登记显式意图；注册阶段不动草稿，第一批合法有效变化到来才建。
    ///
    /// # Errors
    ///
    /// 没有会话、冻结、意图已结算或已有其它编辑权持有者。
    pub fn begin_gesture_intent(&self, intent: u64) -> Result<GestureToken, ServiceError> {
        let mut state = lock(&self.state)?;
        state
            .ledger
            .as_mut()
            .ok_or(ServiceError::NoSession)?
            .begin_intent(intent)
            .map_err(Into::into)
    }

    /// 显式意图的批量补丁：整批先校验再落地，补丁序号必须严格递增。
    ///
    /// # Errors
    ///
    /// 令牌／意图／序号不符、内容非法或冻结。
    pub fn draft_apply_intent(
        &self,
        token: GestureToken,
        intent: u64,
        seq: u64,
        patches: &[EditPatch],
    ) -> Result<EditDocument, ServiceError> {
        self.invalidate_trial();
        let activation = self.activation_id();
        let result = (|| -> Result<EditDocument, ServiceError> {
            let mut state = lock(&self.state)?;
            state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let draft = ledger.apply_intent(token, intent, seq, patches)?;
            if draft.content_key() != ledger.confirmed().content_key() {
                state.draft = draft.global.clone();
            }
            Ok(draft)
        })();
        match &result {
            Ok(_) => self.sync_preview_generations(),
            Err(ServiceError::Ledger(e))
                if seq == 1
                    && matches!(
                        e,
                        LedgerError::Document(_) | LedgerError::ScopeMismatch { .. }
                    ) =>
            {
                // 首批非法：账本已作废该意图，记录拒绝结算供原身份核对。
                self.record_intent_settlement(IntentSettlement {
                    status: "rejected",
                    activation,
                    session: token.session,
                    gesture: token.gesture,
                    intent,
                    revision: None,
                    reason: Some(e.stable_code().to_string()),
                    published: false,
                    save_ticket: None,
                });
                self.sync_preview_generations();
            }
            Err(_) => {}
        }
        result
    }

    /// 按原身份保存近期结算（有界 32 条）。同激活同意图只留最新一条。
    fn record_intent_settlement(&self, settlement: IntentSettlement) {
        if let Ok(mut queue) = self.settlements.lock() {
            queue.retain(|existing| {
                !(existing.activation == settlement.activation
                    && existing.intent == settlement.intent
                    && (existing.gesture == 0
                        || settlement.gesture == 0
                        || existing.gesture == settlement.gesture))
            });
            if queue.len() >= 32 {
                queue.pop_front();
            }
            queue.push_back(settlement);
        }
    }

    fn find_intent_settlement(
        &self,
        activation: u64,
        token: Option<GestureToken>,
        intent: u64,
    ) -> Option<IntentSettlement> {
        let queue = self.settlements.lock().ok()?;
        queue
            .iter()
            .rev()
            .find(|existing| {
                existing.activation == activation
                    && existing.intent == intent
                    && match token {
                        Some(token) => existing.matches(activation, token, intent),
                        None => true,
                    }
            })
            .cloned()
    }

    /// `unsettled`（账本已推进、快照未发布）按原结算补齐发布；成功转 confirmed，
    /// 仍失败维持不可判别。不会重新提交账本，因此不增加历史。
    /// 快照发布统一入口：仅在测试注入计数非零时模拟一次发布失败（产品默认为 0）。
    fn publish_committed_checked_ticket(
        &self,
    ) -> Result<(ImagingSnapshot, Option<SaveTicket>), ServiceError> {
        let mut remaining = self.settle_publish_failures.load(Ordering::SeqCst);
        while remaining > 0 {
            match self.settle_publish_failures.compare_exchange(
                remaining,
                remaining - 1,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return Err(ServiceError::Fault("test.publish_failed")),
                Err(next) => remaining = next,
            }
        }
        self.publish_committed_with_ticket()
    }

    fn resolve_unsettled_settlement(&self, mut previous: IntentSettlement) -> IntentSettlement {
        if previous.status != "unsettled" {
            return previous;
        }
        match self.publish_committed_checked_ticket() {
            Ok((snapshot, ticket)) => {
                previous.status = "confirmed";
                previous.published = true;
                previous.revision = Some(snapshot.revision);
                previous.reason = None;
                previous.save_ticket = ticket;
            }
            Err(error) => {
                previous.reason = Some(error.stable_code().clone());
            }
        }
        self.record_intent_settlement(previous.clone());
        previous
    }

    /// V4-05：按原激活、会话、手势令牌与意图查询结算；`unsettled` 会补齐发布。
    /// 无法归属时返回 `unknown`（前端提示未明并允许回原片核对）。
    #[must_use]
    pub fn intent_settlement(
        &self,
        token: Option<GestureToken>,
        intent: u64,
        activation: Option<u64>,
    ) -> IntentSettlement {
        let current = self.activation_id();
        let activation = activation.unwrap_or(current);
        let identity = token.unwrap_or(GestureToken {
            session: 0,
            gesture: 0,
        });
        if activation != current {
            return IntentSettlement::unknown(activation, identity, intent, "activation");
        }
        match self.find_intent_settlement(activation, token, intent) {
            Some(previous) => self.resolve_unsettled_settlement(previous),
            None => IntentSettlement::unknown(activation, identity, intent, "no_settlement"),
        }
    }

    /// V4-05 测试专用：注入一次「账本已推进、确认快照发布失败」。
    #[doc(hidden)]
    pub fn inject_settle_publish_failure_for_test(&self, count: usize) {
        self.settle_publish_failures.store(count, Ordering::SeqCst);
    }

    /// 确认显式意图：内容变了才产生一个修订；重复结束返回受控回执。
    ///
    /// V4-05：按原激活/令牌/意图保留并复用近期结算；已确认回执要等确认快照发布并
    /// 登记保存后才返回。账本已推进但快照发布失败时记 `unsettled`，同身份重试只补齐
    /// 发布，不再写一步历史。
    ///
    /// # Errors
    ///
    /// 令牌／意图过期或冻结。
    pub fn draft_commit_intent(
        &self,
        token: GestureToken,
        intent: u64,
    ) -> Result<IntentSettlement, ServiceError> {
        self.draft_commit_intent_inner(token, intent, None, None)
    }

    /// 带完整确认上下文的意图确认：在实际提交锁内核对工作区、照片、版本、激活与基线。
    ///
    /// # Errors
    ///
    /// 上下文身份/基线过期、令牌过期或冻结时拒绝且不改确认头。
    pub fn draft_commit_intent_checked(
        &self,
        token: GestureToken,
        intent: u64,
        confirm: &ConfirmContext,
    ) -> Result<IntentSettlement, ServiceError> {
        let activation = confirm.require_activation()?;
        if self.activation_id() != activation {
            return Err(ServiceError::Stale("activation"));
        }
        self.draft_commit_intent_inner(token, intent, Some(confirm), Some(activation))
    }

    fn draft_commit_intent_inner(
        &self,
        token: GestureToken,
        intent: u64,
        confirm: Option<&ConfirmContext>,
        activation: Option<u64>,
    ) -> Result<IntentSettlement, ServiceError> {
        self.invalidate_trial();
        let activation = activation.unwrap_or_else(|| self.activation_id());
        if let Some(previous) = self.find_intent_settlement(activation, Some(token), intent) {
            return Ok(self.resolve_unsettled_settlement(previous));
        }
        let admission = self.backup_gate.admit().ok_or(ServiceError::Backup(
            backup::BackupError::Unsettled("maintenance"),
        ))?;
        let outcome = match (|| -> Result<CommitOutcome, ServiceError> {
            let mut state = lock(&self.state)?;
            if let Some(confirm) = confirm {
                self.validate_confirm_locked(&state, confirm)?;
            }
            let outcome = {
                let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
                let outcome = ledger.commit_intent(token, intent)?;
                (
                    outcome,
                    ledger.revision(),
                    ledger.confirmed().global.clone(),
                )
            };
            state.revision = outcome.1;
            state.draft = outcome.2;
            self.analysis_invalidate_locked(&mut state);
            Ok(outcome.0)
        })() {
            Ok(outcome) => outcome,
            Err(error) => {
                self.backup_gate.release(admission);
                return Err(error);
            }
        };
        self.sync_preview_generations();
        let settlement = match outcome {
            CommitOutcome::Committed { revision, .. } => {
                let mut settlement = IntentSettlement {
                    status: "confirmed",
                    activation,
                    session: token.session,
                    gesture: token.gesture,
                    intent,
                    revision: Some(revision),
                    reason: None,
                    published: false,
                    save_ticket: None,
                };
                match self.publish_committed_checked_ticket() {
                    Ok((snapshot, ticket)) => {
                        settlement.revision = Some(snapshot.revision);
                        settlement.published = true;
                        settlement.save_ticket = ticket;
                        self.backup_gate.settle(admission, true);
                    }
                    Err(error) => {
                        settlement.status = "unsettled";
                        settlement.reason = Some(error.stable_code().clone());
                        self.backup_gate.settle(admission, false);
                    }
                }
                self.record_intent_settlement(settlement.clone());
                settlement
            }
            CommitOutcome::Unchanged { revision, .. } => {
                self.backup_gate.release(admission);
                let settlement = IntentSettlement {
                    status: "unchanged",
                    activation,
                    session: token.session,
                    gesture: token.gesture,
                    intent,
                    revision: Some(revision),
                    reason: None,
                    published: false,
                    save_ticket: None,
                };
                self.record_intent_settlement(settlement.clone());
                settlement
            }
        };
        Ok(settlement)
    }

    /// 取消显式意图；可以早于 begin 抵达（登记墓碑，迟到 begin 被拒）。
    ///
    /// # Errors
    ///
    /// 没有会话。
    pub fn draft_cancel_intent(&self, intent: u64) -> Result<EditDocument, ServiceError> {
        self.invalidate_trial();
        let activation = self.activation_id();
        let (restored, token) = {
            let mut state = lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let token = ledger.intent_token_of(intent);
            let restored = ledger.cancel_intent(intent);
            state.draft = restored.global.clone();
            (restored, token)
        };
        self.sync_preview_generations();
        // 已确认/无变化/被拒/未明的记录不被迟到取消覆盖。
        let settled = self
            .find_intent_settlement(activation, None, intent)
            .is_some_and(|existing| {
                matches!(
                    existing.status,
                    "confirmed" | "unchanged" | "rejected" | "unsettled"
                )
            });
        if !settled {
            self.record_intent_settlement(IntentSettlement {
                status: "cancelled",
                activation,
                session: token.map_or(0, |t| t.session),
                gesture: token.map_or(0, |t| t.gesture),
                intent,
                revision: None,
                reason: None,
                published: false,
                save_ticket: None,
            });
        }
        Ok(restored)
    }

    /// 撤销：恢复完整文档内容，作为**新修订**发布并排队保存。
    ///
    /// # Errors
    ///
    /// 「前」对比或离页冻结中返回 `service.stale.frozen`；否则历史为空。
    pub fn undo(&self) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            backup::BackupError::Unsettled("maintenance"),
        ))?;
        let record = {
            let mut state = lock(&self.state)?;
            let record = {
                let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
                let record = ledger.undo()?;
                (record, ledger.revision(), ledger.confirmed().global.clone())
            };
            state.revision = record.1;
            state.draft = record.2;
            self.analysis_invalidate_locked(&mut state);
            record.0
        };
        self.sync_preview_generations();
        match self.publish_committed_with_ticket() {
            Ok(_) => permit.settle(true),
            Err(error) => {
                permit.settle(false);
                return Err(error);
            }
        }
        Ok(record)
    }

    /// 重做。
    ///
    /// # Errors
    ///
    /// 冻结中返回 `service.stale.frozen`；否则无内容可重做。
    pub fn redo(&self) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
        let permit = self.backup_gate.guard().ok_or(ServiceError::Backup(
            backup::BackupError::Unsettled("maintenance"),
        ))?;
        let record = {
            let mut state = lock(&self.state)?;
            let record = {
                let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
                let record = ledger.redo()?;
                (record, ledger.revision(), ledger.confirmed().global.clone())
            };
            state.revision = record.1;
            state.draft = record.2;
            self.analysis_invalidate_locked(&mut state);
            record.0
        };
        self.sync_preview_generations();
        match self.publish_committed_with_ticket() {
            Ok(_) => permit.settle(true),
            Err(error) => {
                permit.settle(false);
                return Err(error);
            }
        }
        Ok(record)
    }

    /// 当前编辑文档（已确认修订）。
    #[must_use]
    pub fn document(&self) -> Option<EditDocument> {
        let state = self.state.lock().ok()?;
        state.ledger.as_ref().map(|l| l.confirmed().clone())
    }

    /// 草稿候选文档（渲染预览用，**不**入档也不参与导出）。
    #[must_use]
    pub fn draft_document(&self) -> Option<EditDocument> {
        let state = self.state.lock().ok()?;
        state.ledger.as_ref().and_then(|l| l.draft().cloned())
    }

    #[must_use]
    pub fn revision(&self) -> Option<u64> {
        self.state
            .lock()
            .ok()?
            .ledger
            .as_ref()
            .map(EditLedger::revision)
    }

    /// 渲染代次：前端拿它做帧栅栏标签（草稿也会推进它，修订不会）。
    #[must_use]
    pub fn render_generation(&self) -> Option<u64> {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.ledger.as_ref().map(EditLedger::render_generation))
    }

    /// 当前编辑上下文号（只读回显；失效判定在账本内同锁完成）。
    #[must_use]
    pub fn edit_context(&self) -> Option<u64> {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.ledger.as_ref().map(EditLedger::edit_context))
    }

    /// 推进编辑上下文：取消未确认草稿与登记中的意图，返回新上下文号。
    ///
    /// 与 `draft_apply`／`draft_commit` 共用同一把状态锁：先失效后到达的旧确认
    /// 不可能再写进账本或排队存档。
    ///
    /// # Errors
    ///
    /// 没有打开会话。
    pub fn invalidate_edit_context(&self) -> Result<u64, ServiceError> {
        self.invalidate_trial();
        let mut state = lock(&self.state)?;
        let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
        Ok(ledger.invalidate_context())
    }

    pub fn undo_depth(&self) -> usize {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.ledger.as_ref().map(EditLedger::undo_depth))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn redo_depth(&self) -> usize {
        self.state
            .lock()
            .ok()
            .and_then(|s| s.ledger.as_ref().map(EditLedger::redo_depth))
            .unwrap_or(0)
    }

    #[must_use]
    pub fn archive_note(&self) -> Option<ArchiveNote> {
        self.state.lock().ok()?.archive_note.clone()
    }

    /// 5.1：把草稿固定成快照。导出只接受这里交出去的值。
    ///
    /// # Errors
    ///
    /// 没有会话，或草稿与源类型不自洽。
    pub fn commit(&self) -> Result<ImagingSnapshot, ServiceError> {
        // C29/R01：在推进确认头之前领取写入许可；备份门封新后这里会直接拒绝，
        // 许可持到入队结算，使"已确认未入队"窗口不会让快照漏掉新修订。
        let admission = self.backup_gate.admit().ok_or(ServiceError::Backup(
            backup::BackupError::Unsettled("maintenance"),
        ))?;
        let (result, outcome) = self.commit_admitted();
        // V4-03：无变更的拒绝释放许可；已推进确认头但未落定则保留失败位，
        // 由保存队列按原修订重试成功或用户明确放弃后解除阻塞。
        match outcome {
            AdmissionOutcome::NoChange => self.backup_gate.release(admission),
            AdmissionOutcome::Accepted => self.backup_gate.settle(admission, true),
            AdmissionOutcome::Unsettled => self.backup_gate.settle(admission, false),
        }
        result
    }

    fn commit_admitted(&self) -> (Result<ImagingSnapshot, ServiceError>, AdmissionOutcome) {
        let changed = {
            let mut state = match lock(&self.state) {
                Ok(state) => state,
                Err(e) => return (Err(e), AdmissionOutcome::NoChange),
            };
            let outcome = {
                let Some(ledger) = state.ledger.as_mut() else {
                    return (Err(ServiceError::NoSession), AdmissionOutcome::NoChange);
                };
                let outcome = match ledger.commit_current() {
                    Ok(outcome) => outcome,
                    Err(e) => return (Err(ServiceError::Ledger(e)), AdmissionOutcome::NoChange),
                };
                (
                    outcome,
                    ledger.revision(),
                    ledger.confirmed().global.clone(),
                )
            };
            state.revision = outcome.1;
            state.draft = outcome.2;
            self.analysis_invalidate_locked(&mut state);
            matches!(outcome.0, CommitOutcome::Committed { .. })
        };
        if changed {
            return match self.publish_committed() {
                Ok(snapshot) => (Ok(snapshot), AdmissionOutcome::Accepted),
                Err(e) => (Err(e), AdmissionOutcome::Unsettled),
            };
        }
        // 同值／空提交：修订不变，返回当前确认快照，不写库也不进历史。
        (self.snapshot_of_confirmed(), AdmissionOutcome::NoChange)
    }

    /// 把账本里的确认文档编成快照，更新 `committed` 并排队保存。
    fn publish_committed(&self) -> Result<ImagingSnapshot, ServiceError> {
        self.publish_committed_with_ticket()
            .map(|(snapshot, _ticket)| snapshot)
    }

    /// 与 [`Self::publish_committed`] 同一路径，同时返回本次确认签发的保存票。
    fn publish_committed_with_ticket(
        &self,
    ) -> Result<(ImagingSnapshot, Option<SaveTicket>), ServiceError> {
        let (snapshot, ticket) = {
            let mut state = lock(&self.state)?;
            let (snapshot, ticket) = self.publish_candidate_ticket(&mut state, None)?;
            state.committed = Some(snapshot.clone());
            (snapshot, ticket)
        };
        Ok((snapshot, ticket))
    }

    /// 从账本的确认文档构造成像快照。**确认状态是唯一事实来源**：草稿不会被这条路偷走。
    fn snapshot_of_confirmed(&self) -> Result<ImagingSnapshot, ServiceError> {
        let state = lock(&self.state)?;
        let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        // 文档（全局 + 裁剪 + 渐变）是唯一来源：预览与导出编译的是同一份成像描述
        let snapshot = lumicraft_io::snapshot_with_document(
            &session.source,
            ledger.confirmed(),
            ledger.revision(),
        );
        snapshot.validate_params()?;
        Ok(snapshot)
    }

    /// 账本变化后刷新预览栅栏：在途的旧草稿帧／旧修订帧一律失去上画布的权利。
    fn sync_preview_generations(&self) {
        let (view, edit) = {
            match self.state.lock() {
                Ok(state) => (
                    state.view_generation,
                    state
                        .ledger
                        .as_ref()
                        .map_or(0, EditLedger::render_generation),
                ),
                Err(_) => return,
            }
        };
        if let Ok(mut gate) = self.preview.lock() {
            gate.refresh_generations(view, edit);
        }
    }

    /// 确认修订变了 ⇒ 入队一次保存。基线（修订 0）与未接入存档都不写。
    fn enqueue_save(&self) {
        let Ok(state) = self.state.lock() else {
            return;
        };
        let Some(binding) = state.binding.clone() else {
            return;
        };
        let (Some(ledger), Some(snapshot)) = (state.ledger.as_ref(), state.committed.clone())
        else {
            return;
        };
        let variant_id = state
            .variant
            .as_ref()
            .map_or_else(String::new, |v| v.variant_id.clone());
        let variant_id = if variant_id.is_empty() {
            self.queue.current_variant_for(&binding).unwrap_or_default()
        } else {
            variant_id
        };
        let revision = ledger.revision();
        let document = ledger.confirmed().clone();
        let versions = snapshot.versions.clone();
        // V3-03/3.2：每步携带自己的版本组，不再用当前快照版本覆盖历史步。
        // V3-02：把可回读的历史一并冻结进票据；普通入队路径保持无历史。
        let exported = ledger.history_export();
        let history = crate::save::TaskHistory {
            steps: ledger.history_all_steps(),
            position: crate::archive::HistoryPosition {
                current_step_id: exported.current_step_id,
                undo: exported
                    .undo
                    .iter()
                    .map(|record| record.step_id.clone())
                    .collect(),
                redo: exported
                    .redo
                    .iter()
                    .map(|record| record.step_id.clone())
                    .collect(),
                next_step: exported.next_step,
            },
        };
        self.queue.enqueue_with_history(
            &binding,
            &variant_id,
            revision,
            &document,
            &versions,
            Some(history),
        );
    }

    /// 用已冻结的票据入队：应用预设后不再从当前会话重取绑定／文档／修订。
    pub(crate) fn enqueue_save_ticket(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) {
        self.queue
            .enqueue(binding, variant_id, revision, document, versions);
    }

    /// 5.3：提交一次单张导出。只接受当前已提交快照；第二项明确忙。
    ///
    /// # Errors
    ///
    /// 没有快照、传入的不是已提交值、目标格式不受支持或计划编译失败。
    #[allow(
        clippy::too_many_lines,
        reason = "接纳按冻结依赖逐项解析并一次装配，集中便于审计"
    )]
    pub fn submit_export(&self, mut spec: ExportSpec) -> Result<ExportStart, ServiceError> {
        // 接纳点一次性取会话与确认快照：分两次从可变状态读，换图正好插在中间就会把 A 的
        // 内容绑到 B 的重验路径上（设计 §1）。
        let (session, mut snapshot, skin_slot, warp_slot, makeup_slot, portrait_doc) = {
            let state = lock(&self.state)?;
            // C20-R04：坏段冷开的诊断基线不能走兼容单张出片。
            if matches!(state.archive_note, Some(ArchiveNote::Incompatible(_))) {
                return Err(ServiceError::Fault("archive.incompatible"));
            }
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let document = state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .confirmed();
            // C27 D4/T07：当前绑定若因重连失效，旧票（含兼容单张）不得借新定位出片。
            if state
                .binding
                .as_ref()
                .is_some_and(|b| self.binding_invalidated(b))
            {
                return Err(ServiceError::Stale("binding.generation"));
            }
            (
                session,
                state.committed.clone().ok_or(ServiceError::NotCommitted)?,
                document.skin.clone(),
                document.warp.clone(),
                document.makeup.clone(),
                document.clone(),
            )
        };
        if spec.snapshot != snapshot {
            return Err(ServiceError::Stale("export_snapshot"));
        }
        // V4-15/11：新票据按所见解释出片（旧冻结票保留原引擎标签）。
        stamp_blur_interpretation(&mut spec.snapshot);
        stamp_blur_interpretation(&mut snapshot);
        if same_file(&spec.target, &session.path) {
            // "目标就是原片"要在接纳点拒掉：不覆盖式发布只挡"目标已存在"，
            // 挡不住用户把另存为指回原片（W06）。
            return Err(ServiceError::Fault("target_is_source"));
        }
        // V3-19：HDR 目标必须来自带有效、未受阻 HDR 段的版本，且平台能编码。
        // 与批量预检同一口径；这条单张兼容路径同样不放行 SDR 源冒充 HDR 成片。
        if spec.format.is_hdr() {
            let hdr = snapshot
                .hdr
                .as_ref()
                .ok_or(ServiceError::Fault("export.hdr.not_hdr"))?;
            if hdr.is_blocked() {
                return Err(ServiceError::Fault("export.hdr.blocked"));
            }
            hdr.validate()
                .map_err(|_| ServiceError::Fault("export.hdr.invalid"))?;
            if !lumicraft_io::encoder_available(spec.format.encode_format()) {
                return Err(ServiceError::Fault("export.hdr.unavailable"));
            }
        }
        let local_lut = self.prepare_local_lut(&snapshot)?;
        let person = person::resolve_person_attachment(self, &snapshot)?;
        let skin =
            skin::resolve_skin_attachment(self, &snapshot, skin_slot.as_ref(), person.as_ref())?;
        let warp =
            warp::resolve_warp_attachment(self, &snapshot, warp_slot.as_ref(), person.as_ref())?;
        let makeup = makeup::resolve_makeup_attachment(
            self,
            &snapshot,
            makeup_slot.as_ref(),
            person.as_ref(),
        )?;
        let auto = auto_mask::resolve_auto_attachments(self, &snapshot)?;
        let auto_bindings = auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        // C19：接纳点一次性核对并冻结合成附件；主体消费者复用同一份 C18 附件。
        let composition = self.resolve_composition_binding(
            &snapshot,
            auto_bindings,
            session.source.effective_size,
        )?;
        // C21：接纳点核对并冻结确认深度；坏档/缺件明确拒绝，不产出降级成片。
        let lens = self.resolve_lens_attachment(&snapshot)?;
        // V3-21：自动景深的 v2 深度对象随票冻结；坏档/缺件 fail closed。
        let photo_blur_depth = self.resolve_photo_blur_depth(&snapshot)?;
        // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同身份。
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &snapshot,
            session.source.effective_size,
        )?;
        // V3-15：逐人精修绑定随确切方案冻结；缺范围对象 fail closed，与执行端同身份。
        let portrait = lumicraft_core::binding_from_document_ranges(&portrait_doc, &ranges)
            .map_err(|_| ServiceError::Fault("portrait.range_missing"))?;
        let plan = if portrait.is_some() {
            RenderPlan::compile_with_portrait(
                &snapshot,
                RenderTarget::Full,
                &[],
                person.as_ref().map(|attachment| &attachment.binding),
                Some(local_lut.as_slice()),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
                portrait.as_ref(),
                auto_bindings,
                composition.as_ref().map(|attachment| &attachment.binding),
                lens.as_ref().map(|attachment| &attachment.ops),
                &ranges,
            )?
        } else {
            RenderPlan::compile_with_ranges(
                &snapshot,
                RenderTarget::Full,
                &[],
                person.as_ref().map(|attachment| &attachment.binding),
                Some(local_lut.as_slice()),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
                auto_bindings,
                composition.as_ref().map(|attachment| &attachment.binding),
                lens.as_ref().map(|attachment| &attachment.ops),
                &ranges,
            )?
        };
        // V3-22/FIX10：图层树执行绑定随票冻结；先解析后占槽，缺件不留在办票占据导出位。
        let layer_tree =
            self.resolve_export_layer_tree(&snapshot, session.source.effective_size)?;
        let mut gate = lock(&self.export)?;
        match gate.submit_with_lut(
            spec,
            session.source.clone(),
            session.path.clone(),
            local_lut,
        ) {
            ExportStart::Accepted(mut task) => {
                task.plan_id.clone_from(&plan.plan_id);
                gate.bind_plan(task.id, plan.plan_id);
                gate.bind_person(task.id, person.clone());
                gate.bind_skin(task.id, skin.clone());
                gate.bind_makeup(task.id, makeup.clone());
                gate.bind_warp(task.id, warp.clone());
                // C19-R01：auto 与 composition 都随原票移交，执行端不回查。
                gate.bind_auto(task.id, auto.clone());
                gate.bind_composition(task.id, composition.clone());
                // C21：深度附件同时挂到 gate 内的在办票与返回给调用方的副本。
                gate.bind_lens(task.id, lens.clone());
                // V3-21：自动景深深度随票移交，执行/重试不回查活态方案。
                gate.bind_photo_blur_depth(task.id, photo_blur_depth.clone());
                gate.bind_layer_tree(task.id, layer_tree.clone());
                // V3-11：范围绑定随票移交，执行端不回查活态方案。
                gate.bind_ranges(task.id, ranges.clone());
                task.person = person;
                task.skin = skin;
                task.makeup = makeup;
                task.warp = warp;
                task.auto = auto;
                task.composition = composition;
                task.lens = lens;
                task.photo_blur_depth = photo_blur_depth;
                task.layer_tree = layer_tree;
                task.ranges = ranges;
                Ok(ExportStart::Accepted(task))
            }
            ExportStart::Busy => Ok(ExportStart::Busy),
        }
    }

    #[must_use]
    pub fn export_busy(&self) -> bool {
        self.export.lock().is_ok_and(|g| g.is_busy())
    }

    /// 取消句柄可以跨线程调用，不必等渲染线程释放服务锁。
    #[must_use]
    pub fn export_cancel_handle(&self) -> Option<(u64, Arc<std::sync::atomic::AtomicBool>)> {
        let gate = self.export.lock().ok()?;
        let task = gate.in_flight()?;
        Some((task.id, Arc::clone(gate.cancel_flag())))
    }

    #[must_use]
    pub fn cancel_export(&self, id: u64) -> CancelOutcome {
        match self.export.lock() {
            Ok(gate) => gate.cancel(id),
            Err(_) => CancelOutcome::Unknown,
        }
    }

    /// C31/T07：执行重开与同票重试共用的单一句柄核验接缝。
    ///
    /// 与 `prepare_source`（会话初开）同一条接缝：打开一个句柄 → 在该句柄上取长度
    /// 上界 → 分配前按上界租 `Source` → 同句柄限读 → 按既定身份核对。替换旧的
    /// `reopen_and_verify(path, ...)`：后者内部按路径另开句柄，与租约预占之间有
    /// 被替换／增长的窗口（D3/T07）。读入由 io 层限长，实际字节不会超过已租上界。
    /// 返回租约随核验字节移交调用方，持有到最后一次读取（解码）完成。
    ///
    /// # Errors
    ///
    /// 打开/读取/身份错误沿用 io 分类；上界超分项上限或额度被暂时占用时报预算错。
    pub(crate) fn reopen_verified(
        &self,
        path: &Path,
        expected: lumicraft_io::ContentIdentity,
    ) -> Result<(VerifiedBytes, BudgetLease), ServiceError> {
        let file = std::fs::File::open(path)
            .map_err(|e| ServiceError::Io(lumicraft_io::classify_open_error(e.kind())))?;
        let declared = file
            .metadata()
            .map_err(|_| {
                ServiceError::Io(lumicraft_io::IoError::new(
                    lumicraft_io::Stage::Open,
                    lumicraft_io::IoErrorCode::ReadFailed,
                ))
            })?
            .len();
        let limit = self.budget.config().max_source_bytes;
        if declared > limit {
            return Err(ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Open,
                lumicraft_io::IoErrorCode::MemoryBudget,
            )));
        }
        let lease = self.budget.try_acquire(BudgetKind::Source, declared)?;
        let input = ReadOnlyInput::read_from(file, declared)?;
        let verified = VerifiedBytes::new(input, expected)?;
        Ok((verified, lease))
    }

    /// 渲染入口：先编译计划，再从缓存取（或构建）工作图，最后按目标执行。
    #[allow(clippy::too_many_arguments)]
    fn render(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        expected_plan: &str,
        inputs: &[Arc<BoundInput>],
        cancel: Option<&dyn Fn() -> bool>,
        analysis: Option<&lumicraft_core::AnalysisBinding>,
        local_lut: Option<&[lumicraft_core::VerifiedLut]>,
        person: Option<&lumicraft_core::PersonMaskBinding>,
        skin: Option<&lumicraft_core::SkinBinding>,
        warp: Option<&lumicraft_core::WarpBinding>,
        makeup: Option<&lumicraft_core::MakeupBinding>,
        portrait: Option<&lumicraft_core::PortraitBinding>,
        auto: Option<&auto_mask::AutoAttachment>,
        lens: Option<&lens::LensAttachment>,
        photo_blur_depth: Option<&lens::PhotoBlurDepthAttachment>,
        ranges: &[lumicraft_core::RangeBinding],
        interactive: bool,
        fast_display: bool,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Result<RenderedWork, ServiceError> {
        self.render_with(
            source,
            bytes,
            snapshot,
            target,
            expected_plan,
            inputs,
            cancel,
            analysis,
            local_lut,
            person,
            skin,
            warp,
            makeup,
            portrait,
            auto,
            lens,
            photo_blur_depth,
            ranges,
            &mut None,
            interactive,
            fast_display,
            native_color_space,
            hdr_headroom,
        )
    }

    /// C32：与 [`Self::render`] 相同，额外接受已获准任务的租约来源，让工作图分配
    /// 从准入预留拆借而非重复申请。既有调用点走 [`Self::render`] 传 `None`。
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
    fn render_with(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        snapshot: &ImagingSnapshot,
        target: RenderTarget,
        expected_plan: &str,
        inputs: &[Arc<BoundInput>],
        cancel: Option<&dyn Fn() -> bool>,
        analysis: Option<&lumicraft_core::AnalysisBinding>,
        local_lut: Option<&[lumicraft_core::VerifiedLut]>,
        person: Option<&lumicraft_core::PersonMaskBinding>,
        skin: Option<&lumicraft_core::SkinBinding>,
        warp: Option<&lumicraft_core::WarpBinding>,
        makeup: Option<&lumicraft_core::MakeupBinding>,
        portrait: Option<&lumicraft_core::PortraitBinding>,
        auto: Option<&auto_mask::AutoAttachment>,
        lens: Option<&lens::LensAttachment>,
        photo_blur_depth_override: Option<&lens::PhotoBlurDepthAttachment>,
        ranges: &[lumicraft_core::RangeBinding],
        lease: &mut Option<&mut LeaseSource<'_>>,
        interactive: bool,
        fast_display: bool,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Result<RenderedWork, ServiceError> {
        // C19：合成绑定只从这份快照（已冻结的方案内容）解析，主体消费者复用同一次
        // 已核对的 C18 附件；未启用合成或空栈时解析为 None，下面全部走旧链。
        let auto_bindings = auto.map_or(&[][..], |attachment| attachment.bindings.as_slice());
        let composition =
            self.resolve_composition_binding(snapshot, auto_bindings, source.effective_size)?;
        // V3-21：自动景深的确认 v2 深度对象随方案解析；手工/仅动态不构造假深度。
        // 附件持有栅格租约到本次执行结束（函数作用域）。
        // V4-15/4：候选预览随票携带临时深度附件（不查档库）；正式路径仍按方案解析。
        let photo_blur_depth = match photo_blur_depth_override {
            Some(frozen) => Some(frozen.clone()),
            None => self.resolve_photo_blur_depth(snapshot)?,
        };
        // V3-15：有逐人精修绑定时用含 portrait 的最宽入口；与接纳端同一份绑定编身份。
        let plan = if portrait.is_some() {
            RenderPlan::compile_with_portrait(
                snapshot,
                target,
                inputs,
                person,
                local_lut,
                skin,
                warp,
                makeup,
                portrait,
                auto_bindings,
                composition.as_ref().map(|attachment| &attachment.binding),
                lens.map(|attachment| &attachment.ops),
                ranges,
            )?
        } else if !ranges.is_empty() {
            // V3-11：有固定范围对象时用含范围的最宽入口，与接纳端同一份绑定编身份（R3）。
            RenderPlan::compile_with_ranges(
                snapshot,
                target,
                inputs,
                person,
                local_lut,
                skin,
                warp,
                makeup,
                auto_bindings,
                composition.as_ref().map(|attachment| &attachment.binding),
                lens.map(|attachment| &attachment.ops),
                ranges,
            )?
        } else if let Some(lens) = lens {
            // C21：有确认深度附件时用含镜头虚化的最宽入口；与请求端同一份绑定编身份。
            RenderPlan::compile_with_lens_blur(
                snapshot,
                target,
                inputs,
                person,
                local_lut,
                skin,
                warp,
                makeup,
                auto_bindings,
                composition.as_ref().map(|attachment| &attachment.binding),
                Some(&lens.ops),
            )?
        } else if composition.is_some() || skin.is_some() || makeup.is_some() || auto.is_some() {
            // C18/C19：统一到含自动区的最宽正式入口；合成绑定为 None 时该入口与旧链等价。
            RenderPlan::compile_with_composition(
                snapshot,
                target,
                inputs,
                person,
                local_lut,
                skin,
                warp,
                makeup,
                auto_bindings,
                composition.as_ref().map(|attachment| &attachment.binding),
            )?
        } else if let Some(binding) = analysis {
            // BR03 测试路径：带分析绑定时仍走专用入口（含测试合成步骤）。
            RenderPlan::compile_with_analysis_and_local_lut(
                snapshot,
                target,
                inputs,
                binding.coverage.request(),
                binding,
                local_lut,
            )?
        } else {
            // C16：统一到 compile_with_warp（warp 可为 None），与正式接纳点同源。
            RenderPlan::compile_with_warp(snapshot, target, inputs, person, local_lut, None, warp)?
        };
        // V3-22：图层树的逐像素场（素材/覆盖/供体色）按确切方案装配，与预览同源；
        // 树本体已在快照身份里，这里只补字段，不改 plan_id。缺件/损坏 fail closed。
        let mut tree_binding =
            plan.recipe()
                .layer_tree()
                .map(|binding| lumicraft_core::LayerTreeBinding {
                    tree: binding.tree.clone(),
                    inputs: lumicraft_core::TreeInputs::default(),
                });
        // FIX10：素材与蒙版网格按本次渲染的源画幅装配，不读活动会话尺寸；
        // 非活动照片的导出预览与排版求值不被当前会话的画幅覆盖。
        // 装配返回的租约在本函数内持有到渲染结束，释放与样点归还同步。
        let resolved_tree =
            self.resolve_layer_tree_inputs_for_source(snapshot, source.effective_size)?;
        let _tree_leases = resolved_tree.leases;
        let tree_inputs = resolved_tree.inputs;
        if let Some(binding) = tree_binding.as_mut() {
            binding.inputs = tree_inputs;
        }
        // V3-21：把自动景深的确认深度栅格装进执行配方（身份已含 depth_ref，不改 plan_id）。
        let plan = plan.with_photo_blur_depth(
            photo_blur_depth
                .as_ref()
                .map(|attachment| attachment.ops.clone()),
        );
        let plan = plan.with_layer_tree(tree_binding);
        let plan = self.with_generative_binding(plan, snapshot)?;
        if !expected_plan.is_empty() && plan.plan_id != expected_plan {
            return Err(ServiceError::Stale("plan"));
        }
        let _tree_work = self.lease_layer_tree_work(
            &plan,
            Extent::new(source.effective_size.0, source.effective_size.1),
        )?;
        lens::check_frozen_backend(lens)?;
        if plan.has_lens() {
            let (working, allowance) = self.prepare_lens_work(source, bytes, &plan, 0)?;
            let stages = SourceStages::of(&plan, &working.image).map(|stages| match cancel {
                Some(check) => stages.with_cancel(check),
                None => stages,
            });
            let (image, result) = allowance.execute(|| {
                lumicraft_core::exec::execute_plan_with_cancel(
                    &plan,
                    &working.image,
                    self.budget.config().max_pixels,
                    stages.as_ref(),
                    cancel,
                )
            })?;
            return Ok(RenderedWork {
                image,
                _lease: Some(result.pixels),
                fast: None,
            });
        }
        if hdr_headroom.is_none() && native_color_space.is_none() {
            // V3-01/T02：RAW 适窗按视口出图（曝光仍在显影里生效一次，小图不进工作图缓存）。
            if let Some(fast) = self.try_raw_fit_fast(source, bytes, &plan)? {
                return Ok(fast);
            }
            // V3-01/T01：纯曝光适窗快路径——缓存适窗 0 EV 底图，每帧只施加一次增益，
            // 跳过对全尺寸工作图的重复面积采样（trace 实测 119ms 大头）。仅在判据完全
            // 满足时生效；任何失败回退下面既有完整路径。
            if let Some(fast) = self.try_fit_exposure_fast(source, bytes, &plan)? {
                return Ok(fast);
            }
        }
        // V4-05/T3.4：全局手势候选（仅适窗、仅逐像素步骤）在同一配方与算子下于适窗分辨率
        // 求值：省去每帧全尺寸显影与全图面积采样。确认帧、100% 与其他请求仍走完整正式路径。
        if interactive
            && let Some(fast) = self.try_interactive_fit_candidate(
                source,
                bytes,
                &plan,
                cancel,
                fast_display,
                native_color_space,
                hdr_headroom,
            )?
        {
            return Ok(fast);
        }
        // V4-05/V4-5.5：100% 与自定倍率按源区域求值——同一配方与算子，只算视口覆盖区域；
        // 普通图从底图取区域、RAW 由区域显影适配器只出该区域；含扩展步骤时由 GPU 链在
        // 源坐标附近邻域（含 halo）求值，结果与完整正式路径一致（浮点/显示舍入级），
        // 因此确认帧也复用此路径。导出仍走完整正式路径。
        if let Some(fast) = self.try_interactive_region_candidate(
            source,
            bytes,
            &plan,
            cancel,
            fast_display,
            native_color_space,
            hdr_headroom,
        )? {
            return Ok(fast);
        }
        // V4-5.5/2.3：正式适窗帧（非手势）也复用 GPU 全分辨率链 + 面积缩放，避免松手补清
        // 回退 CPU 整幅求值（重邻域下可达秒级）。
        if !interactive
            && let Some(full) = self.try_formal_fit_gpu(
                source,
                bytes,
                &plan,
                fast_display,
                native_color_space,
                hdr_headroom,
            )?
        {
            return Ok(full);
        }
        // V4-5.5/2.2：完整 GPU 链因尾段效果不可用时，至少让源网格前置阶段走 GPU，
        // 其余阶段与目标取样由同一配方的 CPU 尾段继续，单效果不撤销基础链加速。
        if let Some(tail) = self.try_gpu_source_prefix_tail(source, bytes, &plan, cancel)? {
            return Ok(tail);
        }
        // V3-01 诊断：把工作图派生/解码从成像执行分开计时（默认关闭零开销）。
        let working_ctx = TraceContext::source(session_label(source));
        let working_span = self.trace.timed("working", working_ctx);
        let working = self.working_for_with(source, bytes, &plan, lease)?;
        drop(working_span);
        // V4-25：全尺寸一次求值同时需要工作图与输出工作集；先释放空闲底图/显影缓存，
        // 只驱逐无在途持有者的条目，避免大图（约 20MP 及以上）与旧缓存叠加把 Work 预算顶满。
        if matches!(plan.target, RenderTarget::Full) {
            let _ = self.release_idle_work_caches();
        }
        // V4-15/13：景深/拖影预览在模糊算子前按预算工作格求值，先按启用项预租工作缓冲。
        if plan.has_photo_blur()
            && let Some(rendered) =
                self.render_photo_blur_work_preview(&plan, &working.image, cancel)?
        {
            return Ok(rendered);
        }
        let ctx = TraceContext::source(session_label(source));
        let _span = self.trace.timed("execute", ctx);
        // C20（D3）：有生效胶片段时先于形变 Fit／整图块分派，统一走完整 O 格生产者。
        // execute_film_plan 内部以 Full 目标调 execute_with，天然覆盖构图/形变反投。
        if plan.has_film() || plan.placed_photo() || plan.has_generative() {
            let stages = SourceStages::of(&plan, &working.image).map(|stages| match cancel {
                Some(check) => stages.with_cancel(check),
                None => stages,
            });
            let src = Extent::new(working.image.width(), working.image.height());
            let full = plan.output_extent(src)?;
            let temp = lumicraft_core::target_temp_bytes(&plan.target, (full.width, full.height))?;
            // C20（D3）：辉光临时量在分配前与源阶段／目标累加一起预租，不足即明确拒绝，
            // 不降精度、不缩核、不走整图兜底。
            let film_bytes = plan.film_ops().map_or(Ok(0), |ops| {
                lumicraft_core::film_scratch_bytes(full.width, full.height, ops)
                    .map_err(|_| ServiceError::Budget("film_scratch_overflow"))
            })?;
            let _placed_photo = self.lease_placed_photo(&plan, &working.image)?;
            let _scratch = self.lease_source_scratch(&plan, stages.as_ref(), temp)?;
            let _film_scratch = if film_bytes > 0 {
                Some(self.budget.try_acquire(BudgetKind::Work, film_bytes)?)
            } else {
                None
            };
            return Ok(RenderedWork {
                image: execute_plan_with_stages(
                    &plan,
                    &working.image,
                    self.budget.config().max_pixels,
                    stages.as_ref(),
                )?,
                _lease: None,
                fast: None,
            });
        }
        // V3-03/2.1：Scaled 目标的块网格域是物理输出格，warp 的分块足迹按 O 格假设，
        // 二者口径不同；走完整 O 格生产者（execute_plan→execute_lens_plan→Scaled 臂），
        // 与胶片/合成路径同一保证，不在错误网格上按块取片。
        if matches!(plan.target, RenderTarget::Scaled { .. }) && plan.recipe().has_effective_warp()
        {
            let stages = SourceStages::of(&plan, &working.image).map(|stages| match cancel {
                Some(check) => stages.with_cancel(check),
                None => stages,
            });
            let src = Extent::new(working.image.width(), working.image.height());
            let full = plan.output_extent(src)?;
            let temp = lumicraft_core::target_temp_bytes(&plan.target, (full.width, full.height))?;
            let _scratch = self.lease_source_scratch(&plan, stages.as_ref(), temp)?;
            return Ok(RenderedWork {
                image: execute_plan_with_stages(
                    &plan,
                    &working.image,
                    self.budget.config().max_pixels,
                    stages.as_ref(),
                )?,
                _lease: None,
                fast: None,
            });
        }
        if plan.recipe().has_effective_warp() {
            if matches!(plan.target, RenderTarget::Fit { .. }) {
                return self.render_warp_fit(&plan, &working.image, cancel);
            }
            // 形变窗口由共享足迹闭合，额度不足不借用旧整图退路。
            return self
                .render_tiled_leased(&plan, &working, cancel)?
                .ok_or(ServiceError::Fault("warp.tiles"));
        }
        // 有活跃 C08 算子时，执行缓冲在分配前申请 Work 租约（设计 D3）。
        let stages = SourceStages::of(&plan, &working.image);
        let source = Extent::new(working.image.width(), working.image.height());
        let full = plan.output_extent(source)?;
        let temp = lumicraft_core::target_temp_bytes(&plan.target, (full.width, full.height))?;
        let _scratch = self.lease_source_scratch(&plan, stages.as_ref(), temp)?;
        let stages = stages.map(|stages| match cancel {
            Some(check) => stages.with_cancel(check),
            None => stages,
        });
        // 计划里带着裁剪与局部渐变：预览与导出都从同一份 RenderPlan 取值执行。
        // C31：Full/Region 走按依赖复用的块执行；Fit 回退整图。原片重验与票门
        // 已在 render 之前完成，块键只从这份票内 plan 派生，不读当前工作区。
        if let Some(tiled) = self.render_tiled_leased(&plan, &working, cancel)? {
            return Ok(tiled);
        }
        Ok(RenderedWork {
            image: execute_plan_with_stages(
                &plan,
                &working.image,
                self.budget.config().max_pixels,
                stages.as_ref(),
            )?,
            _lease: None,
            fast: None,
        })
    }

    /// V4-15/13：景深/拖影预览在模糊算子前按视口需求与可用 Work 预算选择等比工作格。
    ///
    /// 先按启用项核算工作格缓冲（帧、渲染/重采样、原图副本、景深四分量场与拖影范围/保护
    /// 场），在分配前申请 `Work` 租约并持有到交付；额度不足时等比缩格，最小格仍装不下则
    /// 返回硬超限或可重试预算错误。预算与缩放只改变目标执行计划，不改成像配方或身份。
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::too_many_lines,
        reason = "工作格预算选择、缩格与持租执行共用一处，避免预览与成片分叉"
    )]
    fn render_photo_blur_work_preview(
        &self,
        plan: &RenderPlan,
        working: &lumicraft_core::WorkingImage,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        if matches!(plan.target, RenderTarget::Full) || plan.placed_photo() || plan.has_generative()
        {
            return Ok(None);
        }
        let (has_dof, has_motion) = plan.photo_blur_items();
        if !has_dof && !has_motion {
            return Ok(None);
        }
        let source = Extent::new(working.width(), working.height());
        let full = plan.output_extent(source)?;
        let Some(desired) =
            lumicraft_core::photo_blur_preview_work_box((full.width, full.height), &plan.target)
        else {
            return Ok(None);
        };
        let available = self
            .budget
            .available(BudgetKind::Work)
            .min(self.budget.config().max_work_bytes);
        let bytes_for = |box_w: u32, box_h: u32| -> Option<(u64, (u32, u32))> {
            let actual = lumicraft_core::fit_extent((full.width, full.height), box_w, box_h);
            let bytes =
                lumicraft_core::photo_blur_work_bytes(actual.0, actual.1, has_dof, has_motion)?;
            Some((bytes, actual))
        };
        let box_at = |scale: f64| -> (u32, u32) {
            let w = (f64::from(desired.0) * scale)
                .round()
                .clamp(1.0, f64::from(desired.0));
            let h = (f64::from(desired.1) * scale)
                .round()
                .clamp(1.0, f64::from(desired.1));
            (w as u32, h as u32)
        };
        let (desired_bytes, desired_actual) =
            bytes_for(desired.0, desired.1).ok_or(ServiceError::Budget("work_overflow"))?;
        let short = desired_actual.0.min(desired_actual.1).max(1);
        let min_short = short.min(32);
        let min_scale = f64::from(min_short) / f64::from(short);
        let mut chosen = (desired.0, desired.1, desired_bytes);
        let mut preselected = None;
        if desired_bytes > available {
            let (min_w, min_h) = box_at(min_scale);
            let (min_bytes, _) =
                bytes_for(min_w, min_h).ok_or(ServiceError::Budget("work_overflow"))?;
            if min_bytes > available {
                // 最小工作格也装不下：申请一次取得准确分类（硬超限/暂时挤占），不留占用。
                let lease = self.budget.try_acquire(BudgetKind::Work, min_bytes)?;
                chosen = (min_w, min_h, min_bytes);
                preselected = Some(lease);
            } else {
                let mut lo = min_scale;
                let mut hi = 1.0f64;
                for _ in 0..10 {
                    let mid = f64::midpoint(lo, hi);
                    let (bw, bh) = box_at(mid);
                    let (bytes, _) =
                        bytes_for(bw, bh).ok_or(ServiceError::Budget("work_overflow"))?;
                    if bytes <= available {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let (bw, bh) = box_at(lo);
                let (bytes, _) = bytes_for(bw, bh).ok_or(ServiceError::Budget("work_overflow"))?;
                chosen = (bw, bh, bytes);
            }
        }
        let lease = match preselected {
            Some(lease) => lease,
            None => self.budget.try_acquire(BudgetKind::Work, chosen.2)?,
        };
        let work_plan = plan
            .clone()
            .with_photo_blur_work_box(Some((chosen.0, chosen.1)));
        let stages = SourceStages::of(&work_plan, working).map(|stages| match cancel {
            Some(check) => stages.with_cancel(check),
            None => stages,
        });
        let image = lumicraft_core::execute_plan_with_cancel(
            &work_plan,
            working,
            self.budget.config().max_pixels,
            stages.as_ref(),
            cancel,
        )?;
        Ok(Some(RenderedWork {
            image,
            _lease: Some(lease),
            fast: None,
        }))
    }

    /// Full producer holds one additional immutable O copy for placed photos.
    /// Keep that copy inside the same Work ceiling; no new untracked fallback.
    fn lease_placed_photo(
        &self,
        plan: &RenderPlan,
        image: &lumicraft_core::WorkingImage,
    ) -> Result<Option<BudgetLease>, ServiceError> {
        if !plan.placed_photo() {
            return Ok(None);
        }
        let full = plan.output_extent(Extent::new(image.width(), image.height()))?;
        let bytes = ResourceBudget::estimate_work_bytes(full.width, full.height)?;
        Ok(Some(self.budget.try_acquire(BudgetKind::Work, bytes)?))
    }

    /// 有活跃 C08 算子时，按 D3 的口径在**分配前**申请 `Work` 租约。
    ///
    /// `target_temp` 是目标侧的临时量（预览给输出图与适窗累加面，导出给单带输出
    /// 缓冲）；已由帧／编码租约记过的额度不重复计入。预算不够时在分配之前失败，
    /// 不留下任何已占额度。
    fn lease_source_scratch(
        &self,
        plan: &RenderPlan,
        stages: Option<&SourceStages<'_>>,
        target_temp: u64,
    ) -> Result<Option<BudgetLease>, ServiceError> {
        let Some(stages) = stages else {
            return Ok(None);
        };
        if !plan.c08_active() {
            return Ok(None);
        }
        let bytes = source_stage_scratch_bytes(stages.ops, plan.repair_spots().len(), target_temp)?;
        Ok(Some(self.budget.try_acquire(BudgetKind::Work, bytes)?))
    }

    /// T09/C31-03：按当前 Work 可用额度选合法块尺寸（D3 的压力退路）。
    ///
    /// 先驱逐块缓存自己的驻留条目并按**实际**退租复核（不看声明字节），再从默认档
    /// 逐级缩小到 `MIN_TILE_*`，返回第一个"满尺寸单块输出 + 一次 scratch"能装进
    /// 可用额度的档。缩块只改变执行方式，不改像素语义。连最小合法块都装不下时
    /// 返回 [`ServiceError::Budget`]，由调用方转成明确的预算诊断，不静默回退、
    /// 不降精度、不省略效果。
    ///
    /// 返回 `None` 表示连最小合法块都放不下：回退整图。这不是质量退路——整图路径
    /// 不为块驻留另租额度，在低额度下反而更省（BR03 低额度用例）；真正的"必要缓冲
    /// 也放不下"由整图路径的 `_scratch` 预租给出明确预算诊断（C31-03 第二档）。
    fn choose_tile_size(&self) -> Result<Option<(u32, u32)>, ServiceError> {
        use lumicraft_core::tiles::{tile_output_bytes, tile_size_ladder};
        // 单块执行期同时持有：块输出 + 一份邻域/反投 scratch 上界（与块足迹同量级，
        // 按输出字节估计其上限，宁可保守放大也不超租）。先按当前可用额度试各档；
        // 默认档能装下时绝不驱逐缓存，保住暖态命中。
        let fits = |width: u32, height: u32| -> Result<bool, ServiceError> {
            let out =
                tile_output_bytes(width, height).ok_or(ServiceError::Budget("tile_overflow"))?;
            let needed = out
                .checked_mul(2)
                .ok_or(ServiceError::Budget("tile_overflow"))?;
            Ok(self.budget.available(BudgetKind::Work) >= needed)
        };
        let ladder = tile_size_ladder();
        if fits(ladder[0].0, ladder[0].1)? {
            return Ok(Some(ladder[0]));
        }
        // 默认档放不下：驱逐自身驻留并按实际退租复核，再逐级缩小选合法块。
        if let Ok(mut cache) = self.block_cache.lock() {
            cache.clear();
        }
        for &(width, height) in &ladder {
            if fits(width, height)? {
                return Ok(Some((width, height)));
            }
        }
        Ok(None)
    }

    fn render_warp_fit(
        &self,
        plan: &RenderPlan,
        input: &lumicraft_core::WorkingImage,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<RenderedWork, ServiceError> {
        let source = Extent::new(input.width(), input.height());
        let fit = plan.output_extent(source)?;
        let runtime = self.budget.config();
        let choose = |available| -> Result<_, ServiceError> {
            let mut minimum = None;
            for (w, h) in lumicraft_core::tiles::tile_size_ladder() {
                let units = Extent::new(w, h);
                let (bytes, read_pixels) = lumicraft_core::warp_fit_work(plan, source, units)?;
                minimum = Some(match minimum {
                    Some(prev) => bytes.min(prev),
                    None => bytes,
                });
                if u64::from(fit.width) * u64::from(fit.height) <= runtime.max_pixels
                    && read_pixels <= runtime.max_pixels
                    && bytes <= available
                {
                    return Ok(Ok((units, bytes, read_pixels)));
                }
            }
            Ok(Err(minimum.unwrap_or(u64::MAX)))
        };
        let mut selected = choose(self.budget.available(BudgetKind::Work))?;
        if selected.is_err() {
            lock(&self.block_cache)?.clear();
            selected = choose(self.budget.available(BudgetKind::Work))?;
        }
        let (units, bytes, reads) = selected.map_err(|minimum| {
            let held = lumicraft_core::tiles::tile_output_bytes(source.width, source.height)
                .unwrap_or(u64::MAX);
            if minimum.saturating_add(held) > runtime.max_work_bytes
                || u64::from(fit.width) * u64::from(fit.height) > runtime.max_pixels
            {
                ServiceError::BudgetOverLimit("work")
            } else {
                ServiceError::Budget("work")
            }
        })?;
        let lease = match self.budget.try_acquire(BudgetKind::Work, bytes) {
            Ok(lease) => lease,
            Err(error) => {
                self.emit_work_reject("execute.fit", bytes, &error);
                return Err(error);
            }
        };
        let stages = SourceStages::of(plan, input).map(|stages| match cancel {
            Some(cancel) => stages.with_cancel(cancel),
            None => stages,
        });
        self.trace.emit(
            "warp.fit",
            TraceContext::source(plan.snapshot.source.as_hex()),
            0,
            &format!(
                "unit={}x{} max_source_pixels={reads} work={bytes}",
                units.width, units.height
            ),
        );
        let image = lumicraft_core::execute_warp_fit(
            plan,
            input,
            runtime.max_pixels,
            stages.as_ref(),
            units,
        )?;
        Ok(RenderedWork {
            image,
            _lease: Some(lease),
            fast: None,
        })
    }

    /// 实际 O 块输出与 W→S 暂存的字节数；前序邻域/供体工作缓冲另持请求级租约。
    fn warp_tile_bytes(
        plan: &RenderPlan,
        source: Extent,
        tile: lumicraft_core::PixelRegion,
    ) -> Result<(u64, u64), ServiceError> {
        use lumicraft_core::tiles::tile_output_bytes;
        let out = tile_output_bytes(tile.width, tile.height)
            .ok_or(ServiceError::Budget("tile_overflow"))?;
        let window = lumicraft_core::warp_source_window(plan, source, tile)?;
        let read = window
            .map_or(Some(0), |s| tile_output_bytes(s.width, s.height))
            .ok_or(ServiceError::Budget("warp_read_overflow"))?;
        Ok((out, read))
    }

    fn choose_warp_tiles(
        &self,
        plan: &RenderPlan,
        source: Extent,
        window: lumicraft_core::PixelRegion,
        output_and_stages: u64,
    ) -> Result<(lumicraft_core::tiles::TileGrid, BudgetLease), ServiceError> {
        use lumicraft_core::tiles::{tile_grid_for, tile_output_bytes, tile_size_ladder};
        let choose = |room| -> Result<_, ServiceError> {
            let mut minimum = 0;
            for (w, h) in tile_size_ladder() {
                let grid = tile_grid_for(plan, source, w, h)?;
                let mut peak = 0;
                for tile in grid.covering_iter(window) {
                    let (out, read) = Self::warp_tile_bytes(plan, source, tile)?;
                    let bytes = out
                        .checked_add(read)
                        .ok_or(ServiceError::Budget("warp_tile_overflow"))?;
                    peak = peak.max(bytes);
                }
                minimum = output_and_stages
                    .checked_add(peak)
                    .ok_or(ServiceError::Budget("warp_tile_overflow"))?;
                if minimum <= room {
                    return Ok(Ok(grid));
                }
            }
            Ok(Err(minimum))
        };
        let mut selected = choose(self.budget.available(BudgetKind::Work))?;
        if selected.is_err() {
            lock(&self.block_cache)?.clear();
            selected = choose(self.budget.available(BudgetKind::Work))?;
        }
        let grid = match selected {
            Ok(grid) => grid,
            Err(minimum) => {
                // 明确记录对应工作集申请失败，绝不分配交付画面或回退整图。
                let error = self
                    .budget
                    .try_acquire(BudgetKind::Work, minimum)
                    .err()
                    .unwrap_or(ServiceError::Budget("work"));
                let held = tile_output_bytes(source.width, source.height).unwrap_or(u64::MAX);
                return Err(
                    if held.saturating_add(minimum) > self.budget.config().max_work_bytes {
                        ServiceError::BudgetOverLimit("work")
                    } else {
                        error
                    },
                );
            }
        };
        let lease = match self.budget.try_acquire(BudgetKind::Work, output_and_stages) {
            Ok(lease) => lease,
            Err(error) => {
                self.emit_work_reject("execute.tiles", output_and_stages, &error);
                return Err(error);
            }
        };
        self.trace.emit(
            "warp.tiles",
            TraceContext::source(plan.snapshot.source.as_hex()),
            0,
            &format!(
                "tile={}x{} assembled_and_prefix={output_and_stages}",
                grid.tile_width, grid.tile_height
            ),
        );
        Ok((grid, lease))
    }

    /// C31 · 按固定锚点目标块执行并复用（T05/T06）。
    ///
    /// 只处理成片 O 格上的 `Full` 与 `Region` 目标——这两类的逐块 `Region` 执行拼接
    /// 已由 `c31_tile_stitch` 证明与整图执行逐位相等。`Fit` 是 O→Fit 面积平均缩放，
    /// 不能简单按块拼接，返回 `None` 让调用方走原整图路径。
    ///
    /// 块键用完整规范依赖（`target_dependencies`），摘要只作索引；命中返回共享只读
    /// 块，租约随持有者；驱逐不提前退租。取消在每个块开始前观察。
    ///
    /// # Errors
    ///
    /// 块构造、执行或预算失败。
    #[cfg(test)]
    pub(crate) fn render_tiled(
        &self,
        plan: &RenderPlan,
        working: &Arc<CachedImage>,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<Option<lumicraft_core::WorkingImage>, ServiceError> {
        Ok(self
            .render_tiled_leased(plan, working, cancel)?
            .map(|v| v.image))
    }

    #[allow(
        clippy::too_many_lines,
        reason = "统一持租、块缓存与拼接的准确执行路径"
    )]
    fn render_tiled_leased(
        &self,
        plan: &RenderPlan,
        working: &Arc<CachedImage>,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        use lumicraft_core::tiles::{
            MIN_TILE_HEIGHT, MIN_TILE_WIDTH, SamplingGrid, prefix_dependencies,
            region_local_signature, target_dependencies, tile_grid_for, tile_output_bytes,
            tile_signature,
        };
        let target_window = match plan.target {
            RenderTarget::Full => None,
            RenderTarget::Region(region) => Some(region),
            // Scaled 是子区域缩放取样，与 Fit 一样不走逐块缓存（避免缩放后块键错配）。
            RenderTarget::Scaled { .. } | RenderTarget::Fit { .. } => return Ok(None),
        };
        // V4-14/6：胶片与共享邻域按带 halo 的整块区域求值一次，逐块重算会把每个
        // 小块都变成整幅 O 格邻域；直接交给区域/分带路径。
        // FIX10：图层树同样在完整 O 格上合成，逐块执行会在每个块重算整幅树求值，
        // 改为整幅求值一次后按目标取片。
        if plan.film_ops().is_some()
            || plan.recipe().effect_ops().is_some()
            || plan.has_effective_layer_tree()
        {
            return Ok(None);
        }
        let source = Extent::new(working.image.width(), working.image.height());
        let warp = plan.recipe().has_effective_warp();
        let output = plan.geometry(source)?.output();
        let window = target_window.unwrap_or(lumicraft_core::PixelRegion {
            x: 0,
            y: 0,
            width: output.width,
            height: output.height,
        });
        let (grid, assemble_lease) = if warp {
            if u64::from(window.width) * u64::from(window.height) > self.budget.config().max_pixels
            {
                return Err(ServiceError::BudgetOverLimit("work"));
            }
            if window.width == 0
                || window.height == 0
                || window
                    .x
                    .checked_add(window.width)
                    .is_none_or(|x| x > output.width)
                || window
                    .y
                    .checked_add(window.height)
                    .is_none_or(|y| y > output.height)
            {
                return Err(ServiceError::Exec(
                    lumicraft_core::ExecError::RegionOutside {
                        region: window,
                        bounds: (output.width, output.height),
                    },
                ));
            }
            let output_bytes = tile_output_bytes(window.width, window.height)
                .ok_or(ServiceError::Budget("tiled_output"))?;
            let work = output_bytes
                .checked_add(lumicraft_core::warp_source_stage_bytes(plan)?)
                .ok_or(ServiceError::Budget("warp_tile_overflow"))?;
            let (grid, lease) = self.choose_warp_tiles(plan, source, window, work)?;
            (grid, Some(lease))
        } else {
            let Some((width, height)) = self.choose_tile_size()? else {
                return Ok(None);
            };
            (tile_grid_for(plan, source, width, height)?, None)
        };
        debug_assert!(grid.tile_width >= MIN_TILE_WIDTH && grid.tile_height >= MIN_TILE_HEIGHT);
        let block_bytes = tile_output_bytes(grid.tile_width, grid.tile_height)
            .ok_or(ServiceError::Budget("tile_overflow"))?;
        let grid_desc = SamplingGrid::of(
            &plan.target,
            plan.output_extent(source).map_err(ServiceError::Document)?,
        );
        let canonical_develop = plan.snapshot.canonical_develop();
        let upstream = WorkKey::new(
            "develop",
            prefix_dependencies(&canonical_develop, &plan.contracts()),
        );
        let mut out = lumicraft_core::WorkingImage::zeros(
            target_window.map_or(grid.domain.width, |r| r.width),
            target_window.map_or(grid.domain.height, |r| r.height),
        )
        .map_err(|_| ServiceError::Budget("tiled_output"))?;
        let stages = lumicraft_core::SourceStages::of(plan, &working.image).map(|s| match cancel {
            Some(check) => s.with_cancel(check),
            None => s,
        });
        for tile in grid.covering_iter(window) {
            if cancel.is_some_and(|check| check()) {
                return Err(ServiceError::Cancelled("tiles"));
            }
            let sig = tile_signature(&grid_desc, tile, plan.framing());
            // 该块足迹：既用于键（只叠加相交笔画），也用于未命中时记入缓存。
            let footprint = lumicraft_core::tiles::input_footprint_for(
                plan,
                source,
                tile,
                !warp && plan.c08_active(),
            )
            .map_err(ServiceError::Document)?;
            let local_sig = region_local_signature(plan, footprint.source, source);
            let key = WorkKey::new(
                "target",
                target_dependencies(plan, source, &grid_desc, tile, &upstream, &sig, &local_sig),
            );
            let block = {
                let mut cache = lock(&self.block_cache)?;
                cache.get(&key)
            };
            let piece = if let Some(hit) = block {
                hit
            } else {
                // 分配前先租本块输出额度；执行成功把同一租约移交给缓存块，命中者
                // 成为最后持有者后退租。预算不足时在分配前失败，不改精度/效果。
                let (lease, _warp_scratch) = if warp {
                    let (out_bytes, read_bytes) = Self::warp_tile_bytes(plan, source, tile)?;
                    let spec = [(
                        BudgetKind::Work,
                        out_bytes
                            .checked_add(read_bytes)
                            .ok_or(ServiceError::Budget("warp_tile_overflow"))?,
                    )];
                    let mut reservation = match self.budget.reserve(&spec) {
                        Err(ServiceError::Budget(_)) => {
                            lock(&self.block_cache)?.clear();
                            match self.budget.reserve(&spec) {
                                Ok(reservation) => reservation,
                                Err(error) => {
                                    let requested = spec.first().map_or(0, |(_, b)| *b);
                                    self.emit_work_reject("execute.warp_tile", requested, &error);
                                    return Err(error);
                                }
                            }
                        }
                        Err(error) => {
                            let requested = spec.first().map_or(0, |(_, b)| *b);
                            self.emit_work_reject("execute.warp_tile", requested, &error);
                            return Err(error);
                        }
                        Ok(reservation) => reservation,
                    };
                    self.trace.emit("warp.tile_read", TraceContext::source(plan.snapshot.source.as_hex()), 0,
                        &format!("O={},{},{}x{} prefix={},{},{}x{} source_window_bytes={read_bytes} analytic=1 grid_bytes=0",
                            tile.x, tile.y, tile.width, tile.height,
                            footprint.source.x, footprint.source.y, footprint.source.width, footprint.source.height));
                    (
                        reservation.take(BudgetKind::Work, out_bytes)?,
                        Some(reservation),
                    )
                } else {
                    (
                        match self.budget.try_acquire(BudgetKind::Work, block_bytes) {
                            Ok(lease) => lease,
                            Err(error) => {
                                self.emit_work_reject("execute.block", block_bytes, &error);
                                return Err(error);
                            }
                        },
                        None,
                    )
                };
                let region_plan = RenderPlan::for_target(
                    plan.recipe().clone(),
                    &plan.snapshot,
                    RenderTarget::Region(tile),
                )
                .map_err(ServiceError::Plan)?;
                let pixels = lumicraft_core::execute_plan_with_stages(
                    &region_plan,
                    &working.image,
                    self.budget.config().max_pixels,
                    stages.as_ref(),
                )?;
                lock(&self.block_cache)?.insert_with_lease(key, pixels, footprint, lease)
            };
            // 块可伸出 Region 左/上边；只拷贝真正与交付区域相交的像素。
            for y in 0..piece.image.height() {
                let Some(dy) = (tile.y + y).checked_sub(window.y) else {
                    continue;
                };
                if dy >= out.height() {
                    continue;
                }
                for x in 0..piece.image.width() {
                    let Some(dx) = (tile.x + x).checked_sub(window.x) else {
                        continue;
                    };
                    if dx >= out.width() {
                        continue;
                    }
                    let px = piece.image.pixel(x, y).unwrap_or([0.0; 4]);
                    out.set_pixel(dx, dy, px);
                }
            }
        }
        Ok(Some(RenderedWork {
            image: out,
            _lease: assemble_lease,
            fast: None,
        }))
    }

    fn working_for(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &RenderPlan,
    ) -> Result<Arc<CachedImage>, ServiceError> {
        self.working_for_with(source, bytes, plan, &mut None)
    }

    /// C32：与 [`Self::working_for`] 相同，但工作图租约可从已获准任务的预留拆借，
    /// 避免正式入口的准入预留与实际分配双重计费。既有调用点传 `None` 时行为不变。
    fn working_for_with(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &RenderPlan,
        lease: &mut Option<&mut LeaseSource<'_>>,
    ) -> Result<Arc<CachedImage>, ServiceError> {
        let interpreted = Self::source_for_hdr_plan(source, plan)?;
        let source = interpreted.as_deref().unwrap_or(source);
        // 缓存的是**显影工作图**，按键只含实际影响它的上游项：改裁剪或改局部渐变
        // 都不该重跑 RAW 显影，而带局部效果的像素也绝不能被这个缓存复用出去。
        // 键与实际显影参数都从同一份编译配置取，避免诊断再解释一次快照。
        let key = plan.develop_key();
        let ctx = TraceContext::source(session_label(source));
        if let Some(hit) = lock(&self.cache)?.get(&key) {
            self.trace.emit("cache", ctx, 0, "hit");
            return Ok(hit);
        }
        self.trace.emit("cache", ctx, 0, "miss");
        // V3-01/T01：普通图先尝试从曝光前底图派生（改 EV 只 clone + 一次增益）。
        // 只在普通图且派生彻底成功时走快路径；任何环节失败原样回退下面的解码路径。
        if source.source_kind() == lumicraft_core::SourceKind::Ordinary
            && (!source.is_hdr() || plan.develop_inputs().exposure_ev != 0.0)
            && let Some(derived) = self.derive_ordinary_working(source, bytes, plan, &key)?
        {
            return Ok(derived);
        }
        let needed =
            ResourceBudget::estimate_work_bytes(source.effective_size.0, source.effective_size.1)?;
        // 普通图解码会同时持有存储方向的 RGBA16 样本（8 B／像素）与唯一浮点图：
        // 先按两者之和腾退空闲缓存并逐项预留，转换结束释放样本后再交给缓存持有。
        let samples = match source.source_kind() {
            lumicraft_core::SourceKind::Ordinary => {
                let bytes = u64::from(source.effective_size.0)
                    .checked_mul(u64::from(source.effective_size.1))
                    .and_then(|pixels| pixels.checked_mul(if source.is_hdr() { 32 } else { 8 }))
                    .ok_or(ServiceError::Budget("work_overflow"))?;
                Some(bytes)
            }
            // RAW 解码器的内部占用不冒充已知工作缓冲
            lumicraft_core::SourceKind::Raw => None,
        };
        let peak = needed
            .checked_add(samples.unwrap_or(0))
            .ok_or(ServiceError::Budget("work_overflow"))?;
        let _ = lock(&self.cache)?.reserve(peak);
        if lease.is_none() {
            self.reclaim_work_for(peak)?;
        }
        // C31/T07：预算不够时在分配之前就失败。工作图的租约从解码前一直持有，
        // 解码成功后把**同一租约**移交缓存条目（消除"预检 drop 后裸分配、到
        // insert 才补账"的窗口）。原生样本租约独立，转换结束即退。
        // C32：正式入口的预留已覆盖 samples + work 的峰值，这里从同一预留拆借；
        // 既有路径（lease=None）仍直接从账本申请，行为不变。
        let decode_samples = match samples {
            Some(bytes) => match acquire_work(&self.budget, lease.as_deref_mut(), bytes) {
                Ok(lease) => Some(lease),
                Err(error) => {
                    self.emit_work_reject("develop.samples", bytes, &error);
                    return Err(error);
                }
            },
            None => None,
        };
        let work_lease = match acquire_work(&self.budget, lease.as_deref_mut(), needed) {
            Ok(lease) => lease,
            Err(error) => {
                self.emit_work_reject("develop.work_image", needed, &error);
                return Err(error);
            }
        };
        let result = self.develop_with_lease(source, bytes, plan, work_lease);
        drop(decode_samples);
        result
    }

    /// 保证 0 EV 全尺寸底图存在并返回共享引用（V3-01）。底图只依赖源身份/解释/版本，
    /// 与 EV、目标、下游参数无关，故可跨帧、跨目标共享；失败返回 None 让调用方降级。
    fn ensure_ordinary_base(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        base_key: &str,
    ) -> Result<Option<Arc<CachedImage>>, ServiceError> {
        if let Some(hit) = lock(&self.base_cache)?.get(base_key) {
            return Ok(Some(hit));
        }
        if source.is_hdr() {
            if let Some(hit) = lock(&self.cache)?.get(base_key) {
                return Ok(Some(hit));
            }
            if let Some(hit) = lock(&self.base_cache)?.get(base_key) {
                return Ok(Some(hit));
            }
            let peak = self.work_peak_bytes(source)?;
            self.reclaim_work_for(peak)?;
            let mut base = lock(&self.base_cache)?;
            if let Some(hit) = base.get(base_key) {
                return Ok(Some(hit));
            }
            let zero = exposure_plan(source, 0.0)?;
            let needed = ResourceBudget::estimate_work_bytes(
                source.effective_size.0,
                source.effective_size.1,
            )?;
            let Ok(lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
                return Ok(None);
            };
            let Ok(_samples) = self.budget.try_acquire(BudgetKind::Work, peak - needed) else {
                return Ok(None);
            };
            let Ok(image) = working_with_axes(
                source,
                bytes,
                &limits_from(self.budget.config()),
                &zero,
                RawAxes::default(),
            ) else {
                return Ok(None);
            };
            return base.insert_with_lease(base_key, image, lease).map(Some);
        }
        let peak = self.work_peak_bytes(source)?;
        self.reclaim_work_for(peak)?;
        let mut base = lock(&self.base_cache)?;
        if let Some(hit) = base.get(base_key) {
            return Ok(Some(hit));
        }
        // 与正式显影使用同一 0 EV 线性解释，样本与浮点输出均在分配前记账。
        let zero = exposure_plan(source, 0.0)?;
        let needed =
            ResourceBudget::estimate_work_bytes(source.effective_size.0, source.effective_size.1)?;
        let Ok(lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
            return Ok(None);
        };
        let Ok(_samples) = self.budget.try_acquire(BudgetKind::Work, peak - needed) else {
            return Ok(None);
        };
        let Ok(image) = working_with_axes(
            source,
            bytes,
            &limits_from(self.budget.config()),
            &zero,
            RawAxes::default(),
        ) else {
            return Ok(None);
        };
        base.insert_with_lease(base_key, image, lease).map(Some)
    }

    /// Make room for a cold decode or export band by retiring recomputable
    /// cache entries only as needed. Live holders keep their leases.
    /// V4-25：排版整幅/预览重渲染遇 Work 预算拒绝时，释放空闲工作缓存后重试一次。
    /// 只驱逐无在途持有者的缓存条目，不改上限、成像配方或已确认结果。
    pub(crate) fn release_idle_work_caches(&self) -> bool {
        let mut released = false;
        for cache in [&self.base_cache, &self.fit_base_cache, &self.cache] {
            if let Ok(mut cache) = lock(cache) {
                while cache.evict_oldest_idle() {
                    released = true;
                }
            }
        }
        if let Ok(mut block) = lock(&self.block_cache) {
            block.clear();
        }
        released
    }

    fn reclaim_work_for(&self, bytes: u64) -> Result<(), ServiceError> {
        let available = || self.budget.available(BudgetKind::Work);
        for cache in [&self.base_cache, &self.fit_base_cache, &self.cache] {
            if bytes <= available() {
                return Ok(());
            }
            let mut cache = lock(cache)?;
            while bytes > available() && cache.evict_oldest_idle() {}
        }
        if bytes > available() {
            lock(&self.block_cache)?.clear();
        }
        Ok(())
    }

    /// V3-01/T02：RAW 适窗按视口出图。RAW 曝光参与显影，不能套 JPEG 的"底图+增益"；
    /// 但 `CIRAWFilter` 支持按尺度出图，适窗只渲染约 1/20 像素（实测 194→109ms）。
    /// 产物是预览专用小图：**不写入 `develop_key` 完整工作图缓存**，不供导出/分析使用。
    /// 曝光与白平衡仍按快照在显影里生效一次，与全尺寸路径同一配方。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "scale ∈ (0,1]、effective ≤ 16384，ceil 结果必在 u32 范围；f32 与 CIRAWFilter 对齐"
    )]
    fn try_raw_fit_fast(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        if !plan.can_raw_fit_fast() {
            return Ok(None);
        }
        self.raw_scaled_develop_work(source, bytes, plan)
    }

    /// V3-01/T02·V4-05：RAW 适窗按视口缩放显影（显影参数在 `CIRAWFilter` 里生效一次）。
    /// 入口不检查步骤数量：调用方决定仅显影一步（`try_raw_fit_fast`）还是
    /// 交互候选（后续逐像素步骤在适窗小图上按同一配方执行）。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "scale ∈ (0,1]、effective ≤ 16384，ceil 结果必在 u32 范围；f32 与 CIRAWFilter 对齐"
    )]
    fn raw_scaled_develop_work(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        const BASE_CACHE_MIN_PIXELS: u64 = 1_000_000;
        let lumicraft_core::RenderTarget::Fit { width, height } = plan.target else {
            return Ok(None);
        };
        if plan.has_generative() {
            return Ok(None);
        }
        let pixels = u64::from(source.effective_size.0) * u64::from(source.effective_size.1);
        if source.source_kind() != lumicraft_core::SourceKind::Raw
            || pixels < BASE_CACHE_MIN_PIXELS
            || width == 0
            || height == 0
        {
            return Ok(None);
        }
        // 尺度取宽高两轴较小者，保证缩放后两维都不超过目标视口。
        let scale = (f64::from(width) / f64::from(source.effective_size.0))
            .min(f64::from(height) / f64::from(source.effective_size.1));
        if !scale.is_finite() || scale <= 0.0 || scale > 1.0 {
            return Ok(None);
        }
        let ev = plan.develop_inputs();
        let settings = RawSettings {
            exposure_ev: ev.exposure_ev,
            temperature_offset: ev.temperature,
            tint_offset: ev.tint,
            develop: raw_develop_spec(source, plan),
        };
        settings.validate()?;
        // V3-04/2.5：暗角/紫边须在整幅浮点图上以未裁剪坐标施加（邻域与半径语义），
        // 缩放显影无法表达它们；此时退避到完整计划（全尺寸显影→算子→取样到适窗）。
        // 保留此显式检查：它是 develop 算子语义的一部分，不依赖 plan 步骤是否覆盖。
        if settings
            .develop
            .is_some_and(lumicraft_io::raw::RawDevelopSpec::needs_full_frame_postprocess)
        {
            return Ok(None);
        }
        let exif_orientation = match source.orientation {
            OrientationState::Missing => None,
            OrientationState::Declared(o) => Some(o.exif_value()),
            OrientationState::Illegal(_) => return Ok(None),
        };
        let req = RawRequest {
            bytes,
            container: source.container,
            settings,
            limits: &limits_from(self.budget.config()),
            exif_orientation,
        };
        // 分配前按缩放后像素申请 Work 租约：scaled render 的内部缓冲即最终图（零拷贝转移）。
        // 尺度为保守上限（ceil），宁可多租不低估峰值。
        let sw = (f64::from(source.effective_size.0) * scale).ceil() as u32;
        let sh = (f64::from(source.effective_size.1) * scale).ceil() as u32;
        let needed = ResourceBudget::estimate_work_bytes(sw.max(1), sh.max(1))?;
        let Ok(lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
            return Ok(None); // 预算不足降级到全尺寸既有路径
        };
        let Ok(out) = platform_developer().develop_scaled(&req, scale as f32) else {
            return Ok(None); // 尺寸/解码异常一律回退，不放宽校验
        };
        Ok(Some(RenderedWork {
            image: out.image,
            _lease: Some(lease),
            fast: None,
        }))
    }

    /// V4-5.5/2.2：完整 GPU 链不可用时的源阶段前缀 + CPU 尾段混合执行。
    ///
    /// 若计划可由 `RenderPlan::source_prefix_plan` 拆成 GPU 源网格前缀（基础光色/邻域/颜色，
    /// 必要时到线性径向局部）与 CPU 尾段（手动蒙版/局部、形变/构图、镜头/景深/动态模糊、
    /// 合成/图层、生成式、胶片/光效与目标取样），先在 GPU 上完成源网格前缀得到工作图，
    /// 再以同一计划运行尾部。单个尾段效果不再把整条基础链退回 CPU。
    #[allow(
        clippy::too_many_lines,
        reason = "普通图与 RAW 两条前缀分支共用同一目标/预算校验，集中一处与候选路径同构"
    )]
    fn try_gpu_source_prefix_tail(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
        cancel: Option<&dyn Fn() -> bool>,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        if source.is_hdr() || plan.color_chain().is_some() || plan.has_photo_blur() {
            return Ok(None);
        }
        let Some((chain, prefix)) = plan.source_prefix_plan() else {
            return Ok(None);
        };
        if chain.is_identity() {
            return Ok(None);
        }
        let (ew, eh) = source.effective_size;
        if ew == 0 || eh == 0 || u64::from(ew) * u64::from(eh) < GPU_PREVIEW_MIN_PIXELS {
            return Ok(None);
        }
        let needed = ResourceBudget::estimate_work_bytes(ew, eh)?;
        let Ok(lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
            return Ok(None);
        };
        let processed = match source.source_kind() {
            lumicraft_core::SourceKind::Ordinary => {
                let base_key = plan.snapshot.base_develop_key();
                let Some(base) = self.ensure_ordinary_base(source, bytes, &base_key)? else {
                    return Ok(None);
                };
                self.preview_gpu
                    .chain_on_image(Some(&base_key), &base.image, &chain)
            }
            lumicraft_core::SourceKind::Raw => {
                let ev = plan.develop_inputs();
                let settings = RawSettings {
                    exposure_ev: ev.exposure_ev,
                    temperature_offset: ev.temperature,
                    tint_offset: ev.tint,
                    develop: raw_develop_spec(source, plan),
                };
                settings.validate()?;
                let exif_orientation = match source.orientation {
                    OrientationState::Missing => None,
                    OrientationState::Declared(o) => Some(o.exif_value()),
                    OrientationState::Illegal(_) => return Ok(None),
                };
                let Some(uti) = source.container.ciraw_uti() else {
                    return Ok(None);
                };
                let filter_key = format!("{}:{uti}", source.identity.as_hex());
                let request = preview_metal::RawDevelopRequest {
                    settings,
                    scale: 1.0,
                    region: None,
                    exif_orientation,
                };
                self.preview_gpu.chain_on_raw(
                    &filter_key,
                    bytes.bytes(),
                    uti,
                    &request,
                    &chain,
                    (0.0, 0.0),
                    (ew, eh),
                )
            }
        };
        let Some(processed) = processed else {
            return Ok(None);
        };
        if processed.width() != ew || processed.height() != eh {
            return Ok(None);
        }
        let max_pixels = self.budget.config().max_pixels;
        let image =
            lumicraft_core::execute_tail_from_source(plan, &processed, prefix, max_pixels, cancel)?;
        drop(processed);
        drop(lease);
        Ok(Some(RenderedWork {
            image,
            _lease: None,
            fast: None,
        }))
    }

    /// V4-5.5/2.4：GPU 快路前按源像素估算纹理工作字节，先淘汰可重建的 CPU 空闲缓存腾出 Work 租约；
    /// 预算已足够时不驱逐，保持热缓存。
    fn reclaim_gpu_headroom(&self, source_pixels: u64) {
        let estimate = source_pixels.saturating_mul(32).min(800 * 1024 * 1024);
        let _ = self.reclaim_work_for(estimate);
    }

    /// V4-5.5/2.3：正式适窗帧（确认/松手补清）在完整源分辨率上执行 GPU 颜色链/邻域后面积缩放到适窗尺寸。
    ///
    /// 与 CPU 正式路径同一语义（邻域/颜色/局部均在源坐标全尺寸求值，再按面积权重缩放，
    /// 不对适窗小图近似）；只对可由颜色链完整表达、非 HDR 且源像素有界的计划启用，
    /// 超出阈值或含其他效果仍回退 CPU 完整求值。
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::collapsible_if,
        clippy::cast_precision_loss,
        reason = "普通图与 RAW 两条正式适窗 GPU 分支共用同一目标/预算校验；源坐标远小于 2^24；快/慢输出选择显式分层"
    )]
    fn try_formal_fit_gpu(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
        fast_display: bool,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        const FULL_GPU_MAX_PIXELS: u64 = 24_000_000;
        let lumicraft_core::RenderTarget::Fit { width, height } = plan.target else {
            return Ok(None);
        };
        if width == 0 || height == 0 || (source.is_hdr() && hdr_headroom.is_none()) {
            return Ok(None);
        }
        if plan.has_lens() || plan.placed_photo() || plan.has_generative() || plan.has_photo_blur()
        {
            return Ok(None);
        }
        let Some(chain) = plan.color_chain() else {
            return Ok(None);
        };
        let (ew, eh) = source.effective_size;
        let pixels = u64::from(ew) * u64::from(eh);
        if pixels == 0
            || pixels > FULL_GPU_MAX_PIXELS
            || !gpu_preview_eligible(source, hdr_headroom)
        {
            return Ok(None);
        }
        let (out_w, out_h) = lumicraft_core::exec::fit_extent((ew, eh), width, height);
        if out_w == 0 || out_h == 0 {
            return Ok(None);
        }
        let out_needed = ResourceBudget::estimate_work_bytes(out_w, out_h)?;
        let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, out_needed) else {
            return Ok(None);
        };
        match source.source_kind() {
            lumicraft_core::SourceKind::Ordinary => {
                let base_key = plan.snapshot.base_develop_key();
                let Some(base) = self.ensure_ordinary_base(source, bytes, &base_key)? else {
                    return Ok(None);
                };
                self.reclaim_gpu_headroom(pixels);
                let window = (0, 0, base.image.width(), base.image.height());
                if fast_display {
                    if let Some(fast) = self.preview_gpu.preview_on_region_scaled(
                        &base_key,
                        &base.image,
                        window,
                        window,
                        out_w,
                        out_h,
                        &chain,
                        native_color_space,
                        hdr_headroom,
                    ) {
                        if let Some(work) = fast_rendered_work(fast, Some(out_lease)) {
                            return Ok(Some(work));
                        }
                    }
                } else if let Some(image) = self.preview_gpu.chain_on_region_scaled(
                    &base_key,
                    &base.image,
                    window,
                    window,
                    out_w,
                    out_h,
                    &chain,
                ) {
                    return Ok(Some(RenderedWork {
                        image,
                        _lease: Some(out_lease),
                        fast: None,
                    }));
                }
                Ok(None)
            }
            lumicraft_core::SourceKind::Raw => {
                let ev = plan.develop_inputs();
                let settings = RawSettings {
                    exposure_ev: ev.exposure_ev,
                    temperature_offset: ev.temperature,
                    tint_offset: ev.tint,
                    develop: raw_develop_spec(source, plan),
                };
                settings.validate()?;
                let exif_orientation = match source.orientation {
                    OrientationState::Missing => None,
                    OrientationState::Declared(o) => Some(o.exif_value()),
                    OrientationState::Illegal(_) => return Ok(None),
                };
                let Some(uti) = source.container.ciraw_uti() else {
                    return Ok(None);
                };
                let filter_key = format!("{}:{uti}", source.identity.as_hex());
                let request = preview_metal::RawDevelopRequest {
                    settings,
                    scale: 1.0,
                    region: None,
                    exif_orientation,
                };
                let window = (0, 0, ew, eh);
                self.reclaim_gpu_headroom(pixels);
                if fast_display {
                    if let Some(fast) = self.preview_gpu.preview_on_raw_scaled(
                        &filter_key,
                        bytes.bytes(),
                        uti,
                        &request,
                        &chain,
                        (0.0, 0.0),
                        (ew, eh),
                        window,
                        out_w,
                        out_h,
                        native_color_space,
                        hdr_headroom,
                    ) {
                        if let Some(work) = fast_rendered_work(fast, Some(out_lease)) {
                            return Ok(Some(work));
                        }
                    }
                } else if let Some(image) = self.preview_gpu.chain_on_raw_scaled(
                    &filter_key,
                    bytes.bytes(),
                    uti,
                    &request,
                    &chain,
                    (0.0, 0.0),
                    (ew, eh),
                    window,
                    out_w,
                    out_h,
                ) {
                    return Ok(Some(RenderedWork {
                        image,
                        _lease: Some(out_lease),
                        fast: None,
                    }));
                }
                Ok(None)
            }
        }
    }

    /// V4-5.5/2.2：RAW 适窗候选在 GPU 上直接缩放显影到纹理并执行完整颜色链。
    ///
    /// 与 CPU 路径同一显影设置/尺度/方向；滤镜按内容身份跨帧复用。仅当源为 RAW、
    /// 计划可由颜色链完整表达且缩放结果达到 GPU 最小像素门槛时启用。
    #[allow(
        clippy::too_many_arguments,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        clippy::too_many_lines,
        reason = "尺度换算与 CIRAWFilter 对齐；有界尺寸结果必在 u32 范围；快/慢输出分支共用前置校验"
    )]
    fn gpu_raw_fit_chain(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
        chain: &lumicraft_core::ColorChain,
        fast_display: bool,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        const GPU_MIN_PIXELS: u64 = 300_000;
        const BASE_CACHE_MIN_PIXELS: u64 = 1_000_000;
        let lumicraft_core::RenderTarget::Fit { width, height } = plan.target else {
            return Ok(None);
        };
        if plan.has_generative() || source.source_kind() != lumicraft_core::SourceKind::Raw {
            return Ok(None);
        }
        let pixels = u64::from(source.effective_size.0) * u64::from(source.effective_size.1);
        if pixels < BASE_CACHE_MIN_PIXELS || width == 0 || height == 0 {
            return Ok(None);
        }
        let scale = (f64::from(width) / f64::from(source.effective_size.0))
            .min(f64::from(height) / f64::from(source.effective_size.1));
        if !scale.is_finite() || scale <= 0.0 || scale > 1.0 {
            return Ok(None);
        }
        let ev = plan.develop_inputs();
        let settings = RawSettings {
            exposure_ev: ev.exposure_ev,
            temperature_offset: ev.temperature,
            tint_offset: ev.tint,
            develop: raw_develop_spec(source, plan),
        };
        settings.validate()?;
        let exif_orientation = match source.orientation {
            OrientationState::Missing => None,
            OrientationState::Declared(o) => Some(o.exif_value()),
            OrientationState::Illegal(_) => return Ok(None),
        };
        let Some(uti) = source.container.ciraw_uti() else {
            return Ok(None);
        };
        let sw = (f64::from(source.effective_size.0) * scale).ceil() as u32;
        let sh = (f64::from(source.effective_size.1) * scale).ceil() as u32;
        if u64::from(sw) * u64::from(sh) < GPU_MIN_PIXELS {
            return Ok(None);
        }
        let needed = ResourceBudget::estimate_work_bytes(sw.max(1), sh.max(1))?;
        let Ok(lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
            return Ok(None);
        };
        let filter_key = format!("{}:{uti}", source.identity.as_hex());
        let request = preview_metal::RawDevelopRequest {
            settings,
            scale: scale as f32,
            region: None,
            exif_orientation,
        };
        let (image_w, image_h, fast, image) = if fast_display {
            let Some(fast) = self.preview_gpu.preview_on_raw(
                &filter_key,
                bytes.bytes(),
                uti,
                &request,
                chain,
                (0.0, 0.0),
                (sw, sh),
                None,
                native_color_space,
                hdr_headroom,
            ) else {
                return Ok(None);
            };
            (fast.width, fast.height, Some(fast), None)
        } else {
            let Some(image) = self.preview_gpu.chain_on_raw(
                &filter_key,
                bytes.bytes(),
                uti,
                &request,
                chain,
                (0.0, 0.0),
                (sw, sh),
            ) else {
                return Ok(None);
            };
            let (w, h) = (image.width(), image.height());
            (w, h, None, Some(image))
        };
        let actual = ResourceBudget::estimate_work_bytes(image_w, image_h)?;
        let lease = if actual > needed {
            drop(lease);
            match self.budget.try_acquire(BudgetKind::Work, actual) {
                Ok(lease) => lease,
                Err(_) => return Ok(None),
            }
        } else {
            lease
        };
        if let Some(fast) = fast {
            return Ok(fast_rendered_work(fast, Some(lease)));
        }
        let Some(image) = image else {
            return Ok(None);
        };
        Ok(Some(RenderedWork {
            image,
            _lease: Some(lease),
            fast: None,
        }))
    }

    /// V4-05/T3.4：全局曝光等活跃手势候选的适窗交互求值。
    ///
    /// 适用条件（全部满足才启用，否则返回 `None` 回退完整正式路径）：
    /// - 请求是活跃全局手势的候选且目标为 `Fit`；观察为 `after`、无裁框/构图/局部/修补/
    ///   邻域/LUT/胶片/合成/镜头/生成式等非逐像素步骤（白名单 `PlanStep`）；
    /// - 非 HDR 源；预算可获准（资源紧张回退完整路径）。
    ///
    /// 实现：同一份配方与算子先在适窗分辨率取底图（普通图 = 缓存的 0 EV 适窗底图 + 同一
    /// `ExposurePlan` 增益；RAW = 同参数缩放显影），再以 `RenderTarget::Full` 执行同配方
    /// （`PointOps`/曲线/混色等逐像素步骤），因此完整效果保留、颜色与覆盖同源。
    /// 与正式路径的唯一差异是缩放与非线性逐像素步骤的先后（交互近似，已记录）；
    /// 松手后的确认帧不再带手势范围，回到完整正式求值，100% 保持真实细节。
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::collapsible_if,
        reason = "两类源（RAW 缩放显影 / 普通图适窗底图）共用同一白名单与预算退回分支；快/慢输出选择显式分层"
    )]
    fn try_interactive_fit_candidate(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
        cancel: Option<&dyn Fn() -> bool>,
        fast_display: bool,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        use lumicraft_core::PlanStep;
        // V4-05：全局逐像素链在 GPU 上按同一配方求值（仅够大的适窗画面与可完整表达的链）；
        // 无法表达、设备不可用或预算不足时返回 None 走下方 CPU 候选，语义与输出仍正确。
        const GPU_MIN_PIXELS: u64 = 300_000;
        let lumicraft_core::RenderTarget::Fit { width, height } = plan.target else {
            return Ok(None);
        };
        if !gpu_preview_eligible(source, hdr_headroom) {
            return Ok(None);
        }
        if width == 0 || height == 0 || (source.is_hdr() && hdr_headroom.is_none()) {
            return Ok(None);
        }
        if plan.has_lens() || plan.placed_photo() || plan.has_generative() || plan.has_photo_blur()
        {
            return Ok(None);
        }
        let pointwise = plan.steps.iter().all(|step| {
            matches!(
                step,
                PlanStep::NormalizeInput
                    | PlanStep::WorkingLinearGain { .. }
                    | PlanStep::OrdinaryWhiteBalance { .. }
                    | PlanStep::DevelopRaw { .. }
                    | PlanStep::HdrHighlight { .. }
                    | PlanStep::LightAdjustments(_)
                    | PlanStep::ContrastAdjustment(_)
                    | PlanStep::VibranceAdjustment(_)
                    | PlanStep::SaturationAdjustment(_)
                    | PlanStep::LumaCurve
                    | PlanStep::Curves
                    | PlanStep::ColorMix
                    | PlanStep::Split
                    | PlanStep::Grading
                    | PlanStep::Monochrome
            )
        });
        let max_pixels = self.budget.config().max_pixels;
        let small_plan = lumicraft_core::RenderPlan::for_target(
            plan.recipe().clone(),
            &plan.snapshot,
            lumicraft_core::RenderTarget::Full,
        )?;
        let gpu_chain = small_plan.pointwise_chain();
        let color_chain = small_plan.color_chain();
        if !pointwise && color_chain.is_none() {
            return Ok(None);
        }
        if color_chain.is_none() && gpu_chain.is_none() {
            // 手动蒙版/非线形局部等两类 GPU 链都无法表达时交给后续源前缀+尾段或完整路径。
            return Ok(None);
        }
        // V4-5.5/4.2：基础光色也走统一 GPU 颜色链 + 原生直出，避免 L0/L1 在适窗
        // 反复回读 f32 工作图并做 CPU 显示编码/直方图；链不可表达时仍回退旧后端。
        let chain_gpu = color_chain.as_ref();
        match source.source_kind() {
            lumicraft_core::SourceKind::Raw => {
                if let Some(chain) = chain_gpu
                    && let Some(fast) = self.gpu_raw_fit_chain(
                        source,
                        bytes,
                        plan,
                        chain,
                        fast_display,
                        native_color_space,
                        hdr_headroom,
                    )?
                {
                    return Ok(Some(fast));
                }
                if !pointwise {
                    return Ok(None);
                }
                let Some(scaled) = self.raw_scaled_develop_work(source, bytes, plan)? else {
                    return Ok(None);
                };
                let (sw, sh) = (scaled.image.width(), scaled.image.height());
                let needed = ResourceBudget::estimate_work_bytes(sw.max(1), sh.max(1))?;
                if u64::from(sw) * u64::from(sh) >= GPU_MIN_PIXELS
                    && let Some(chain) = gpu_chain
                    && let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, needed)
                    && let Some(image) =
                        self.pointwise_gpu
                            .execute(&chain, &scaled.image, None, Some(&self.budget))
                {
                    return Ok(Some(RenderedWork {
                        image,
                        _lease: Some(out_lease),
                        fast: None,
                    }));
                }
                let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
                    return Ok(None);
                };
                let stages =
                    SourceStages::of(&small_plan, &scaled.image).map(|stages| match cancel {
                        Some(check) => stages.with_cancel(check),
                        None => stages,
                    });
                let image = lumicraft_core::exec::execute_plan_with_cancel(
                    &small_plan,
                    &scaled.image,
                    max_pixels,
                    stages.as_ref(),
                    cancel,
                )?;
                Ok(Some(RenderedWork {
                    image,
                    _lease: Some(out_lease),
                    fast: None,
                }))
            }
            lumicraft_core::SourceKind::Ordinary => {
                let base_key = plan.snapshot.base_develop_key();
                let Some(base) = self.ensure_ordinary_base(source, bytes, &base_key)? else {
                    return Ok(None);
                };
                let fit_key = format!("{base_key}:{width}x{height}");
                {
                    let mut fit = lock(&self.fit_base_cache)?;
                    if fit.get(&fit_key).is_none() {
                        // 0 EV、无下游步骤的适窗底图：与纯曝光快路径同一口径，逐像素步骤随后施加。
                        let mut zero = plan.snapshot.clone();
                        zero.params = lumicraft_core::ParamSet::new();
                        zero.curves = lumicraft_core::Curves::default();
                        zero.color_mix = lumicraft_core::ColorMix::default();
                        zero.hdr = None;
                        zero.light_color = None;
                        zero.local_regions.clear();
                        zero.repair_spots.clear();
                        zero.sampled_repairs = None;
                        zero.portrait = None;
                        zero.refine = None;
                        zero.photo_blur = None;
                        zero.creative_style = None;
                        zero.film_style = None;
                        zero.composition = None;
                        zero.layer_composition = None;
                        zero.generative = None;
                        zero.external_refs.clear();
                        zero.local_lut = None;
                        zero.lut_stack = None;
                        zero.crop = None;
                        zero.framing = lumicraft_core::Framing::NEUTRAL;
                        zero.frame_extras = None;
                        zero.manual_masks = None;
                        let zero_plan = lumicraft_core::RenderPlan::compile_with_ranges(
                            &zero,
                            lumicraft_core::RenderTarget::Fit { width, height },
                            &[],
                            None,
                            None,
                            None,
                            None,
                            None,
                            &[],
                            None,
                            None,
                            &[],
                        )?;
                        let Ok(scaled) =
                            lumicraft_core::exec::execute_plan(&zero_plan, &base.image, max_pixels)
                        else {
                            return Ok(None);
                        };
                        if fit.insert(&fit_key, scaled).is_err() {
                            return Ok(None);
                        }
                    }
                }
                let Some(fit_base) = lock(&self.fit_base_cache)?.get(&fit_key) else {
                    return Ok(None);
                };
                let (fw, fh) = (fit_base.image.width(), fit_base.image.height());
                if let Ok(needed) = ResourceBudget::estimate_work_bytes(fw.max(1), fh.max(1)) {
                    let _ = self.reclaim_work_for(needed.saturating_mul(4));
                }
                if u64::from(fw) * u64::from(fh) >= GPU_MIN_PIXELS
                    && let Some(chain) = chain_gpu
                    && let Ok(out_lease) = self.budget.try_acquire(
                        BudgetKind::Work,
                        ResourceBudget::estimate_work_bytes(fw.max(1), fh.max(1))?,
                    )
                {
                    if fast_display {
                        if let Some(fast) = self.preview_gpu.preview_on_image(
                            Some(&fit_key),
                            &fit_base.image,
                            chain,
                            native_color_space,
                            hdr_headroom,
                        ) {
                            if let Some(work) = fast_rendered_work(fast, Some(out_lease)) {
                                return Ok(Some(work));
                            }
                        }
                    } else if let Some(image) =
                        self.preview_gpu
                            .chain_on_image(Some(&fit_key), &fit_base.image, chain)
                    {
                        return Ok(Some(RenderedWork {
                            image,
                            _lease: Some(out_lease),
                            fast: None,
                        }));
                    }
                }
                if u64::from(fw) * u64::from(fh) >= GPU_MIN_PIXELS
                    && let Some(chain) = gpu_chain
                    && let Ok(out_lease) = self.budget.try_acquire(
                        BudgetKind::Work,
                        ResourceBudget::estimate_work_bytes(fw.max(1), fh.max(1))?,
                    )
                    && let Some(image) = self.pointwise_gpu.execute(
                        &chain,
                        &fit_base.image,
                        Some(&fit_key),
                        Some(&self.budget),
                    )
                {
                    return Ok(Some(RenderedWork {
                        image,
                        _lease: Some(out_lease),
                        fast: None,
                    }));
                }
                if !pointwise {
                    return Ok(None);
                }
                let mut image = fit_base.image.clone();
                let ev = plan.develop_inputs().exposure_ev;
                let exposure = exposure_plan(source, ev)?;
                exposure.apply_working(&mut image);
                let needed = ResourceBudget::estimate_work_bytes(image.width(), image.height())?;
                let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
                    return Ok(None);
                };
                let stages = SourceStages::of(&small_plan, &image).map(|stages| match cancel {
                    Some(check) => stages.with_cancel(check),
                    None => stages,
                });
                let out = lumicraft_core::exec::execute_plan_with_cancel(
                    &small_plan,
                    &image,
                    max_pixels,
                    stages.as_ref(),
                    cancel,
                )?;
                Ok(Some(RenderedWork {
                    image: out,
                    _lease: Some(out_lease),
                    fast: None,
                }))
            }
        }
    }

    /// V4-05：100% 与自定倍率交互候选的区域求值（3.4 补充）。
    ///
    /// 仅当目标为 `Region` 或 `Scaled`、观察为 after（由调用方 `interactive` 与计划白名单
    /// 约束）、源非 HDR、且整条成像链可由 `PointwiseChain` 完整表达时启用；否则返回
    /// `None` 回退完整正式路径。与正式路径逐像素一致（同一配方、同一算子顺序、同一浮点
    /// 运算；点算子均与源坐标无关，区域坐标系平移不改变结果）：
    /// - 普通图：0 EV 全尺寸底图（已缓存）取区域 → 同一曝光增益 → 同一点算子；
    /// - RAW：区域显影（同一滤镜设置与全尺寸输出，只裁出该区域，像素与整幅一致）→
    ///   同一点算子。
    ///
    /// 只省掉视口以外的全尺寸工作图派生/显影与逐像素计算，不改任何像素值。
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::collapsible_if,
        clippy::cast_precision_loss,
        reason = "普通图与 RAW 两条区域求值分支共用同一白名单/区域校验/预算口径；源坐标远小于 2^24；快/慢输出选择显式分层"
    )]
    fn try_interactive_region_candidate(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
        cancel: Option<&dyn Fn() -> bool>,
        fast_display: bool,
        native_color_space: Option<i32>,
        hdr_headroom: Option<f32>,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        use lumicraft_core::RenderTarget;
        if plan.has_photo_blur() {
            return Ok(None);
        }
        let direct_region = matches!(plan.target, RenderTarget::Region(_));
        let (region, output_target, out_w, out_h) = match plan.target {
            RenderTarget::Region(region) => {
                (region, RenderTarget::Full, region.width, region.height)
            }
            RenderTarget::Scaled {
                region,
                width,
                height,
            } => {
                if width == 0 || height == 0 {
                    return Ok(None);
                }
                (
                    region,
                    RenderTarget::Scaled {
                        region: lumicraft_core::PixelRegion {
                            x: 0,
                            y: 0,
                            width: region.width,
                            height: region.height,
                        },
                        width,
                        height,
                    },
                    width,
                    height,
                )
            }
            _ => return Ok(None),
        };
        if region.width == 0 || region.height == 0 || (source.is_hdr() && hdr_headroom.is_none()) {
            return Ok(None);
        }
        if !gpu_preview_eligible(source, hdr_headroom) {
            return Ok(None);
        }
        let color_chain = plan.color_chain();
        let pointwise_ok = plan.pointwise_chain().is_some();
        if color_chain.is_none() && !pointwise_ok {
            return Ok(None);
        }
        let chain_gpu = color_chain.as_ref();
        let (rw, rh) = (region.width, region.height);
        let in_bounds = region
            .x
            .checked_add(rw)
            .is_some_and(|right| right <= source.effective_size.0)
            && region
                .y
                .checked_add(rh)
                .is_some_and(|bottom| bottom <= source.effective_size.1);
        if !in_bounds {
            return Ok(None);
        }
        let halo = chain_gpu.map_or(0, |chain| {
            chain.spatial_halo(source.effective_size.0, source.effective_size.1)
        }) + u32::from(raw_defringe_active(source, plan));
        let expanded = if halo > 0 {
            let x0 = region.x.saturating_sub(halo);
            let y0 = region.y.saturating_sub(halo);
            let x1 = (region.x + rw + halo).min(source.effective_size.0);
            let y1 = (region.y + rh + halo).min(source.effective_size.1);
            (x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
        } else {
            (region.x, region.y, rw, rh)
        };
        let small_plan = lumicraft_core::RenderPlan::for_target(
            plan.recipe().clone(),
            &plan.snapshot,
            output_target,
        )?;
        let max_pixels = self.budget.config().max_pixels;
        let needed = ResourceBudget::estimate_work_bytes(rw, rh)?;
        let out_needed = ResourceBudget::estimate_work_bytes(out_w, out_h)?;
        let row_samples = usize::try_from(u64::from(rw) * 4)
            .map_err(|_| ServiceError::Budget("work_overflow"))?;
        let roi_len = row_samples
            .checked_mul(usize::try_from(rh).map_err(|_| ServiceError::Budget("work_overflow"))?)
            .ok_or(ServiceError::Budget("work_overflow"))?;
        self.reclaim_gpu_headroom(u64::from(rw) * u64::from(rh));
        match source.source_kind() {
            lumicraft_core::SourceKind::Ordinary => {
                let base_key = plan.snapshot.base_develop_key();
                let Some(base) = self.ensure_ordinary_base(source, bytes, &base_key)? else {
                    return Ok(None);
                };
                if let Some(chain) = chain_gpu
                    && let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, out_needed)
                {
                    let visible = (halo > 0).then_some((
                        region.x - expanded.0,
                        region.y - expanded.1,
                        rw,
                        rh,
                    ));
                    if direct_region && fast_display {
                        if let Some(fast) = self.preview_gpu.preview_on_region(
                            &base_key,
                            &base.image,
                            expanded,
                            chain,
                            visible,
                            native_color_space,
                            hdr_headroom,
                        ) {
                            if let Some(work) = fast_rendered_work(fast, Some(out_lease)) {
                                return Ok(Some(work));
                            }
                        }
                    } else if direct_region {
                        if let Some(image) = self.preview_gpu.chain_on_region(
                            &base_key,
                            &base.image,
                            expanded,
                            chain,
                        ) {
                            let image = if halo > 0 {
                                crop_working(
                                    &image,
                                    region.x - expanded.0,
                                    region.y - expanded.1,
                                    rw,
                                    rh,
                                )
                            } else {
                                Some(image)
                            };
                            if let Some(image) = image {
                                return Ok(Some(RenderedWork {
                                    image,
                                    _lease: Some(out_lease),
                                    fast: None,
                                }));
                            }
                        }
                    } else if fast_display {
                        if let Some(fast) = self.preview_gpu.preview_on_region_scaled(
                            &base_key,
                            &base.image,
                            expanded,
                            (region.x - expanded.0, region.y - expanded.1, rw, rh),
                            out_w,
                            out_h,
                            chain,
                            native_color_space,
                            hdr_headroom,
                        ) {
                            if let Some(work) = fast_rendered_work(fast, Some(out_lease)) {
                                return Ok(Some(work));
                            }
                        }
                    } else if let Some(image) = self.preview_gpu.chain_on_region_scaled(
                        &base_key,
                        &base.image,
                        expanded,
                        (region.x - expanded.0, region.y - expanded.1, rw, rh),
                        out_w,
                        out_h,
                        chain,
                    ) {
                        return Ok(Some(RenderedWork {
                            image,
                            _lease: Some(out_lease),
                            fast: None,
                        }));
                    }
                }
                if !pointwise_ok {
                    return Ok(None);
                }
                let Ok(roi_lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
                    return Ok(None);
                };
                let base_slice = base.image.as_slice();
                let base_stride = base.image.stride();
                let mut data = vec![0f32; roi_len];
                for row in 0..rh as usize {
                    let src_start = (region.y as usize + row) * base_stride + region.x as usize * 4;
                    let src_end = src_start + row_samples;
                    if src_end > base_slice.len() {
                        return Ok(None);
                    }
                    data[row * row_samples..(row + 1) * row_samples]
                        .copy_from_slice(&base_slice[src_start..src_end]);
                }
                let Ok(mut roi) =
                    lumicraft_core::WorkingImage::from_samples(rw, rh, row_samples, data)
                else {
                    return Ok(None);
                };
                // 与正式路径同一曝光步骤：0 EV 底图 + 一次线性增益。
                let exposure = exposure_plan(source, plan.develop_inputs().exposure_ev)?;
                exposure.apply_working(&mut roi);
                let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, out_needed) else {
                    return Ok(None);
                };
                let Ok(image) = lumicraft_core::exec::execute_plan_with_cancel(
                    &small_plan,
                    &roi,
                    max_pixels,
                    None,
                    cancel,
                ) else {
                    return Ok(None);
                };
                drop(roi_lease);
                Ok(Some(RenderedWork {
                    image,
                    _lease: Some(out_lease),
                    fast: None,
                }))
            }
            lumicraft_core::SourceKind::Raw => {
                let ev = plan.develop_inputs();
                let settings = RawSettings {
                    exposure_ev: ev.exposure_ev,
                    temperature_offset: ev.temperature,
                    tint_offset: ev.tint,
                    develop: raw_develop_spec(source, plan),
                };
                settings.validate()?;
                let exif_orientation = match source.orientation {
                    OrientationState::Missing => None,
                    OrientationState::Declared(o) => Some(o.exif_value()),
                    OrientationState::Illegal(_) => return Ok(None),
                };
                if let Some(chain) = chain_gpu
                    && let Some(uti) = source.container.ciraw_uti()
                {
                    let filter_key = format!("{}:{uti}", source.identity.as_hex());
                    let request = preview_metal::RawDevelopRequest {
                        settings,
                        scale: 1.0,
                        region: Some(expanded),
                        exif_orientation,
                    };
                    let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, out_needed)
                    else {
                        return Ok(None);
                    };
                    let visible = (halo > 0).then_some((
                        region.x - expanded.0,
                        region.y - expanded.1,
                        rw,
                        rh,
                    ));
                    if direct_region && fast_display {
                        if let Some(fast) = self.preview_gpu.preview_on_raw(
                            &filter_key,
                            bytes.bytes(),
                            uti,
                            &request,
                            chain,
                            (expanded.0 as f32, expanded.1 as f32),
                            (source.effective_size.0, source.effective_size.1),
                            visible,
                            native_color_space,
                            hdr_headroom,
                        ) {
                            if let Some(work) = fast_rendered_work(fast, Some(out_lease)) {
                                return Ok(Some(work));
                            }
                        }
                    } else if direct_region {
                        if let Some(image) = self.preview_gpu.chain_on_raw(
                            &filter_key,
                            bytes.bytes(),
                            uti,
                            &request,
                            chain,
                            (expanded.0 as f32, expanded.1 as f32),
                            (source.effective_size.0, source.effective_size.1),
                        ) {
                            let image = if halo > 0 {
                                crop_working(
                                    &image,
                                    region.x - expanded.0,
                                    region.y - expanded.1,
                                    rw,
                                    rh,
                                )
                            } else {
                                Some(image)
                            };
                            if let Some(image) = image {
                                return Ok(Some(RenderedWork {
                                    image,
                                    _lease: Some(out_lease),
                                    fast: None,
                                }));
                            }
                        }
                    } else if fast_display {
                        if let Some(fast) = self.preview_gpu.preview_on_raw_scaled(
                            &filter_key,
                            bytes.bytes(),
                            uti,
                            &request,
                            chain,
                            (expanded.0 as f32, expanded.1 as f32),
                            (source.effective_size.0, source.effective_size.1),
                            (region.x - expanded.0, region.y - expanded.1, rw, rh),
                            out_w,
                            out_h,
                            native_color_space,
                            hdr_headroom,
                        ) {
                            if let Some(work) = fast_rendered_work(fast, Some(out_lease)) {
                                return Ok(Some(work));
                            }
                        }
                    } else if let Some(image) = self.preview_gpu.chain_on_raw_scaled(
                        &filter_key,
                        bytes.bytes(),
                        uti,
                        &request,
                        chain,
                        (expanded.0 as f32, expanded.1 as f32),
                        (source.effective_size.0, source.effective_size.1),
                        (region.x - expanded.0, region.y - expanded.1, rw, rh),
                        out_w,
                        out_h,
                    ) {
                        return Ok(Some(RenderedWork {
                            image,
                            _lease: Some(out_lease),
                            fast: None,
                        }));
                    }
                }
                if !pointwise_ok {
                    return Ok(None);
                }
                let limits = limits_from(self.budget.config());
                let req = RawRequest {
                    bytes,
                    container: source.container,
                    settings,
                    limits: &limits,
                    exif_orientation,
                };
                let Ok(roi_lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
                    return Ok(None);
                };
                let Ok(developed) =
                    platform_developer().develop_region(&req, (region.x, region.y, rw, rh))
                else {
                    return Ok(None);
                };
                if developed.image.width() != rw || developed.image.height() != rh {
                    return Ok(None);
                }
                let Ok(out_lease) = self.budget.try_acquire(BudgetKind::Work, out_needed) else {
                    return Ok(None);
                };
                let Ok(image) = lumicraft_core::exec::execute_plan_with_cancel(
                    &small_plan,
                    &developed.image,
                    max_pixels,
                    None,
                    cancel,
                ) else {
                    return Ok(None);
                };
                drop(roi_lease);
                Ok(Some(RenderedWork {
                    image,
                    _lease: Some(out_lease),
                    fast: None,
                }))
            }
        }
    }

    /// V3-01/T01：纯曝光适窗快路径。适窗面积采样（trace 实测 119ms 大头）只做一次
    /// 并缓存适窗 0 EV 底图；此后每帧只 clone 这张小图、施加一次线性增益，跳过对全
    /// 尺寸工作图的 f64 面积累加。仅对大图、普通图、`Fit` 目标、且计划只有规范化+一次
    /// 曝光时启用；其余路径返回 None 走既有完整链（带曲线/局部/形变/合成/RAW 全部保持）。
    fn try_fit_exposure_fast(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
    ) -> Result<Option<RenderedWork>, ServiceError> {
        use lumicraft_core::PlanStep;
        const BASE_CACHE_MIN_PIXELS: u64 = 1_000_000;

        let lumicraft_core::RenderTarget::Fit { width, height } = plan.target else {
            return Ok(None);
        };
        if plan.has_generative() {
            return Ok(None);
        }
        let pure_exposure = plan.steps.iter().all(|s| {
            matches!(
                s,
                PlanStep::NormalizeInput | PlanStep::WorkingLinearGain { .. }
            )
        }) && !plan.has_effective_layer_tree();
        let pixels = u64::from(source.effective_size.0) * u64::from(source.effective_size.1);
        if !pure_exposure
            || source.source_kind() != lumicraft_core::SourceKind::Ordinary
            || pixels < BASE_CACHE_MIN_PIXELS
            || width == 0
            || height == 0
        {
            return Ok(None);
        }

        let base_key = plan.snapshot.base_develop_key();
        let Some(base) = self.ensure_ordinary_base(source, bytes, &base_key)? else {
            return Ok(None);
        };
        let fit_key = format!("{base_key}:{width}x{height}");

        // 适窗 0 EV 底图缺失：把全尺寸 0 EV 底图面积采样到适窗尺寸并驻留。
        // execute_plan 对纯曝光只做 scale_window（曝光不进 SampleStage），输入是 0 EV
        // 图，输出自然是 0 EV 适窗图。首次一次 119ms，之后每帧省掉。
        {
            let mut fit = lock(&self.fit_base_cache)?;
            if fit.get(&fit_key).is_none() {
                let Ok(scaled) = execute_plan(plan, &base.image, self.budget.config().max_pixels)
                else {
                    return Ok(None);
                };
                if fit.insert(&fit_key, scaled).is_err() {
                    return Ok(None);
                }
            }
        }
        let Some(fit_base) = lock(&self.fit_base_cache)?.get(&fit_key) else {
            return Ok(None);
        };

        // 每帧：clone 适窗小底图 → 施加一次增益 → 申请与输出匹配的租约。
        let mut image = fit_base.image.clone();
        let ev = plan.develop_inputs().exposure_ev;
        let exposure = exposure_plan(source, ev)?;
        exposure.apply_working(&mut image);
        let needed = ResourceBudget::estimate_work_bytes(image.width(), image.height())?;
        let Ok(lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
            return Ok(None);
        };
        Ok(Some(RenderedWork {
            image,
            _lease: Some(lease),
            fast: None,
        }))
    }

    /// V3-01/T01：普通图从曝光前底图派生当前工作图。
    ///
    /// 普通图工作图 = `normalize(0 EV) + 一次线性增益`（见 `working_with_axes`）。
    /// 底图按 `base_develop_key` 缓存（不含 EV），改曝光只 clone 底图并施加一次增益，
    /// 省掉整图解码。任何预算／缓存失败返回 `Ok(None)`，调用方原样回退到解码路径。
    /// 增益与 `develop_with_lease` 共用同一个 `ExposurePlan`，逐字节等价，且仍只生效一次。
    fn derive_ordinary_working(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &lumicraft_core::RenderPlan,
        develop_key: &str,
    ) -> Result<Option<Arc<CachedImage>>, ServiceError> {
        // 只对大图启用底图复用：小图的整图解码本就亚毫秒，缓存没有收益，反而多驻留
        // 一份工作图、改变小预算诊断路径的占用时序。目标场景是约两千万像素的大图。
        const BASE_CACHE_MIN_PIXELS: u64 = 1_000_000;
        debug_assert_eq!(source.source_kind(), lumicraft_core::SourceKind::Ordinary);

        let pixels =
            u64::from(source.effective_size.0).saturating_mul(u64::from(source.effective_size.1));
        if pixels < BASE_CACHE_MIN_PIXELS {
            return Ok(None);
        }

        // 预算不足自然降级：底图 insert、派生 clone 的 try_acquire 与工作图
        // insert_with_lease 三处都已在失败时返回 None 回退既有解码路径，无需在此预判
        // （预判会把正常的 LRU 腾退误判为额度不足，反而使大图永远走不成快路径）。

        let base_key = plan.snapshot.base_develop_key();

        // 取出（必要时先解码）0 EV 全尺寸底图。
        let Some(base) = self.ensure_ordinary_base(source, bytes, &base_key)? else {
            return Ok(None);
        };

        let needed =
            ResourceBudget::estimate_work_bytes(source.effective_size.0, source.effective_size.1)?;
        let Ok(lease) = self.budget.try_acquire(BudgetKind::Work, needed) else {
            return Ok(None);
        };
        // 租约覆盖底图副本的分配与曝光应用。
        let mut image = base.image.clone();
        let exposure = exposure_plan(source, plan.develop_inputs().exposure_ev)?;
        exposure.apply_working(&mut image);
        match lock(&self.cache)?.insert_with_lease(develop_key, image, lease) {
            Ok(shared) => Ok(Some(shared)),
            Err(_) => Ok(None),
        }
    }

    /// The caller retains the decode-sample allowance until this returns. The
    /// actual output lease is transferred without releasing/reacquiring it.
    fn develop_with_lease(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &RenderPlan,
        work_lease: BudgetLease,
    ) -> Result<Arc<CachedImage>, ServiceError> {
        // 上游 EV 与 RAW 两轴都从计划一次性取出：缓存键与显影参数同源。
        let upstream = plan.develop_inputs();
        let exposure = exposure_plan(source, upstream.exposure_ev)?;
        let axes = match source.source_kind() {
            lumicraft_core::SourceKind::Raw => RawAxes {
                temperature_offset: upstream.temperature,
                tint_offset: upstream.tint,
                develop: raw_develop_spec(source, plan),
            },
            lumicraft_core::SourceKind::Ordinary => RawAxes {
                temperature_offset: 0.0,
                tint_offset: 0.0,
                develop: None,
            },
        };
        let image = working_with_axes(
            source,
            bytes,
            &limits_from(self.budget.config()),
            &exposure,
            axes,
        )?;
        // 原生样本已随解码释放，租约交回；浮点图连同其解码前租约一起移交缓存，
        // 全程没有"先退后租"的账本空窗（D3/T07）。
        lock(&self.cache)?.insert_with_lease(&plan.develop_key(), image, work_lease)
    }

    /// Same-source variant switches may briefly contend with a running lens
    /// producer. Wait for the *entire* short decode envelope without holding a
    /// partial Work allocation or a workspace lock.
    fn working_for_variant_switch(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &RenderPlan,
    ) -> Result<Arc<CachedImage>, ServiceError> {
        let interpreted = Self::source_for_hdr_plan(source, plan)?;
        let source = interpreted.as_deref().unwrap_or(source);
        let key = plan.develop_key();
        if let Some(hit) = lock(&self.cache)?.get(&key) {
            return Ok(hit);
        }
        let peak = self.work_peak_bytes(source)?;
        lock(&self.cache)?.reserve(peak);
        let mut grant = self.budget.wait_reserve(
            &[(BudgetKind::Work, peak)],
            std::time::Duration::from_secs(2),
        )?;
        let allocation =
            ResourceBudget::estimate_work_bytes(source.effective_size.0, source.effective_size.1)?;
        let work = grant.take(BudgetKind::Work, allocation)?;
        self.develop_with_lease(source, bytes, plan, work)
    }

    fn source_for_hdr_plan(
        source: &SourceRef,
        plan: &RenderPlan,
    ) -> Result<Option<Box<SourceRef>>, ServiceError> {
        match (&plan.snapshot.hdr, &source.hdr) {
            (Some(hdr), Some(detected))
                if !hdr.is_blocked()
                    && detected.expandable
                    && hdr.input.branch == detected.branch =>
            {
                Ok(None)
            }
            (Some(_), _) => Err(ServiceError::Fault("hdr.source_unavailable")),
            (None, Some(_)) => {
                let mut interpreted = Box::new(source.clone());
                interpreted.hdr = None;
                Ok(Some(interpreted))
            }
            (None, None) => Ok(None),
        }
    }

    /// 接入本机存档目录（任务 1.3）。取得进程级排他锁后才打开数据库，
    /// 已经有一个可写工作区时明确拒绝且不动库文件（W03 双进程）。
    ///
    /// # Errors
    ///
    /// 锁被占用或数据库不可用时返回 [`ServiceError::Archive`]。
    pub fn attach_archive(&self, data_dir: &Path) -> Result<(), ServiceError> {
        self.attach_archive_with_barrier(data_dir, None)
    }

    /// 测试／诊断：保存线程写库前的可控闸门。
    #[must_use]
    pub fn save_gate(&self) -> Arc<SaveGate> {
        Arc::clone(&self.save_gate)
    }

    /// 带事务屏障的接入：仅测试与诊断使用，用来复现"已写未提交"的崩溃窗口。
    ///
    /// # Errors
    ///
    /// 见 [`Self::attach_archive`]。
    pub fn attach_archive_with_barrier(
        &self,
        data_dir: &Path,
        barrier: Option<TxBarrier>,
    ) -> Result<(), ServiceError> {
        let archive = Arc::new(Archive::with_barrier(data_dir, barrier)?);
        self.finish_attach(archive, data_dir)
    }

    /// V4-02：把已打开的档库接入服务：启动保存线程、释放 LUT 库句柄并安装本机素材 provider。
    /// 启动裁决通过后才调用；确认失败重新接回旧库时也走同一入口。
    fn finish_attach(&self, archive: Arc<Archive>, data_dir: &Path) -> Result<(), ServiceError> {
        self.bump_archive_epoch();
        self.queue.resume();
        let mut slot = lock(&self.archive)?;
        let mut writer = lock(&self.writer)?;
        if writer.is_none() {
            let worker = SaveWorker::start_with_gate(
                Arc::clone(&archive),
                Arc::clone(&self.queue),
                Arc::clone(&self.save_gate),
            )
            .map_err(|_| ServiceError::Fault("save.worker"))?;
            *writer = Some(worker);
        }
        *slot = Some(Arc::clone(&archive));
        drop(slot);
        drop(writer);
        *lock(&self.lut)? = Some(Arc::new(lut::LutLibrary::new(
            data_dir,
            archive,
            Arc::clone(&self.budget),
        )));
        // C29/R10：产品路径安装正式的本机素材 provider（_test 注入优先级更高，不覆盖）。
        // 素材定位落在应用数据根内；data_dir 是 workspace 子目录，取其父为根。
        if let Ok(mut provider) = self.composition_provider.lock()
            && provider.is_none()
        {
            let root = data_dir.parent().unwrap_or(data_dir);
            *provider = Some(Arc::new(
                composition_asset::LocalFileCompositionProvider::new(
                    root,
                    Arc::clone(&self.budget),
                ),
            ));
        }
        // V4-24：接库后从本机尝试记录重建可继续任务（应用中断后的状态与可能计费提示）。
        self.restore_generative_task();
        // V4-24/2.5：重开时清理可核验属本应用且已无传输占用的遗留传输载荷。
        generative_temp::sweep_stale_payloads_now();
        Ok(())
    }

    /// V4-02：最近一次启动／重新检查受阻的原因与涉及位置（未受阻为 `None`）。
    #[must_use]
    pub fn boot_block(&self) -> Option<backup::bundle::restore::BootBlock> {
        self.boot_block.lock().ok().and_then(|block| block.clone())
    }

    fn set_boot_block(&self, block: Option<backup::bundle::restore::BootBlock>) {
        if let Ok(mut slot) = self.boot_block.lock() {
            *slot = block;
        }
    }

    /// V4-02 测试／诊断：注入完整恢复的中断点与故障（生产路径默认全空）。
    pub fn set_restore_hooks_for_test(&self, hooks: backup::bundle::restore::RestoreHooks) {
        if let Ok(mut slot) = self.restore_hooks.lock() {
            *slot = hooks;
        }
    }

    /// V4-02 测试／诊断：排版核对的写回前钩子（模拟确认与核对交错；生产为 None）。
    pub fn set_layout_reconcile_hook_for_test(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut slot) = self.layout_reconcile_hook.lock() {
            *slot = hook.map(ReconcileHook);
        }
    }

    /// V4-20 任务13 测试／诊断：逐行派工前钩子（模拟外部停止、尝试条件交错）。
    pub fn set_layout_dispatch_hook_for_test(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut slot) = self.layout_dispatch_hook.lock() {
            *slot = hook.map(ReconcileHook);
        }
    }

    /// FIX10 测试／诊断：历史读盘前钩子（模拟读盘期间切图、切版或基线变化）。
    pub fn set_history_read_hook_for_test(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut slot) = self.history_read_hook.lock() {
            *slot = hook.map(ReconcileHook);
        }
    }

    /// V4-10/10 测试／诊断：同步接纳阶段暂停点（模拟确认与取消/查询交错；生产为 None）。
    pub fn set_sync_accept_hook_for_test(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut slot) = self.sync_accept_hook.lock() {
            *slot = hook.map(ReconcileHook);
        }
    }

    /// V4-10/10 测试／诊断：使模型代次失效，核对接纳前模型变化的重核边界。
    pub fn invalidate_model_generation_for_test(&self) {
        if let Ok(mut runtime) = self.model_runtime.lock() {
            runtime.bump_generation_for_test();
        }
    }

    /// V4-10/12 测试／诊断：逐行结算后的暂停点（模拟部分成功后停止；生产为 None）。
    pub fn set_sync_row_hook_for_test(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut slot) = self.sync_row_hook.lock() {
            *slot = hook.map(ReconcileHook);
        }
    }

    /// V4-02：启动／「重新检查」的统一入口：在同一把 `workspace.lock` 内完成恢复与归属
    /// 裁决、归档、必要的档库升级以及接库；锁交给打开的档库。裁决通过后才启动保存线程与
    /// 开放写入；受阻时不接库、不迁移、不动旧库与记录。
    ///
    /// # Errors
    ///
    /// 恢复记录不可裁决、升级受阻或档库无法打开；原因与涉及位置记录在 [`Self::boot_block`]。
    #[allow(clippy::too_many_lines, reason = "同一把工作区锁贯穿裁决、升级与接库")]
    pub fn boot_and_attach(&self, data_root: &Path) -> Result<BootReport, ServiceError> {
        self.set_data_root(data_root.to_path_buf());
        if self.archive_attached() {
            return Ok(BootReport {
                recovered: false,
                upgraded: false,
                archive_attached: true,
            });
        }
        let workspace = data_root.join("workspace");
        let lock = match crate::archive::WorkspaceLock::acquire(&workspace) {
            Ok(lock) => lock,
            Err(error) => {
                self.set_boot_block(Some(backup::bundle::restore::BootBlock {
                    stage: "restore",
                    code: "workspace_lock",
                    locations: vec![workspace.to_string_lossy().to_string()],
                }));
                return Err(ServiceError::Archive(error));
            }
        };
        let outcome = match backup::bundle::restore::adjudicate_boot(&workspace) {
            Ok(outcome) => outcome,
            Err(block) => {
                let code = block.code;
                self.set_boot_block(Some(block));
                return Err(ServiceError::Backup(backup::BackupError::Undecidable(code)));
            }
        };
        // V4-03：持有工作区锁时回收可证明属于本档库已结束操作的遗留暂存。
        let _ = backup::stage::cleanup_startup(&workspace);
        let upgraded = match Self::upgrade_in_workspace(data_root, &workspace) {
            Ok(upgraded) => upgraded,
            Err(error) => {
                self.set_boot_block(Some(backup::bundle::restore::BootBlock {
                    stage: "upgrade",
                    code: "upgrade_failed",
                    locations: vec![
                        workspace.to_string_lossy().to_string(),
                        workspace
                            .join(crate::archive::DB_FILE_NAME)
                            .to_string_lossy()
                            .to_string(),
                    ],
                }));
                return Err(error);
            }
        };
        let archive = match Archive::open_with_lock(lock, &workspace, None) {
            Ok(archive) => Arc::new(archive),
            Err(error) => {
                self.set_boot_block(Some(backup::bundle::restore::BootBlock {
                    stage: "restore",
                    code: "archive_open",
                    locations: vec![workspace.to_string_lossy().to_string()],
                }));
                return Err(ServiceError::Archive(error));
            }
        };
        self.set_boot_block(None);
        self.finish_attach(Arc::clone(&archive), &workspace)?;
        let _ = backup::selective::reconcile(&workspace, &archive);
        Ok(BootReport {
            recovered: outcome.recovered,
            upgraded,
            archive_attached: true,
        })
    }

    #[must_use]
    pub fn archive_attached(&self) -> bool {
        self.archive.lock().is_ok_and(|a| a.is_some())
    }

    /// V3-27：注入应用数据根（`workspace` 的父目录）；完整备份恢复在未接库时也据此定位。
    pub fn set_data_root(&self, root: PathBuf) {
        if let Ok(mut slot) = self.data_root.lock() {
            *slot = Some(root);
        }
    }

    fn local_data_root(&self) -> Option<PathBuf> {
        if let Ok(slot) = self.data_root.lock()
            && let Some(root) = slot.as_ref()
        {
            return Some(root.clone());
        }
        let archive = self.archive_handle()?;
        let workspace = archive.db_path().parent()?;
        if workspace
            .file_name()
            .is_some_and(|name| name == "workspace")
        {
            return workspace.parent().map(Path::to_path_buf);
        }
        None
    }

    /// 受管素材与固定版本快照共用应用数据根：与素材 provider、完整备份的落点一致。
    pub(crate) fn snapshot_data_root(&self, archive: &Archive) -> Option<PathBuf> {
        if let Some(root) = self.local_data_root() {
            return Some(root);
        }
        archive
            .db_path()
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
    }

    fn export_directory_pref(&self) -> Option<PathBuf> {
        self.local_data_root()
            .map(|root| root.join("export-directory.json"))
    }

    /// V4-02：记住本机上次明确确认的日常导出目录。
    ///
    /// # Errors
    /// 目录当前不可用或偏好写入失败时返回稳定错误码。
    pub fn remember_export_directory(&self, dir: &Path) -> Result<(), ServiceError> {
        let Some(pref) = self.export_directory_pref() else {
            return Ok(());
        };
        let (canonical, identity) = directory_identity(dir)
            .map_err(|_| ServiceError::Fault("export_directory.unavailable"))?;
        let Some(root) = pref.parent() else {
            return Ok(());
        };
        std::fs::create_dir_all(root)
            .map_err(|_| ServiceError::Fault("export_directory.persist"))?;
        let body = serde_json::json!({
            "version": 2,
            "lastConfirmedDir": canonical.to_string_lossy(),
            "dirIdentity": identity,
        })
        .to_string();
        let tmp = root.join(format!(".export-directory.json.tmp-{}", std::process::id()));
        std::fs::write(&tmp, body).map_err(|_| ServiceError::Fault("export_directory.persist"))?;
        std::fs::rename(&tmp, &pref).map_err(|_| {
            let _ = std::fs::remove_file(&tmp);
            ServiceError::Fault("export_directory.persist")
        })
    }

    /// V4-02：本机上次确认的日常导出目录；目录离线时保留路径并标记不可用。
    /// V4-11：同时给出记录的目录身份及其是否仍与同路径目录一致。
    #[must_use]
    pub fn default_export_directory(&self) -> Option<ExportDirectoryDefault> {
        let pref = self.export_directory_pref()?;
        let text = std::fs::read_to_string(pref).ok()?;
        let value: serde_json::Value = serde_json::from_str(&text).ok()?;
        let path = value.get("lastConfirmedDir")?.as_str()?;
        if path.is_empty() {
            return None;
        }
        let identity = value
            .get("dirIdentity")
            .and_then(serde_json::Value::as_str)
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        let available = Path::new(path).is_dir();
        let identity_matches = available
            && identity.as_ref().is_some_and(|recorded| {
                directory_identity(Path::new(path)).is_ok_and(|(_, current)| current == *recorded)
            });
        Some(ExportDirectoryDefault {
            path: path.to_string(),
            available,
            identity,
            identity_matches,
        })
    }

    /// V4-11：用户确认使用某个位置（含仅有路径的旧偏好）：核验并绑定当前目录身份。
    ///
    /// # Errors
    ///
    /// 目录不可用或身份偏好写入失败。
    pub fn confirm_export_directory(
        &self,
        dir: &Path,
    ) -> Result<ExportDirectoryDefault, ServiceError> {
        let (canonical, identity) = directory_identity(dir)?;
        self.remember_export_directory(dir)?;
        if let Some(default) = self.default_export_directory() {
            return Ok(default);
        }
        Ok(ExportDirectoryDefault {
            path: canonical.to_string_lossy().to_string(),
            available: true,
            identity: Some(identity),
            identity_matches: true,
        })
    }

    pub(crate) fn record_style_settlement(&self, settlement: StyleCandidateSettlement) {
        if let Ok(mut queue) = self.style_settlements.lock() {
            queue.push_back(settlement);
            while queue.len() > 64 {
                queue.pop_front();
            }
        }
    }

    /// V4-13：按原身份核对风格候选确认是否接纳、实际修订与保存状态。
    #[must_use]
    pub fn style_candidate_settlement(
        &self,
        activation_id: u64,
        token: u64,
        intent: u64,
        candidate: u64,
    ) -> Option<StyleCandidateSettlement> {
        let queue = self.style_settlements.lock().ok()?;
        queue
            .iter()
            .rev()
            .find(|entry| {
                entry.activation_id == activation_id
                    && entry.token == token
                    && entry.intent == intent
                    && entry.candidate == candidate
            })
            .cloned()
    }

    /// 已接入的存档句柄（诊断与故障注入用）。
    #[must_use]
    pub fn archive(&self) -> Option<Arc<Archive>> {
        self.archive_handle()
    }

    pub(crate) fn archive_handle(&self) -> Option<Arc<Archive>> {
        self.archive.lock().ok().and_then(|a| a.clone())
    }

    /// V4-21：已接入的 LUT 库句柄快照（未接入返回 `None`；资源目录用它定位数据根）。
    pub(crate) fn lut_snapshot(&self) -> Result<Option<Arc<crate::lut::LutLibrary>>, ServiceError> {
        Ok(lock(&self.lut)?.clone())
    }

    /// V4-13：档库挂载／切换／分离都推进代次；后台导入据此停止接纳剩余文件。
    fn bump_archive_epoch(&self) {
        self.archive_epoch.fetch_add(1, Ordering::SeqCst);
    }

    /// C32 D4：本机发布记录。跟随已接入存档的数据根；无存档（诊断路径）时不可用。
    #[must_use]
    pub fn publish_journal(&self) -> Option<PublishJournal> {
        let archive = self.archive_handle()?;
        let data_root = archive.db_path().parent()?;
        Some(PublishJournal::new(data_root))
    }

    /// C32 D4：生成跨进程重启不复用的发布尝试键（时间纳秒 + 进程内单调序号）。
    #[must_use]
    pub fn next_publish_key(&self) -> String {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let seq = self.publish_seq.fetch_add(1, Ordering::AcqRel);
        format!("pub-{nanos}-{seq}")
    }

    /// C32 D4：只读列出未闭环的发布尝试，供出片界面显示"进行中/待核对"。
    /// 记录不可用时返回空并明确区分——调用方不得把失败当成空结果（R16）。
    #[must_use]
    pub fn unsettled_publishes(&self) -> Option<Vec<UnsettledPublish>> {
        self.publish_journal().map(|journal| journal.unsettled())
    }

    /// C32 D4：对没有在途发布者的待核对项做只读核对。只有能证明目标源于该次尝试
    /// 且内容完整时才补持久回执（幂等），否则保持待核对。不改目标、不启动旧任务。
    /// 有在途发布者的项只报告"正在落定"，不开放核对。
    ///
    /// # Errors
    ///
    /// 发布记录不可用（无存档）。
    pub fn reconcile_publishes(&self) -> Result<Vec<PublishView>, ServiceError> {
        Ok(self.publish_reconcile_report()?.views)
    }

    /// V4-03：发布核对的完整报告，包含坏记录与整体读取受阻；与写出职责分离。
    ///
    /// # Errors
    ///
    /// 发布账本不可用（无存档）。
    pub fn publish_reconcile_report(
        &self,
    ) -> Result<publish_flow::PublishReconcileReport, ServiceError> {
        let journal = self
            .publish_journal()
            .ok_or(ServiceError::Fault("publish_journal_unavailable"))?;
        Ok(publish_flow::reconcile(&journal))
    }

    /// 失败任务的方案归属是否与当前激活一致。默认空键只在两种情况下成立：
    /// 本次激活尚未建档，或本激活内普通保存回执已经从存档解析出唯一方案别名。
    fn retry_variant_matches(state: &ServiceState, failed: &FailedSave) -> bool {
        let current = state
            .variant
            .as_ref()
            .map_or("", |identity| identity.variant_id.as_str());
        if failed.variant_id == current {
            return true;
        }
        if !failed.variant_id.is_empty() {
            return false;
        }
        if current.is_empty() {
            return true;
        }
        state
            .default_alias
            .as_ref()
            .is_some_and(|(activation, alias)| {
                *activation == state.activation_id && alias.variant_id == current
            })
    }

    /// 同一会话和队列快照中的保存状态、归属与就地重试凭据。
    #[must_use]
    pub fn save_view(&self) -> SaveView {
        // 首次保存由后台写入生成方案 ID，会话身份尚未回填时按存档指针补齐，
        // 否则最后成功时间与重试归属会读到空方案键。
        if self
            .state
            .lock()
            .is_ok_and(|s| s.variant.as_ref().is_none_or(|v| v.variant_id.is_empty()))
        {
            let _ = self.variant_info();
        }
        let captured = {
            let Ok(state) = lock(&self.state) else {
                return SaveView::detached();
            };
            let ledger = state.ledger.as_ref();
            let revision = ledger.map(EditLedger::revision);
            let (save, failed, work) = self.queue.status_for(state.binding.as_ref(), revision);
            let frozen = ledger.is_some_and(|l| l.is_frozen_by(gesture::FreezeReason::Leave));
            let retry = failed
                .filter(|failed| {
                    !frozen
                        && !self.switching.load(Ordering::SeqCst)
                        && Self::retry_variant_matches(&state, failed)
                })
                .map(|failed| SaveRetryProjection {
                    available: true,
                    token: failed.token,
                    revision: failed.revision,
                    code: failed.code.to_string(),
                    activation_id: state.activation_id,
                    pending: work.0,
                    in_flight: work.1,
                });
            (
                state.activation_id,
                revision,
                save,
                retry,
                work,
                state.binding.clone(),
                state
                    .variant
                    .as_ref()
                    .map_or(String::new(), |v| v.variant_id.clone()),
            )
        };
        let (activation, revision, state, retry, (pending, in_flight), binding, variant_id) =
            captured;
        let archive = self.archive_handle();
        let archive_path = archive
            .as_ref()
            .and_then(|a| a.db_path().parent())
            .map(|p| p.to_string_lossy().to_string());
        // 最后成功时间只从已提交版本头读，不采信队列的保存中或失败回执。
        let last_saved_at = archive.as_ref().and_then(|a| {
            let binding = binding.as_ref()?;
            a.last_saved_header(binding, &variant_id)
                .ok()
                .flatten()
                .map(|(_, updated_at)| updated_at)
        });
        let failure_reason = match &state {
            SaveState::Failed { code, .. } => Some(save_failure_message(code)),
            _ => None,
        };
        SaveView {
            activation,
            revision,
            state,
            retry,
            pending,
            in_flight,
            last_saved_at,
            archive_path,
            failure_reason,
        }
    }

    #[must_use]
    pub fn save_retry_projection(&self) -> Option<SaveRetryProjection> {
        self.save_view().retry
    }

    /// 当前修订是否真有待办或在途写入。
    #[must_use]
    pub fn save_work_state(&self) -> (bool, bool) {
        let view = self.save_view();
        (view.pending, view.in_flight)
    }

    /// 当前保存状态：未保存／保存中／已保存／保存失败（设计 §2）。
    ///
    /// 无会话或无存档时返回 [`SaveState::Detached`]，不是错误。
    #[must_use]
    pub fn save_state(&self) -> SaveState {
        let confirmed = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.ledger.as_ref().map(EditLedger::revision));
        self.queue.state(confirmed)
    }

    /// 是否有未落定的编辑（离页与关闭确认的判据）。
    #[must_use]
    pub fn has_unsaved_edits(&self) -> bool {
        let confirmed = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.ledger.as_ref().map(EditLedger::revision));
        self.queue.is_dirty(confirmed)
    }

    /// 会话是否处于离页冻结中：新提交被拒，直到取消离页或明确放弃（W03）。
    ///
    /// 只看离页成因：「前」对比同样禁止编辑，但不算离页冻结。
    #[must_use]
    pub fn leave_frozen(&self) -> bool {
        self.frozen_by(gesture::FreezeReason::Leave)
    }

    /// 会话是否因「前」对比而禁编辑（设计 §2：与离页互不解除）。
    #[must_use]
    pub fn compare_frozen(&self) -> bool {
        self.frozen_by(gesture::FreezeReason::Compare)
    }

    fn frozen_by(&self, reason: gesture::FreezeReason) -> bool {
        let Ok(state) = self.state.lock() else {
            return false;
        };
        state
            .ledger
            .as_ref()
            .is_some_and(|ledger| ledger.is_frozen_by(reason))
    }

    /// 任一成因导致的禁编辑：画布、确认、撤销、重做在此之后一律被拒。
    #[must_use]
    pub fn edit_frozen(&self) -> bool {
        let Ok(state) = self.state.lock() else {
            return false;
        };
        state
            .ledger
            .as_ref()
            .is_some_and(gesture::EditLedger::is_frozen)
    }

    /// 重试最近一次失败的保存（"失败可重试"）。
    ///
    /// # Errors
    ///
    /// 没有失败记录可重试时返回 `service.stale.nothing_to_retry`。
    pub fn retry_save(&self) -> Result<(), ServiceError> {
        let state = lock(&self.state)?;
        let (Some(binding), Some(ledger), Some(snapshot)) = (
            state.binding.as_ref(),
            state.ledger.as_ref(),
            state.committed.as_ref(),
        ) else {
            return Err(ServiceError::Stale("nothing_to_retry"));
        };
        let variant = state.variant.as_ref().map_or("", |v| v.variant_id.as_str());
        let variant = if variant.is_empty() {
            self.queue.current_variant_for(binding).unwrap_or_default()
        } else {
            variant.to_string()
        };
        if self.queue.retry_or_wait(
            binding,
            &variant,
            ledger.revision(),
            ledger.confirmed(),
            &snapshot.versions,
        ) {
            Ok(())
        } else {
            Err(ServiceError::Stale("nothing_to_retry"))
        }
    }

    /// 就地重试：只接纳当前激活中已展示的失败凭据，不创建新确认、不等事务。
    ///
    /// # Errors
    ///
    /// 激活变化、离页冻结、陈旧凭据或同目标已有写入时返回 `service.stale.*`。
    pub fn retry_save_exact(&self, token: u64, activation: u64) -> Result<u64, ServiceError> {
        self.begin_switch()?;
        let result = self.retry_save_exact_inner(token, activation);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn retry_save_exact_inner(&self, token: u64, activation: u64) -> Result<u64, ServiceError> {
        // 会话锁持有到队列实际入队：新确认与离页冻结都插不进核对与派单之间。
        let state = lock(&self.state)?;
        if state.activation_id != activation {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if ledger.is_frozen_by(gesture::FreezeReason::Leave) {
            return Err(ServiceError::Stale("leave_frozen"));
        }
        let revision = ledger.revision();
        let binding = state
            .binding
            .clone()
            .ok_or(ServiceError::Stale("archive_detached"))?;
        let failed = self
            .queue
            .failed_for_binding(&binding, revision)
            .ok_or(ServiceError::Stale("retry_target"))?;
        if failed.token != token || !Self::retry_variant_matches(&state, &failed) {
            return Err(ServiceError::Stale("retry_target"));
        }
        match self
            .queue
            .retry_failed(token, &binding, &failed.variant_id, revision)
        {
            Ok(_) => Ok(revision),
            Err(RetryReject::Duplicate) => Err(ServiceError::Busy("save.duplicate")),
            Err(RetryReject::Stale) => Err(ServiceError::Stale("retry_target")),
        }
    }

    /// 等待保存落定并返回最终状态。
    #[must_use]
    pub fn flush_saves(&self, timeout: Duration) -> SaveState {
        let _ = self.queue.settle(timeout);
        self.save_state()
    }

    /// 明确放弃：移除未开始写入的待办，在途事务不回滚（设计 §1）。
    pub fn abandon_saves(&self) -> AbandonOutcome {
        self.queue.abandon()
    }

    /// 离页请求：取消草稿、冻结提交，然后按"该修订是否已落库"决定能否离开。
    ///
    /// 旧回执不能放行——只有与当前确认修订相符的成功提交才算已保存（W03）。
    #[must_use]
    pub fn request_leave(&self) -> LeaveStatus {
        self.invalidate_trial();
        // 「当前图已保存／明确放弃」也不能放行未落定的批次。
        if self.sync_busy() {
            return LeaveStatus::Waiting {
                revision: self.revision().unwrap_or(0),
            };
        }
        let frozen = {
            let Ok(mut state) = self.state.lock() else {
                return LeaveStatus::NoSession;
            };
            let Some(ledger) = state.ledger.as_mut() else {
                return LeaveStatus::NoSession;
            };
            let had_edit = ledger.has_user_edit();
            let revision = ledger.revision();
            ledger.freeze(gesture::FreezeReason::Leave);
            (had_edit, revision)
        };
        let (had_edit, revision) = frozen;
        // 已明确放弃过：待办已清空，再拦一次会把"放弃并继续"变成死循环。
        // 未接入存档时没有"待保存"可等：拦住退出只会把用户困在一个无法落库的会话里。
        if self.leave_granted.load(Ordering::SeqCst)
            || !had_edit
            || !self.queue.attached()
            || self.queue.saved_revision().is_some_and(|s| s >= revision)
        {
            return LeaveStatus::Free;
        }
        if self.queue.settle(LEAVE_WAIT_TIMEOUT) {
            return if self.queue.saved_revision().is_some_and(|s| s >= revision) {
                LeaveStatus::Free
            } else {
                self.blocked_status(revision)
            };
        }
        self.blocked_status(revision)
    }

    fn blocked_status(&self, revision: u64) -> LeaveStatus {
        match self.save_state() {
            SaveState::Failed { code, .. } => LeaveStatus::Blocked { revision, code },
            // 保存中与未落定都算"还不能走"：区分它们的价值在 UI 文案，不在放行判定
            _ => LeaveStatus::Waiting { revision },
        }
    }

    /// 进入「前」对比：取消活跃草稿并禁编辑（设计 §3、W02）。
    ///
    /// 对比只是观察配方：它**不产生修订、不写库、不影响导出**，退出后修订不变。
    ///
    /// # Errors
    ///
    /// 没有会话。
    pub fn enter_compare(&self) -> Result<EditDocument, ServiceError> {
        self.invalidate_trial();
        let frozen = {
            let mut state = lock(&self.state)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let frozen = ledger.freeze(gesture::FreezeReason::Compare);
            state.draft = frozen.global.clone();
            frozen
        };
        self.sync_preview_generations();
        Ok(frozen)
    }

    /// 退出「前」对比：恢复编辑，修订与存档都没被动过。
    ///
    /// # Errors
    ///
    /// 没有会话。
    pub fn exit_compare(&self) -> Result<(), ServiceError> {
        {
            let mut state = lock(&self.state)?;
            state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .unfreeze(gesture::FreezeReason::Compare);
        }
        self.sync_preview_generations();
        Ok(())
    }

    /// 取消离页：只解除离页这一成因。
    ///
    /// 若此刻还停在「前」对比里，会话依旧不可编辑（设计 §2：解除任一原因
    /// 不解除另一原因），退出对比才恢复。确认修订与历史都没被动过。
    ///
    /// # Errors
    ///
    /// 没有会话时返回 `service.session.none`。
    pub fn cancel_leave(&self) -> Result<(), ServiceError> {
        self.leave_granted.store(false, Ordering::SeqCst);
        let mut state = lock(&self.state)?;
        state
            .ledger
            .as_mut()
            .ok_or(ServiceError::NoSession)?
            .unfreeze(gesture::FreezeReason::Leave);
        Ok(())
    }

    /// 明确放弃后离开：先移除未开写的待办，等待在途落定，不回滚已提交事务。
    #[must_use]
    pub fn give_up_and_leave(&self) -> AbandonOutcome {
        let outcome = self.queue.abandon();
        let _ = self.queue.settle(LEAVE_WAIT_TIMEOUT);
        self.leave_granted.store(true, Ordering::SeqCst);
        outcome
    }

    /// 会话结束：停写入线程并做一次 checkpoint，随后释放工作区锁。
    ///
    /// # Errors
    ///
    /// 连接锁中毒或 checkpoint 失败时返回对应的 `service.archive.*` 码。
    pub fn close_archive(&self) -> Result<(), ServiceError> {
        if !self.sync_quiesce(Duration::from_secs(5)) {
            return Err(ServiceError::Busy("sync.batch"));
        }
        self.queue.request_stop();
        let worker = lock(&self.writer)?.take();
        if let Some(worker) = worker {
            worker.join();
        }
        // LUT 库持有同一份 Archive 的 Arc；先释放它，工作区锁才能随最后一个持有者归还。
        *lock(&self.lut)? = None;
        self.bump_archive_epoch();
        let mut slot = lock(&self.archive)?;
        if let Some(archive) = slot.take() {
            match Arc::try_unwrap(archive) {
                Ok(archive) => {
                    drop(slot);
                    archive.close()?;
                }
                Err(held) => {
                    *slot = Some(held);
                    return Err(ServiceError::Busy("archive.close"));
                }
            }
        }
        Ok(())
    }

    // ---- C29 · 本地备份与恢复 ----------------------------------------------------

    /// 数据根：接档时用的 workspace 目录（档库父目录）。诊断路径无档时返回 `None`。
    fn backup_workspace_dir(&self) -> Result<PathBuf, ServiceError> {
        if let Some(root) = self.data_root.lock().ok().and_then(|r| r.clone()) {
            return Ok(root.join("workspace"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("backup.no_archive"))?;
        archive
            .db_path()
            .parent()
            .map(Path::to_path_buf)
            .ok_or(ServiceError::Fault("backup.no_parent"))
    }

    /// 测试／诊断：当前维护写入门是否已封（备份/恢复排空竞争验证用）。
    #[doc(hidden)]
    #[must_use]
    pub fn maintenance_sealed(&self) -> bool {
        self.backup_gate.is_sealed()
    }

    /// 当前会话权威确认头是否已按同一身份与令牌落进档库。
    fn confirmed_head_persisted(&self) -> bool {
        let Ok(state) = lock(&self.state) else {
            return false;
        };
        let (Some(binding), Some(ledger)) = (state.binding.as_ref(), state.ledger.as_ref()) else {
            return true;
        };
        let revision = ledger.revision();
        if revision == 0 {
            return true;
        }
        let Some(archive) = self.archive_handle() else {
            return false;
        };
        let variant_id = state
            .variant
            .as_ref()
            .map_or("", |identity| identity.variant_id.as_str());
        let expected = self.confirm_token_for(&state, binding, variant_id, revision);
        if expected.is_empty() {
            return false;
        }
        let Ok(variants) = archive.list_variants(binding) else {
            return false;
        };
        let entry = if variant_id.is_empty() {
            variants
                .iter()
                .find(|entry| entry.current)
                .or_else(|| (variants.len() == 1).then(|| &variants[0]))
        } else {
            variants.iter().find(|entry| entry.variant_id == variant_id)
        };
        entry.is_some_and(|entry| entry.revision == revision && entry.revision_token == expected)
    }

    /// 封门后有界排空写入：等 gate 结算，并核保存队列无在途、无待办、无未解决失败、同步批次安静。
    /// 任一未落定都退回（解门），返回 `Err`。
    fn maintenance_quiesce(&self) -> Result<(), ServiceError> {
        self.backup_gate.seal();
        let gate_ok = self.backup_gate.drain(Duration::from_secs(8));
        // V4-02/FIX10：有待办、未确认修改或任何目标的未解决失败都先等保存队列落定。
        let _ = self.queue.settle(Duration::from_secs(8));
        let save_ok = !self.queue.has_unresolved_failure()
            && self.queue.in_flight_revision().is_none()
            && self.queue.pending_count() == 0
            && (self.confirmed_head_persisted() || self.queue.abandoned_pending());
        let sync_ok = self.sync_quiesce(Duration::from_secs(5));
        // V4-03：保存队列已落定且绝对落盘头满足确认头时，历史失败位说明已按原修订重试成功
        // 或用户明确放弃；清除旧失败位后再排空，避免过期拒绝永久封门。
        let gate_ok = if gate_ok || !save_ok {
            gate_ok
        } else {
            self.backup_gate.resolve_all();
            self.backup_gate.drain(Duration::from_secs(8))
        };
        if gate_ok && save_ok && sync_ok {
            return Ok(());
        }
        self.backup_gate.unseal();
        Err(ServiceError::Backup(backup::BackupError::Unsettled(
            "drain",
        )))
    }

    /// V3-26/1.1：从已提交档库取得一致快照，扫描类型化依赖清单。
    ///
    /// 与轮换备份共用写入门位：封门排空后取快照，取得后立即解门；快照落在私有暂存目录，
    /// 供创建页显示"将带走哪些编辑与素材"，也是后续复制与核验的输入。
    ///
    /// # Errors
    ///
    /// 门位未落定、无档库、快照或依赖扫描失败。
    pub fn bundle_inventory(
        &self,
    ) -> Result<backup::bundle::manifest::BundleInventorySummary, ServiceError> {
        let (stage, inventory) = self.bundle_inventory_owned()?;
        let summary = backup::bundle::manifest::BundleInventorySummary::from(&inventory);
        // V4-03：清单预览只交付摘要，取得快照后立即释放写入门并回收本次临时快照。
        drop(stage);
        Ok(summary)
    }

    /// V4-03：取得带所有权登记的一致快照；门位在快照落定后立即释放，
    /// 归集与复制由返回的 [`backup::stage::OwnedStage`] 负责清理。
    fn bundle_inventory_owned(
        &self,
    ) -> Result<
        (
            backup::stage::OwnedStage,
            backup::bundle::manifest::BundleInventory,
        ),
        ServiceError,
    > {
        // V4-03：与整库恢复交错时先走同一裁决；待裁决时守住写入阻断，不让备份覆盖现场。
        let workspace = self.backup_workspace_dir()?;
        self.adjudicate_active_restore(&workspace)?;
        self.maintenance_quiesce()?;
        let result = self.bundle_inventory_staged();
        self.backup_gate.unseal();
        result
    }

    fn bundle_inventory_staged(
        &self,
    ) -> Result<
        (
            backup::stage::OwnedStage,
            backup::bundle::manifest::BundleInventory,
        ),
        ServiceError,
    > {
        use backup::bundle::manifest as bm;
        let workspace = self.backup_workspace_dir()?;
        let op_id = backup::flow::new_id("bundle-");
        let mut stage = backup::stage::OwnedStage::begin(&workspace, &op_id, "inventory")?;
        let snapshot = workspace
            .join(backup::stage::STAGE_DIR)
            .join(format!("{op_id}.sqlite3"));
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("backup.no_archive"))?;
        archive
            .consistent_snapshot_into(&snapshot)
            .map_err(ServiceError::Archive)?;
        stage.track(&snapshot);
        // V4-02：在生成清单与摘要前清理私有打包快照的外部服务启用状态与授权（源库不动）。
        if let Err(error) = backup::bundle::scrub_service_state(&snapshot) {
            return Err(ServiceError::from(error));
        }
        let digest = backup::file_sha256(&snapshot).map_err(ServiceError::Backup)?;
        let manifest = bm::collect(&snapshot)?;
        let snapshot_bytes = std::fs::metadata(&snapshot)
            .map_err(|_| ServiceError::Backup(backup::BackupError::Io("bundle_meta")))?
            .len();
        Ok((
            stage,
            bm::BundleInventory {
                snapshot,
                snapshot_digest: digest,
                snapshot_bytes,
                db_version: crate::archive::ARCHIVE_USER_VERSION as u32,
                manifest,
            },
        ))
    }

    /// V3-26/2.1：把一份已归集快照发布为完整备份目录包。
    ///
    /// `dest` 是用户选择的目录包路径（尚不存在），暂存根在应用数据根的 `backup-staging`
    /// 下，与 `dest` 同卷由调用方（原生面板）保证。`include_originals` 决定是否携带原片，
    /// `preferences` 是界面提供的偏好投影；只有白名单字段进入包。
    ///
    /// # Errors
    ///
    /// 无档库、归集规划／发布失败或目标被占。
    pub fn bundle_publish(
        &self,
        dest: &Path,
        include_originals: bool,
        preferences: &std::collections::BTreeMap<String, String>,
    ) -> Result<backup::bundle::package::PublishedBundle, ServiceError> {
        self.bundle_publish_projected(
            dest,
            include_originals,
            &backup::bundle::preferences::from_source(preferences),
        )
    }

    /// V4-21/任务13：按选定偏好组从持久快照投影并发布完整备份（可选携带原片）。
    ///
    /// # Errors
    ///
    /// 无档库、归集规划／发布失败或目标被占。
    pub fn bundle_publish_with_groups(
        &self,
        dest: &Path,
        include_originals: bool,
        groups: &[String],
    ) -> Result<backup::bundle::package::PublishedBundle, ServiceError> {
        let projected = self.portable_preferences_for_groups(groups);
        self.bundle_publish_projected(
            dest,
            include_originals,
            &backup::bundle::preferences::from_source(&projected),
        )
    }

    fn bundle_publish_projected(
        &self,
        dest: &Path,
        include_originals: bool,
        carried: &backup::bundle::preferences::MigratablePreferences,
    ) -> Result<backup::bundle::package::PublishedBundle, ServiceError> {
        use backup::bundle::{collect, creation, package};
        let (stage, inventory) = self.bundle_inventory_owned()?;
        let workspace = self.backup_workspace_dir()?;
        let data_root = workspace.parent().unwrap_or(&workspace);
        let plan = collect::plan(
            &inventory.manifest,
            data_root,
            collect::CollectOptions { include_originals },
        )?;
        let preflight = creation::preflight(&inventory, &plan, dest, include_originals)?;
        if !preflight.volume.name_free {
            return Err(ServiceError::Backup(backup::BackupError::Target(
                "name_occupied",
            )));
        }
        if !preflight.volume.writable {
            return Err(ServiceError::Backup(backup::BackupError::Target(
                "parent_not_writable",
            )));
        }
        if preflight.space_verdict == "insufficient" {
            return Err(ServiceError::Backup(backup::BackupError::Io(
                "space_insufficient",
            )));
        }
        let parent = dest
            .parent()
            .ok_or(backup::BackupError::Io("target_no_parent"))?;
        let has_prefs = !carried.favorite_tools.is_empty()
            || !carried.shortcuts.is_empty()
            || carried.preferred_format.is_some()
            || carried.theme.is_some()
            || carried.export_format.is_some()
            || carried.export_size.is_some();
        let prefs_ref = (has_prefs || !carried.values.is_empty()).then_some(carried);
        let created_at = backup::flow::now_secs();
        let expected_manifest = package::build_manifest(
            &inventory,
            &plan,
            prefs_ref,
            package::PublishOptions { created_at },
        );
        let expected_digest = expected_manifest
            .to_json()
            .map(|text| backup::file_sha256_from_bytes(text.as_bytes()))
            .unwrap_or_default();
        let op_id = backup::flow::new_id("bundle-c-");
        // V4-21/任务11：从取得一致快照起保护其全部依赖，直到载荷复制完成或失败。
        let _protection = self.protect_resource_identities(
            &op_id,
            "backup",
            inventory
                .manifest
                .dependencies
                .iter()
                .map(|dep| dep.identity.clone()),
        )?;
        // 一次创建操作的身份贯穿登记、目标卷暂存与发布：暂存名以创建意图为准。
        let staging_name = format!(".lumicraft-stage-{op_id}");
        let record = creation::record_pending(
            &workspace,
            &preflight,
            &op_id,
            &staging_name,
            &expected_digest,
        )?;
        // 发布前复核预检绑定的源快照与目标目录身份。
        let current = creation::inspect_target(parent, &preflight.final_name)?;
        if current.dev != preflight.volume.dev || !current.name_free {
            return Err(ServiceError::Backup(backup::BackupError::Target(
                "target_changed",
            )));
        }
        // 目标卷上的应用专属暂存目录写完、校验后无覆盖原子发布；跨卷不再 EXDEV。
        let result = package::publish_with_staging(
            dest,
            parent,
            &inventory,
            &plan,
            prefs_ref,
            package::PublishOptions { created_at },
            &staging_name,
        );
        // 快照是归集时复制的临时件，发布成功与否都由所有权登记清理。
        drop(stage);
        match result {
            Ok(published) => {
                creation::finish(&workspace, &record, &published.manifest);
                Ok(published)
            }
            Err(error) => Err(ServiceError::from(error)),
        }
    }

    /// V4-03：绑定本次一致快照的创建预检，展示目标卷、估算空间与携带／缺件情况。
    ///
    /// # Errors
    ///
    /// 门位未落定、快照失败、父目录不可读或目标非法。
    pub fn bundle_create_preflight(
        &self,
        dest: &Path,
        include_originals: bool,
    ) -> Result<backup::bundle::creation::CreatePreflight, ServiceError> {
        use backup::bundle::{collect, creation};
        let (stage, inventory) = self.bundle_inventory_owned()?;
        let workspace = self.backup_workspace_dir()?;
        let data_root = workspace.parent().unwrap_or(&workspace);
        let plan = collect::plan(
            &inventory.manifest,
            data_root,
            collect::CollectOptions { include_originals },
        )?;
        let preflight = creation::preflight(&inventory, &plan, dest, include_originals)?;
        drop(stage);
        Ok(preflight)
    }

    /// V4-21/任务14：从已预检的完整备份独立应用选定组的偏好（不触碰档库与队列）。
    ///
    /// # Errors
    ///
    /// 预检票不存在、偏好摘要不符、损坏/版本未知或持久化写失败（候选保留可重试）。
    pub fn bundle_preferences_apply(
        &self,
        ticket_id: &str,
        prefs_digest: &str,
        groups: &[String],
    ) -> Result<crate::user_preferences::UserPreferencesView, ServiceError> {
        let ticket = lock(&self.bundle_ticket)?
            .as_ref()
            .filter(|ticket| ticket.id == ticket_id)
            .cloned()
            .ok_or(ServiceError::Fault("prefs.ticket_missing"))?;
        let path = ticket
            .staged_preferences
            .as_ref()
            .ok_or(ServiceError::Fault("prefs.unavailable"))?;
        let bytes = std::fs::read(path).map_err(|_| ServiceError::Fault("prefs.unreadable"))?;
        let digest = backup::file_sha256_from_bytes(&bytes);
        if !digest.eq_ignore_ascii_case(prefs_digest) {
            return Err(ServiceError::Fault("prefs.digest_mismatch"));
        }
        let text = std::string::String::from_utf8(bytes)
            .map_err(|_| ServiceError::Fault("prefs.invalid"))?;
        let prefs = backup::bundle::preferences::MigratablePreferences::from_json(&text)
            .map_err(|_| ServiceError::Fault("prefs.invalid"))?;
        let mut values = prefs.values.clone();
        if let Some(theme) = prefs.theme.as_deref() {
            values.insert("lumicraft.theme".into(), theme.into());
        }
        if let Some(format) = prefs.export_format.as_deref() {
            let mut defaults = serde_json::Map::new();
            defaults.insert("format".into(), serde_json::Value::String(format.into()));
            if let Some(size) = prefs.export_size.as_deref() {
                defaults.insert("size".into(), serde_json::Value::String(size.into()));
            }
            values.insert(
                "lumicraft.export.defaults.v1".into(),
                serde_json::Value::Object(defaults).to_string(),
            );
        }
        if !prefs.favorite_tools.is_empty() {
            values.insert(
                "lumicraft.toolPrefs.v1".into(),
                format!(
                    "{{\"favorites\":{},\"recent\":[],\"shortcuts\":{{}}}}",
                    serde_json::to_string(&prefs.favorite_tools).unwrap_or_default()
                ),
            );
        }
        let archive_id = ticket.snapshot_digest.clone();
        self.user_prefs_stage_candidate(&archive_id, prefs_digest, &values)?;
        self.user_prefs_apply_candidate(&archive_id, prefs_digest, groups)
    }

    /// V4-21/任务14：取消或回退恢复候选（使待应用偏好失效）。
    ///
    /// # Errors
    ///
    /// 预检票不存在或持久化写失败。
    pub fn bundle_preferences_cancel(
        &self,
        ticket_id: &str,
    ) -> Result<crate::user_preferences::UserPreferencesView, ServiceError> {
        let ticket = lock(&self.bundle_ticket)?
            .as_ref()
            .filter(|ticket| ticket.id == ticket_id)
            .cloned()
            .ok_or(ServiceError::Fault("prefs.ticket_missing"))?;
        self.user_prefs_cancel_candidate(&ticket.snapshot_digest)
    }

    /// V4-03：重开后核对本档库完整包发布的待补回执记录。
    ///
    /// # Errors
    ///
    /// 无工作区目录。
    pub fn bundle_reconcile_creations(
        &self,
    ) -> Result<Vec<backup::bundle::creation::CreationReconcile>, ServiceError> {
        let workspace = self.backup_workspace_dir()?;
        Ok(backup::bundle::creation::reconcile(&workspace))
    }

    /// V4-02：运行中失败或重新选择备份前，先用同一裁决处理活动恢复记录。
    /// 无活动记录时直接通过；有则在同一工作区锁下裁决，受阻时保留双方与记录并返回原因。
    ///
    /// # Errors
    ///
    /// 活动恢复记录不可裁决或工作区锁被占用。
    fn adjudicate_active_restore(&self, workspace: &Path) -> Result<(), ServiceError> {
        let has_records = workspace.join(".c29-restore").exists()
            || workspace
                .join(backup::bundle::provenance::PROVENANCE_FILE)
                .exists();
        if !has_records {
            return Ok(());
        }
        // 已接档时本进程正持有工作区锁；空白态临时取同一把锁覆盖裁决。
        let guard = if self.archive_attached() {
            None
        } else {
            Some(
                crate::archive::WorkspaceLock::acquire(workspace).map_err(|_| {
                    ServiceError::Backup(backup::BackupError::Unsettled("workspace_lock"))
                })?,
            )
        };
        let result = backup::bundle::restore::adjudicate_boot(workspace);
        drop(guard);
        match result {
            Ok(_) => {
                self.set_boot_block(None);
                Ok(())
            }
            Err(block) => {
                let code = block.code;
                self.set_boot_block(Some(block));
                Err(ServiceError::Backup(backup::BackupError::Undecidable(code)))
            }
        }
    }

    /// V3-26/2.2：对完整备份目录包做预检，签发一次性恢复票。
    ///
    /// 只产生展示摘要与票，不切换档库；声明缺件与外部引用不阻断，声明携带的载荷损坏则整包拒绝。
    /// 换选使旧票失效并清理其暂存。V4-02：先以同一裁决处理活动恢复记录。
    ///
    /// # Errors
    ///
    /// 无数据目录、活动恢复记录受阻、目录包损坏或不兼容、载荷校验失败。
    pub fn bundle_precheck(
        &self,
        candidate: &Path,
    ) -> Result<backup::bundle::restore::BundleCandidate, ServiceError> {
        use backup::bundle::restore;
        let workspace = self.backup_workspace_dir()?;
        // 重新选择备份前先处理活动恢复记录；归属未明时不覆盖活动记录。
        self.adjudicate_active_restore(&workspace)?;
        let staging_dir = workspace.join("backup-staging").join("restore");
        let options = restore::PrecheckOptions {
            staging_dir: staging_dir.clone(),
            op_id: backup::flow::new_id("bundle-rs-"),
            ticket_id: backup::flow::new_id("brst-"),
            current_db: Some(workspace.join(crate::archive::DB_FILE_NAME)),
        };
        let (summary, ticket) =
            restore::precheck(candidate, &options).map_err(ServiceError::from)?;
        if let Ok(mut slot) = self.bundle_ticket.lock() {
            if let Some(old) = slot.take() {
                let _ =
                    std::fs::remove_dir_all(old.staged_snapshot.parent().unwrap_or(&staging_dir));
            }
            *slot = Some(ticket);
        }
        Ok(summary)
    }

    /// V3-27/V4-02：确认完整备份目录包恢复：消费已验票 → 私有暂存装配（原片与受管素材
    /// 无覆盖发布计划、候选库重绑定）→ 封门排空 → 同一工作区独占锁内完成切库准备、
    /// 归属登记、载荷发布、安装与提交。携带原片时需传入用户选定的 Finder 目录。
    ///
    /// 恢复后的冻结队列以持久暂停状态等待核对与目标确认；成功后应用需重启。
    /// 确认前失败会回收本次载荷并重新接回旧库；安装后的未决结果保留记录交由启动裁决。
    ///
    /// # Errors
    /// 票失效、原片目录缺失、目标冲突、载荷或重绑定失败、门位未落定或切换不可裁决。
    pub fn bundle_confirm_at(
        &self,
        ticket_id: &str,
        digest: &str,
        originals_dir: Option<&Path>,
    ) -> Result<BundleRestoreOutcome, ServiceError> {
        use backup::bundle::restore;
        let workspace = self.backup_workspace_dir()?;
        // 运行中失败后重试或重新确认：先处理活动恢复记录。
        self.adjudicate_active_restore(&workspace)?;
        let ticket = {
            let slot = self
                .bundle_ticket
                .lock()
                .map_err(|_| ServiceError::Fault("backup.bundle_ticket"))?;
            restore::consume(slot.as_ref(), ticket_id, digest).map_err(ServiceError::from)?
        };
        let data_root = workspace
            .parent()
            .map_or_else(|| workspace.clone(), Path::to_path_buf);
        let op_id = backup::flow::new_id("bundle-res-");

        // 1) 私有暂存装配：重绑定、载荷落点与占用预检；失败不触碰活动库。
        let assembly =
            restore::assemble_restore(&ticket, &op_id, &workspace, &data_root, originals_dir)?;

        // 2) 封门排空并停止保存线程；此前失败旧服务仍可用。
        self.maintenance_quiesce()?;
        self.queue.request_stop();
        let worker = lock(&self.writer)?.take();
        if let Some(worker) = worker {
            worker.join();
        }
        *lock(&self.lut)? = None;
        self.bump_archive_epoch();
        let attached = lock(&self.archive)?.take();
        let had_attached = attached.is_some();
        let db_path = workspace.join(crate::archive::DB_FILE_NAME);

        // 3) 持锁切换：已接档用同一 guard 覆盖 checkpoint／关连接／全部恢复步骤；
        //    空白态独立取同一把锁，并先在持锁下处理旧库 WAL。
        let mut outcome: Option<restore::InstallOutcome> = None;
        let hooks = self
            .restore_hooks
            .lock()
            .map(|slot| *slot)
            .unwrap_or_default();
        if let Some(archive) = attached {
            let Ok(arc) = Arc::try_unwrap(archive) else {
                self.backup_gate.unseal();
                return Err(ServiceError::Backup(backup::BackupError::Unsettled(
                    "archive_holder",
                )));
            };
            let _ = arc.switch_locked(|db| -> Result<(), crate::archive::ArchiveError> {
                outcome = Some(restore::install_locked(&assembly, &ticket, db, &hooks));
                Err(crate::archive::ArchiveError::Write("restore_done"))
            });
        } else {
            let Ok(guard) = crate::archive::WorkspaceLock::acquire(&workspace) else {
                self.backup_gate.unseal();
                return Err(ServiceError::Backup(backup::BackupError::Unsettled(
                    "workspace_lock",
                )));
            };
            if let Err(error) = restore::prepare_db_for_install(&db_path) {
                drop(guard);
                self.backup_gate.unseal();
                return Err(error);
            }
            outcome = Some(restore::install_locked(
                &assembly, &ticket, &db_path, &hooks,
            ));
            drop(guard);
        }

        match outcome {
            Some(restore::InstallOutcome::Committed {
                published_files,
                reused_files,
                migration_batches,
            }) => {
                if let Ok(mut slot) = self.bundle_ticket.lock() {
                    *slot = None;
                }
                Ok(BundleRestoreOutcome {
                    op_id,
                    published_files,
                    reused_files,
                    rebound_rows: assembly.rebound_rows,
                    migration_batches,
                })
            }
            Some(restore::InstallOutcome::Aborted(error)) => {
                // 旧库未动、本次记录与载荷已回收：接回旧库并解门，允许重新预检后再试。
                if had_attached {
                    let _ = self.attach_archive(&workspace);
                }
                self.backup_gate.unseal();
                Err(error)
            }
            Some(restore::InstallOutcome::Pending(error)) => {
                // 已尝试安装或记录未定：保留门槛与全部记录，交由启动裁决／重新检查处理。
                Err(error)
            }
            None => {
                self.backup_gate.unseal();
                Err(ServiceError::Fault("bundle.install"))
            }
        }
    }

    /// V3-26/2.2 兼容入口：无携带原片的整库确认（行为与 `bundle_confirm_at(..., None)` 一致）。
    ///
    /// # Errors
    /// 见 [`Self::bundle_confirm_at`]。
    pub fn bundle_confirm(&self, ticket_id: &str, digest: &str) -> Result<(), ServiceError> {
        self.bundle_confirm_at(ticket_id, digest, None).map(|_| ())
    }

    /// V4-02：读取当前档库的迁移状态（恢复身份与逐批逐行分类）；普通本机库返回 `None`。
    ///
    /// # Errors
    ///
    /// 无工作区、读取失败或记录损坏。
    pub fn bundle_migration_status(
        &self,
    ) -> Result<Option<backup::bundle::migration::MigrationState>, ServiceError> {
        use backup::bundle::migration;
        if let Some(archive) = self.archive_handle() {
            return migration::read_state(&archive).map_err(ServiceError::from);
        }
        let workspace = self.backup_workspace_dir()?;
        migration::read_state_file(&workspace.join(crate::archive::DB_FILE_NAME))
            .map_err(ServiceError::from)
    }

    /// V4-02：只读核对迁移批次的旧发布证据（匹配成片补记、证据不足保持待核对，旧目录只读）。
    ///
    /// # Errors
    ///
    /// 无已接档库、旁文件导入暂停中、批次不存在或写档失败。
    pub fn bundle_migration_reconcile(
        &self,
        queue_kind: &str,
        batch_id: &str,
    ) -> Result<backup::bundle::migration::MigrationState, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let workspace = self.backup_workspace_dir()?;
        backup::bundle::migration::reconcile_batch(&archive, &workspace, queue_kind, batch_id)
    }

    /// V4-02：核对迁移队列冻结输入（原片/修订/素材/字形），逐行阻断缺件并保留其余可续。
    ///
    /// # Errors
    ///
    /// 无已接档库、旁文件导入暂停中、批次或队列记录缺失。
    pub fn bundle_migration_verify_inputs(
        &self,
        queue_kind: &str,
        batch_id: &str,
    ) -> Result<backup::bundle::migration::MigrationState, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        backup::bundle::migration::verify_inputs(self, &archive, queue_kind, batch_id)
    }

    /// V4-02：为待核对且输入齐备的行生成「另存一份」计划（只读）。
    ///
    /// # Errors
    ///
    /// 无已接档库、批次或行不可另存、输入缺失或目标与旧路径重叠。
    pub fn bundle_migration_save_as_plan(
        &self,
        queue_kind: &str,
        batch_id: &str,
        row_id: &str,
        target_dir: &Path,
    ) -> Result<backup::bundle::migration::MigrationSaveAsPlan, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        backup::bundle::migration::save_as_plan(&archive, queue_kind, batch_id, row_id, target_dir)
    }

    /// V4-02：确认另存计划：仅接纳原计划并保留旧尝试事实，新授权与队列载荷同事务落盘。
    ///
    /// # Errors
    ///
    /// 无已接档库、计划过时、行不可另存、输入缺失或写档失败。
    pub fn bundle_migration_save_as_confirm(
        &self,
        queue_kind: &str,
        batch_id: &str,
        row_id: &str,
        target_dir: &Path,
        plan_digest: &str,
    ) -> Result<backup::bundle::migration::MigrationSaveAsOutcome, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        backup::bundle::migration::save_as_confirm(
            &archive,
            queue_kind,
            batch_id,
            row_id,
            target_dir,
            plan_digest,
        )
    }

    /// V4-02：为新目标目录生成迁移出片计划（只读）：实际路径、逐行文件名、避让与阻断。
    ///
    /// # Errors
    ///
    /// 无已接档库、批次不存在、目标与旧路径重叠或导入暂停中。
    pub fn bundle_migration_plan_target(
        &self,
        queue_kind: &str,
        batch_id: &str,
        target_dir: &Path,
    ) -> Result<backup::bundle::migration::MigrationTargetPlan, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        backup::bundle::migration::plan_target(&archive, queue_kind, batch_id, target_dir)
    }

    /// V4-02：确认新目标计划：只接纳原计划并同事务落盘授权与队列变更。
    ///
    /// # Errors
    ///
    /// 无已接档库、计划过时、批次不存在、目标重叠或写档失败。
    pub fn bundle_migration_confirm_target(
        &self,
        queue_kind: &str,
        batch_id: &str,
        target_dir: &Path,
        plan_digest: &str,
    ) -> Result<backup::bundle::migration::MigrationTargetConfirm, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        backup::bundle::migration::confirm_target(
            &archive,
            queue_kind,
            batch_id,
            target_dir,
            plan_digest,
        )
    }

    /// V4-02：兼容入口：按新目标计划确认并继续可续行（等价于 `plan_target` + `confirm_target` + 续跑）。
    ///
    /// # Errors
    ///
    /// 目标目录不可用、无迁移记录、批次未知或已确认、二次运行失败。
    pub fn bundle_migration_confirm(
        &self,
        queue_kind: &str,
        batch_id: &str,
        target_dir: &Path,
    ) -> Result<MigrationConfirmOutcome, ServiceError> {
        use crate::layout_ticket::RowState;
        use backup::bundle::migration;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        if let Some(existing) = archive
            .migration_batch(queue_kind, batch_id)
            .map_err(|_| ServiceError::Fault("migration.read"))?
            && existing.state == "confirmed"
            && !existing.paused
        {
            return Err(ServiceError::Fault("migration.already_confirmed"));
        }
        let plan = migration::plan_target(&archive, queue_kind, batch_id, target_dir)?;
        let confirmed = migration::confirm_target(
            &archive,
            queue_kind,
            batch_id,
            target_dir,
            &plan.plan_digest,
        )?;
        if confirmed.already_confirmed {
            return Err(ServiceError::Fault("migration.already_confirmed"));
        }
        let mut outcome = MigrationConfirmOutcome {
            queue_kind: queue_kind.to_string(),
            batch_id: batch_id.to_string(),
            target_dir: confirmed.target_dir.clone(),
            settled: Vec::new(),
            attention: Vec::new(),
            continued: Vec::new(),
            continued_batch: None,
            failed: Vec::new(),
        };
        for row in &plan.rows {
            match row.action.as_str() {
                "skip" => {
                    if row.reason.as_deref() != Some("migration.existing_result") {
                        outcome.settled.push(row.row_id.clone());
                    }
                }
                "blocked" => outcome.attention.push(row.row_id.clone()),
                _ => {}
            }
        }
        if confirmed.authorized.is_empty() {
            return Ok(outcome);
        }
        match queue_kind {
            "layout" => match self.layout_export_run(batch_id) {
                Ok(ran) => {
                    for row_id in &confirmed.authorized {
                        let Some(row) = ran.rows.iter().find(|row| row.row_id == *row_id) else {
                            continue;
                        };
                        match row.state {
                            RowState::Published => outcome.continued.push(row_id.clone()),
                            RowState::Failed | RowState::NeedsReconcile => {
                                outcome.failed.push((
                                    row_id.clone(),
                                    row.reason
                                        .clone()
                                        .unwrap_or_else(|| "layout_export.failed".to_string()),
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                Err(error) => {
                    for row_id in &confirmed.authorized {
                        outcome.failed.push((row_id.clone(), error.stable_code()));
                    }
                }
            },
            "photo" => match self.export_continue(batch_id) {
                Ok(id) => outcome.continued_batch = Some(id.to_string()),
                Err(error) => {
                    for row_id in &confirmed.authorized {
                        outcome.failed.push((row_id.clone(), error.stable_code()));
                    }
                }
            },
            _ => return Err(ServiceError::Fault("migration.queue_kind")),
        }
        Ok(outcome)
    }

    /// 取消完整备份候选：使票失效并清理其暂存。
    pub fn bundle_cancel(&self) {
        if let Ok(mut slot) = self.bundle_ticket.lock()
            && let Some(old) = slot.take()
            && let Some(parent) = old.staged_snapshot.parent()
        {
            let _ = std::fs::remove_dir_all(parent);
        }
    }

    // ---- V4-22 · 选择性恢复 ----------------------------------------------------

    /// 打开一份选择性恢复候选并核对身份：现行目录包或受支持的旧 `.lcbackup` 单文件。
    ///
    /// 旧快照只在私有暂存副本上升级后复核；清单声明缺失的载荷不拒绝候选。成功后换下的
    /// 旧候选立即释放其暂存。
    ///
    /// # Errors
    ///
    /// 无数据目录、活动恢复记录受阻、候选损坏／不兼容／含链接或特殊文件、私有暂存不可写。
    pub fn selective_restore_open(
        &self,
        path: &Path,
        kind: &str,
    ) -> Result<backup::selective::CandidateView, ServiceError> {
        let workspace = self.backup_workspace_dir()?;
        self.adjudicate_active_restore(&workspace)?;
        let opened = backup::selective::open_candidate(&workspace, path, kind)
            .map_err(ServiceError::Backup)?;
        let view = opened.view.clone();
        let mut slot = self
            .selective_candidate
            .lock()
            .map_err(|_| ServiceError::Fault("selective.candidate_slot"))?;
        let previous = slot.take();
        *slot = Some(Box::new(opened));
        drop(slot);
        drop(previous);
        if let Ok(mut ticket) = self.selective_plan_ticket.lock() {
            *ticket = None;
        }
        Ok(view)
    }

    /// 关闭当前选择性恢复候选并清理其私有暂存。带候选标识时只关闭仍为当前的那个，
    /// 避免迟到释放影响已换上的新候选。
    pub fn selective_restore_close(&self, candidate_id: Option<&str>) {
        if let Ok(mut slot) = self.selective_candidate.lock() {
            let should_close = match (slot.as_ref(), candidate_id) {
                (Some(current), Some(id)) => current.view.candidate_id == id,
                (Some(_), None) => true,
                (None, _) => false,
            };
            if should_close {
                let old = slot.take();
                drop(slot);
                drop(old);
                if let Ok(mut ticket) = self.selective_plan_ticket.lock() {
                    *ticket = None;
                }
            }
        }
    }

    /// 当前选择性恢复候选标识（诊断与后续步骤绑定用）。
    #[must_use]
    pub fn selective_restore_candidate_id(&self) -> Option<String> {
        self.selective_candidate
            .lock()
            .ok()
            .and_then(|slot| slot.as_ref().map(|c| c.view.candidate_id.clone()))
    }

    /// 列出当前候选的已保存照片方案与排版作品（含备份时间、照片总数），支持按名称查找。
    ///
    /// 分页返回，单页上限 200；每条带确切修订与修订令牌。
    ///
    /// # Errors
    ///
    /// 无当前候选、候选标识已过期或候选快照索引不可读。
    pub fn selective_restore_catalog(
        &self,
        candidate_id: Option<&str>,
        query: &str,
        offset: usize,
        limit: usize,
    ) -> Result<backup::selective::CatalogPage, ServiceError> {
        let slot = self
            .selective_candidate
            .lock()
            .map_err(|_| ServiceError::Fault("selective.candidate_slot"))?;
        let candidate = slot
            .as_ref()
            .ok_or(ServiceError::Stale("selective.no_candidate"))?;
        if let Some(id) = candidate_id.filter(|id| !id.is_empty())
            && candidate.view.candidate_id != id
        {
            return Err(ServiceError::Stale("selective.candidate_stale"));
        }
        let (offset, limit) = backup::selective::catalog::normalize_page(offset, limit);
        let (matched, items) =
            backup::selective::catalog::catalog(&candidate.staged_snapshot, query, offset, limit)
                .map_err(ServiceError::Backup)?;
        let total_items = backup::selective::catalog::count_items(&candidate.staged_snapshot)
            .map_err(ServiceError::Backup)?;
        let view = &candidate.view;
        Ok(backup::selective::CatalogPage {
            candidate_id: view.candidate_id.clone(),
            kind: view.kind.clone(),
            created_at: view.created_at,
            photo_count: view.photo_count,
            work_count: view.work_count,
            variant_count: view.variant_count,
            total_items,
            matched_items: matched,
            offset,
            limit,
            has_more: offset.saturating_add(items.len()) < matched,
            query: query.trim().to_string(),
            items,
        })
    }

    /// 用备份内选中修订生成按需预览小图；不改当前档库、会话与候选状态。
    ///
    /// 返回回执元数据与 PNG 字节；过期修订、缺件或渲染失败返回稳定错误，目录仍可用。
    ///
    /// # Errors
    ///
    /// 无当前候选、候选或修订已过期、条目不存在、预览资源缺失、渲染失败或预算不足。
    pub fn selective_restore_preview(
        &self,
        req: &backup::selective::SelectivePreviewReq,
    ) -> Result<(backup::selective::SelectivePreviewMeta, Vec<u8>), ServiceError> {
        let candidate = {
            let slot = self
                .selective_candidate
                .lock()
                .map_err(|_| ServiceError::Fault("selective.candidate_slot"))?;
            let current = slot
                .as_ref()
                .ok_or(ServiceError::Stale("selective.no_candidate"))?;
            if let Some(id) = req.candidate_id.as_deref().filter(|id| !id.is_empty())
                && current.view.candidate_id != id
            {
                return Err(ServiceError::Stale("selective.candidate_stale"));
            }
            current.preview_candidate()
        };
        backup::selective::render_preview(self, &candidate, req)
    }

    /// 用只读候选与目标视图解析所选项目的依赖；不登记来源绑定、不写目标档库。
    ///
    /// `selected_item_ids` 是目录条目 ID（`photo:<id>` / `layout:<id>`）；结果只含所选
    /// 范围及其附带的确切照片修订，按依赖身份去重并保留来源与初步可用状态。
    ///
    /// # Errors
    ///
    /// 无当前候选、候选标识已过期、条目非法或不存在、快照或目标只读视图不可读。
    pub fn selective_restore_dependencies(
        &self,
        candidate_id: Option<&str>,
        selected_item_ids: &[String],
    ) -> Result<backup::selective::DependencyResolution, ServiceError> {
        let candidate = {
            let slot = self
                .selective_candidate
                .lock()
                .map_err(|_| ServiceError::Fault("selective.candidate_slot"))?;
            let current = slot
                .as_ref()
                .ok_or(ServiceError::Stale("selective.no_candidate"))?;
            if let Some(id) = candidate_id.filter(|id| !id.is_empty())
                && current.view.candidate_id != id
            {
                return Err(ServiceError::Stale("selective.candidate_stale"));
            }
            current.dependency_candidate()
        };
        let workspace = self.backup_workspace_dir()?;
        let target_db = workspace.join(crate::archive::DB_FILE_NAME);
        let data_root = workspace.parent().unwrap_or(&workspace);
        backup::selective::resolve_dependencies(
            &candidate,
            &target_db,
            data_root,
            selected_item_ids,
        )
    }

    /// 逐项核验所选依赖并应用本次重连选择；只读候选与目标视图，不写目标档库。
    ///
    /// 结果逐项给出可恢复或受阻、阻塞原因与验证范围；重连仅影响本次结果，补齐依赖后
    /// 再次调用即可按最新证据刷新。
    ///
    /// # Errors
    ///
    /// 无当前候选、候选标识已过期、条目非法或不存在、快照或目标只读视图不可读。
    pub fn selective_restore_verify(
        &self,
        req: &backup::selective::SelectiveVerifyReq,
    ) -> Result<backup::selective::SelectiveVerification, ServiceError> {
        let candidate = {
            let slot = self
                .selective_candidate
                .lock()
                .map_err(|_| ServiceError::Fault("selective.candidate_slot"))?;
            let current = slot
                .as_ref()
                .ok_or(ServiceError::Stale("selective.no_candidate"))?;
            if let Some(id) = req.candidate_id.as_deref().filter(|id| !id.is_empty())
                && current.view.candidate_id != id
            {
                return Err(ServiceError::Stale("selective.candidate_stale"));
            }
            current.dependency_candidate()
        };
        let workspace = self.backup_workspace_dir()?;
        let target_db = workspace.join(crate::archive::DB_FILE_NAME);
        let data_root = workspace.parent().unwrap_or(&workspace);
        let coretext = self.coretext_binary().ok();
        let max_source_bytes = self.budget.config().max_source_bytes;
        backup::selective::verify_selection(
            &candidate,
            &target_db,
            data_root,
            req,
            coretext.as_deref(),
            max_source_bytes,
        )
    }

    /// 比较目标档库并生成冲突与落点计划；不写目标档库、受管资源或输出目录。
    ///
    /// 计划含每项的新增/新方案/另名副本/复用/跳过选项、附带的照片修订、资源落点与
    /// 歧义诊断；同一请求含重连时按最新核验结果重算。
    ///
    /// # Errors
    ///
    /// 无当前候选、候选标识已过期、条目非法或不存在、候选或目标只读视图不可读。
    pub fn selective_restore_plan(
        &self,
        req: &backup::selective::SelectivePlanReq,
    ) -> Result<backup::selective::SelectivePlan, ServiceError> {
        let (candidate, target_name, target_path) = {
            let slot = self
                .selective_candidate
                .lock()
                .map_err(|_| ServiceError::Fault("selective.candidate_slot"))?;
            let current = slot
                .as_ref()
                .ok_or(ServiceError::Stale("selective.no_candidate"))?;
            if let Some(id) = req.candidate_id.as_deref().filter(|id| !id.is_empty())
                && current.view.candidate_id != id
            {
                return Err(ServiceError::Stale("selective.candidate_stale"));
            }
            (
                current.dependency_candidate(),
                current.view.target_library_name.clone(),
                current.view.target_library_path.clone(),
            )
        };
        let workspace = self.backup_workspace_dir()?;
        let target_db = workspace.join(crate::archive::DB_FILE_NAME);
        let data_root = workspace.parent().unwrap_or(&workspace);
        let verify_req: backup::selective::SelectiveVerifyReq = req.into();
        let coretext = self.coretext_binary().ok();
        let max_source_bytes = self.budget.config().max_source_bytes;
        let verification = backup::selective::verify_selection(
            &candidate,
            &target_db,
            data_root,
            &verify_req,
            coretext.as_deref(),
            max_source_bytes,
        )?;
        let mut plan = backup::selective::build_plan(
            &candidate,
            &target_db,
            data_root,
            &target_name,
            &target_path,
            &verification,
            &req.skipped_item_ids,
            &req.renames,
        )?;
        let plan_id = backup::flow::new_id("selplan-");
        let plan_json = serde_json::to_string(&plan)
            .map_err(|_| ServiceError::Fault("selective.plan_encode"))?;
        let plan_digest = lumicraft_core::digest(&[plan_id.clone(), plan_json]);
        plan.plan_id.clone_from(&plan_id);
        plan.plan_digest.clone_from(&plan_digest);
        let target_generation = self
            .archive_handle()
            .and_then(|archive| {
                let conn = archive.connection().ok()?;
                crate::archive::selective_store::library_generation(&conn).ok()
            })
            .unwrap_or_default();
        if let Ok(mut ticket) = self.selective_plan_ticket.lock() {
            *ticket = Some(Box::new(backup::selective::PlanTicket {
                plan_id,
                candidate_id: plan.candidate_id.clone(),
                request: req.clone(),
                digest: plan_digest,
                op_id: backup::flow::new_id("selop-"),
                target_generation,
            }));
        }
        Ok(plan)
    }

    /// 提交已生成计划并执行选择性恢复；只提交计划标识，服务重新核对后发布与写入。
    ///
    /// 计划变化、目标库换代、受影响记录变化或依赖掉线时拒绝并要求重新核对；重复提交
    /// 同一计划返回原操作回执，不重复建立对象或文件。
    ///
    /// # Errors
    ///
    /// 计划过期/不存在、存在受阻项、候选不可用、空间不足、目标不可写/被占用、卷离线或
    /// 不支持无覆盖发布、档库事务失败。
    pub fn selective_restore_confirm(
        &self,
        req: &backup::selective::SelectiveConfirmReq,
    ) -> Result<backup::selective::SelectiveRestoreResult, ServiceError> {
        let ticket = {
            let slot = self
                .selective_plan_ticket
                .lock()
                .map_err(|_| ServiceError::Fault("selective.plan_ticket"))?;
            slot.as_ref()
                .filter(|ticket| ticket.plan_id == req.plan_id)
                .cloned()
                .ok_or(ServiceError::Stale("selective.plan_missing"))?
        };
        let (candidate, target_name, target_path) = {
            let slot = self
                .selective_candidate
                .lock()
                .map_err(|_| ServiceError::Fault("selective.candidate_slot"))?;
            let current = slot
                .as_ref()
                .filter(|current| current.view.candidate_id == ticket.candidate_id)
                .ok_or(ServiceError::Stale("selective.plan_stale"))?;
            (
                current.dependency_candidate(),
                current.view.target_library_name.clone(),
                current.view.target_library_path.clone(),
            )
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        {
            let conn = archive
                .connection()
                .map_err(|_| ServiceError::Fault("selective.target_busy"))?;
            let existing: Option<String> = conn
                .query_row(
                    "SELECT result_json FROM selective_restore_receipt WHERE op_id = ?1",
                    rusqlite::params![ticket.op_id],
                    |row| row.get(0),
                )
                .ok();
            if let Some(json) = existing
                && let Ok(result) =
                    serde_json::from_str::<backup::selective::SelectiveRestoreResult>(&json)
            {
                return Ok(result);
            }
            let generation = crate::archive::selective_store::library_generation(&conn)
                .map_err(|_| ServiceError::Fault("selective.target_generation"))?;
            if !ticket.target_generation.is_empty() && generation != ticket.target_generation {
                return Err(ServiceError::Stale("selective.target_changed"));
            }
        }
        let workspace = self.backup_workspace_dir()?;
        let target_db = workspace.join(crate::archive::DB_FILE_NAME);
        let data_root = workspace.parent().unwrap_or(&workspace);
        let verify_req: backup::selective::SelectiveVerifyReq = (&ticket.request).into();
        let coretext = self.coretext_binary().ok();
        let max_source_bytes = self.budget.config().max_source_bytes;
        let verification = backup::selective::verify_selection(
            &candidate,
            &target_db,
            data_root,
            &verify_req,
            coretext.as_deref(),
            max_source_bytes,
        )?;
        let plan = backup::selective::build_plan(
            &candidate,
            &target_db,
            data_root,
            &target_name,
            &target_path,
            &verification,
            &ticket.request.skipped_item_ids,
            &ticket.request.renames,
        )?;
        let plan_json = serde_json::to_string(&plan)
            .map_err(|_| ServiceError::Fault("selective.plan_encode"))?;
        let digest = lumicraft_core::digest(&[ticket.plan_id.clone(), plan_json]);
        if digest != ticket.digest {
            return Err(ServiceError::Stale("selective.plan_stale"));
        }
        backup::selective::execute_commit(
            self,
            &archive,
            &workspace,
            &candidate,
            &verification,
            &plan,
            &ticket.op_id,
            &ticket.digest,
        )
    }

    /// 核对选择性恢复专用区域内的未决操作；只报告状态，不删除或覆盖文件。
    ///
    /// # Errors
    ///
    /// 无当前档库或档库读取失败。
    pub fn selective_restore_recovery(
        &self,
    ) -> Result<Vec<backup::selective::SelectiveRecoveryEntry>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let workspace = self.backup_workspace_dir()?;
        backup::selective::reconcile(&workspace, &archive)
    }

    /// 条件恢复一条未决操作：仅清理能证明归属、未改动且无引用的文件，其余保留待核对。
    ///
    /// # Errors
    ///
    /// 无当前档库、操作记录不存在或档库读取失败。
    pub fn selective_restore_recovery_resolve(
        &self,
        op_id: &str,
    ) -> Result<backup::selective::SelectiveRecoveryEntry, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let workspace = self.backup_workspace_dir()?;
        backup::selective::resolve_abandoned(&workspace, &archive, op_id)
    }

    /// 查询档库内全部选择性恢复回执（重开后可查看已完成结果与旧代历史记录）。
    ///
    /// # Errors
    ///
    /// 无当前档库或档库读取失败。
    pub fn selective_restore_results(
        &self,
    ) -> Result<Vec<backup::selective::SelectiveRestoreResult>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let conn = archive
            .connection()
            .map_err(|_| ServiceError::Fault("selective.target_busy"))?;
        backup::selective::result::list_results(&conn)
    }

    /// 按恢复结果的目标 ID 打开照片方案或排版作品；切换前遵守未保存编辑保护。
    ///
    /// # Errors
    ///
    /// 无当前档库、目标对象不存在、修订不符或有未保存编辑且未明确放弃。
    pub fn selective_restore_open_result(
        &self,
        req: &backup::selective::SelectiveOpenResultReq,
    ) -> Result<backup::selective::SelectiveOpenResult, ServiceError> {
        if self.has_unsaved_edits() && !req.abandon_unsaved {
            return Err(ServiceError::Stale("selective.unsaved_edits"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        match req.target_kind.as_str() {
            "layout" => {
                let revision =
                    backup::selective::result::resolve_layout_target(&archive, &req.target_id)?
                        .ok_or(ServiceError::Fault("selective.result_missing"))?;
                if req
                    .target_revision
                    .is_some_and(|expected| expected != revision)
                {
                    return Err(ServiceError::Stale("selective.result_changed"));
                }
                Ok(backup::selective::SelectiveOpenResult {
                    target_kind: "layout".to_string(),
                    target_id: req.target_id.clone(),
                    opened: true,
                    source_path: None,
                    source_sha256: None,
                    variant_id: None,
                    revision: Some(revision),
                    layout_asset_id: Some(req.target_id.clone()),
                    reason: None,
                })
            }
            "photo" => {
                let variant_id = req
                    .target_variant_id
                    .as_deref()
                    .filter(|id| !id.is_empty())
                    .unwrap_or(&req.target_id);
                let conn = archive
                    .connection()
                    .map_err(|_| ServiceError::Fault("selective.target_busy"))?;
                let resolved = backup::selective::result::resolve_photo_target(
                    &conn,
                    variant_id,
                    req.target_revision,
                )?
                .ok_or(ServiceError::Fault("selective.result_missing"))?;
                Ok(backup::selective::SelectiveOpenResult {
                    target_kind: "photo".to_string(),
                    target_id: req.target_id.clone(),
                    opened: true,
                    source_path: Some(resolved.0),
                    source_sha256: Some(resolved.1),
                    variant_id: Some(variant_id.to_string()),
                    revision: Some(resolved.2),
                    layout_asset_id: None,
                    reason: None,
                })
            }
            _ => Err(ServiceError::Fault("selective.result_kind")),
        }
    }

    /// 手动创建备份：一致快照 → 封装 v1 → 无覆盖发布。成功仅在文件已发布时回报。
    ///
    /// `dest` 是用户选择的保存位置；应用数据目录内的路径被拒，不覆盖既有文件。
    ///
    /// # Errors
    ///
    /// 门位未落定、空间／路径故障或写出失败。
    pub fn backup_create(&self, dest: &Path) -> Result<backup::flow::BackupSummary, ServiceError> {
        self.maintenance_quiesce()?;
        let result = self.backup_create_locked(dest);
        self.backup_gate.unseal();
        result
    }

    fn backup_create_locked(
        &self,
        dest: &Path,
    ) -> Result<backup::flow::BackupSummary, ServiceError> {
        let workspace = self.backup_workspace_dir()?;
        // 应用数据根（workspace 的父目录）内部不许作为备份目标。
        let app_data = workspace.parent().unwrap_or(&workspace);
        let stage_dir = workspace.join("backup-staging");
        std::fs::create_dir_all(&stage_dir)
            .map_err(|_| ServiceError::Backup(backup::BackupError::Io("stage_dir")))?;
        let op_id = backup::flow::new_id("bak-");
        let snapshot_path = stage_dir.join(format!("{op_id}.sqlite3"));
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("backup.no_archive"))?;
        archive
            .consistent_snapshot_into(&snapshot_path)
            .map_err(ServiceError::Archive)?;
        let created_at = backup::flow::now_secs();
        let digest = backup::format::create(
            &snapshot_path,
            dest,
            created_at,
            crate::archive::ARCHIVE_USER_VERSION as u32,
            Some(app_data),
            &format!("{op_id}.lcstage"),
        )
        .map_err(backup::BackupError::from)?;
        let _ = std::fs::remove_file(&snapshot_path);
        Ok(backup::flow::BackupSummary {
            created_at,
            path: dest.to_string_lossy().to_string(),
            digest,
            db_version: crate::archive::ARCHIVE_USER_VERSION as u32,
        })
    }

    /// 候选预检：从同一文件句柄流式拷入私有暂存，核封装／摘要／结构／内容，签发一次性票。
    /// 只产生展示摘要；外部依赖离线不当作坏包。取消或换选调用 [`Self::backup_cancel`]。
    ///
    /// # Errors
    ///
    /// 候选损坏、版本不兼容、结构越界、字段超限或内部断链。
    pub fn backup_precheck(
        &self,
        candidate: &Path,
        workspace_dir: &Path,
    ) -> Result<backup::flow::CandidateSummary, ServiceError> {
        let stage_dir = workspace_dir.join("backup-staging");
        std::fs::create_dir_all(&stage_dir)
            .map_err(|_| ServiceError::Backup(backup::BackupError::Io("stage_dir")))?;
        let stage_name = format!("candidate-{}.sqlite3", backup::flow::new_id(""));
        let opened = backup::format::open_into_staging(candidate, &stage_dir, &stage_name)
            .map_err(backup::BackupError::from)?;
        // V3-25：受支持的旧备份先在私有暂存副本上升级到当前结构再校验；
        // 原备份文件不改写，票据摘要改绑迁移后的暂存快照。
        if opened.header.db_version != crate::archive::ARCHIVE_USER_VERSION as u32 {
            let from = i32::try_from(opened.header.db_version)
                .map_err(|_| ServiceError::Backup(backup::BackupError::Rejected("db_version")))?;
            let migrate = (|| -> Result<(), backup::BackupError> {
                if from <= 0 {
                    return Err(backup::BackupError::Rejected("db_version"));
                }
                let mut conn = rusqlite::Connection::open(&opened.staged_snapshot)
                    .map_err(|_| backup::BackupError::Rejected("upgrade_open"))?;
                crate::archive::migrate_to_current(&mut conn, &stage_dir, from)
                    .map_err(|_| backup::BackupError::Rejected("upgrade_migrate"))?;
                let busy: (i32, i32, i32) = conn
                    .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .map_err(|_| backup::BackupError::Rejected("upgrade_checkpoint"))?;
                if busy.0 != 0 {
                    return Err(backup::BackupError::Unsettled("upgrade_checkpoint_busy"));
                }
                conn.close()
                    .map_err(|_| backup::BackupError::Rejected("upgrade_close"))?;
                Ok(())
            })();
            if let Err(error) = migrate {
                let _ = std::fs::remove_file(&opened.staged_snapshot);
                return Err(ServiceError::Backup(error));
            }
        }
        // 摘要不符是封装层的事；这里已核摘要，接着核结构与内容。任何失败都清理暂存。
        let validation = (|| -> Result<backup::inspect::Inspection, ServiceError> {
            backup::schema::validate_schema(&opened.staged_snapshot)
                .map_err(ServiceError::Backup)?;
            backup::inspect::inspect(&opened.staged_snapshot).map_err(ServiceError::Backup)
        })();
        let inspection = match validation {
            Ok(i) => i,
            Err(e) => {
                let _ = std::fs::remove_file(&opened.staged_snapshot);
                return Err(e);
            }
        };
        // V4-24：生成尝试记录跟随本机档库实例，不随备份恢复带入目标库；
        // 在私有暂存副本上清空后按该副本重算摘要，票据绑定保持一致。
        backup::bundle::scrub_generative_attempts(&opened.staged_snapshot)
            .map_err(ServiceError::from)?;
        let digest = backup::file_sha256(&opened.staged_snapshot).map_err(ServiceError::Backup)?;
        let ticket = backup::flow::RestoreTicket {
            id: backup::flow::new_id("rst-"),
            created_at: opened.header.created_at,
            digest,
            staged_snapshot: opened.staged_snapshot,
            inspection,
            issued_at_ms: backup::flow::now_ms(),
        };
        let summary = ticket.summary();
        if let Ok(mut slot) = self.backup_ticket.lock() {
            // 换选使旧票失效并清理其暂存。
            if let Some(old) = slot.take() {
                let _ = std::fs::remove_file(&old.staged_snapshot);
            }
            *slot = Some(ticket);
        }
        Ok(summary)
    }

    /// 把当前确认的一套修法另存为 `.lcedit` 副本到用户另选的可写位置。
    /// 失败不改内存编辑、不碰主库；副本不含历史与原片本体。
    ///
    /// # Errors
    ///
    /// 无会话、目标被占或写出失败时返回错误。
    pub fn edit_copy_save(
        &self,
        dest: &Path,
    ) -> Result<backup::edit_copy::EditCopySummary, ServiceError> {
        let (binding, document, versions) = {
            let state = lock(&self.state)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let versions = state.committed.as_ref().map_or_else(
                || ImageVersions {
                    engine: lumicraft_core::ENGINE_VERSION.to_string(),
                    source_interpretation: "1".into(),
                    raw_mapping: None,
                    codec_policy: "1".into(),
                },
                |s| s.versions.clone(),
            );
            (binding, ledger.confirmed().clone(), versions)
        };
        backup::edit_copy::save_copy(
            dest,
            &binding,
            &document,
            &versions,
            backup::flow::now_secs(),
        )
        .map_err(ServiceError::Backup)
    }

    /// 把一份 `.lcedit` 作为新版本导入到当前原片：来源文档作为新版本起点，
    /// 不替换任何已有版本；原片须可核验，失败保留来源副本。
    ///
    /// # Errors
    ///
    /// 副本损坏、无会话、原片不可读或写入失败时返回错误。
    pub fn edit_copy_import(
        &self,
        path: &Path,
        name: &str,
    ) -> Result<crate::variant_flow::VariantSwitch, ServiceError> {
        let (_copy, document) = backup::edit_copy::read_copy(path).map_err(ServiceError::Backup)?;
        let (group, activation) = {
            let state = lock(&self.state)?;
            (
                state
                    .workspace
                    .clone()
                    .ok_or(ServiceError::Fault("workspace.none"))?,
                state.activation_id,
            )
        };
        let req = crate::variant_flow::VariantRequest {
            workspace_id: group.id,
            photo_id: group.current.unwrap_or_default(),
            activation_id: activation,
            variant_id: None,
            name: Some(name.to_string()),
            abandon: false,
            target_variant_id: None,
        };
        // 走与「从步骤另建」同一条临界区，只是起点来自副本文档。
        self.variant_from_document(req, document)
    }

    /// 预读一份 `.lcedit` 的摘要（只读，不导入）。改扩展名也不会被当整库恢复。
    ///
    /// # Errors
    ///
    /// 文件损坏、magic 不符或文档不可解释时返回错误。
    pub fn edit_copy_inspect(
        &self,
        path: &Path,
    ) -> Result<backup::edit_copy::EditCopySummary, ServiceError> {
        let (copy, _document) = backup::edit_copy::read_copy(path).map_err(ServiceError::Backup)?;
        let digest = backup::file_sha256(path).map_err(ServiceError::Backup)?;
        Ok(backup::edit_copy::EditCopySummary {
            created_at: 0,
            source_file_name: std::path::Path::new(&copy.source_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            digest,
            contains_notice: backup::edit_copy::CONTAINS_NOTICE,
        })
    }

    /// 列出本机自动轮换副本（按时间从新到旧）。只读，不改会话。
    ///
    /// # Errors
    ///
    /// 应用数据目录不可用或目录无法读取时返回错误。
    pub fn auto_backup_list(&self) -> Result<Vec<backup::rotation::RotationEntry>, ServiceError> {
        let workspace = self.backup_workspace_dir()?;
        let data_root = workspace.parent().unwrap_or(&workspace);
        backup::rotation::list(data_root).map_err(ServiceError::Backup)
    }

    /// 机会式生成当天自动副本：忙时或当天已有副本就跳过，不打断编辑。
    /// 在写入门排空后取一致快照，回读校验并轮换；失败只提示，不影响已保存的编辑。
    ///
    /// # Errors
    ///
    /// 门位未落定、无法接档或快照／封装失败时返回错误（调用方可忽略）。
    pub fn auto_backup_maybe(
        &self,
    ) -> Result<Option<backup::rotation::RotationEntry>, ServiceError> {
        if self
            .auto_backup_busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            if let Ok(mut slot) = self.auto_backup_status.lock() {
                slot.busy = true;
                slot.last_failure = Some(backup::rotation::AutoBackupFailure {
                    at: backup::flow::now_secs(),
                    stage: "busy".into(),
                    code: "service.backup.unsettled".into(),
                    message: "自动副本正在创建，请稍后再试".into(),
                });
            }
            return Err(ServiceError::Backup(backup::BackupError::Unsettled(
                "auto_backup_busy",
            )));
        }
        let result = self.auto_backup_maybe_inner();
        self.auto_backup_busy.store(false, Ordering::SeqCst);
        if let Ok(mut slot) = self.auto_backup_status.lock() {
            slot.busy = false;
            match &result {
                Ok(Some(entry)) => {
                    slot.last_success = Some(entry.clone());
                    slot.last_failure = None;
                }
                Ok(None) => {}
                Err(error) => slot.last_failure = Some(Self::auto_backup_failure(error)),
            }
        }
        result
    }

    /// V4-03：自动副本入口的持久可查询状态（最近成功、最近失败与旧副本列表）。
    #[must_use]
    pub fn auto_backup_status(&self) -> backup::rotation::AutoBackupStatus {
        let mut status = self
            .auto_backup_status
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default();
        status.busy = self.auto_backup_busy.load(Ordering::SeqCst);
        if status.last_success.is_none() {
            status.last_success = self
                .auto_backup_list()
                .ok()
                .and_then(|entries| entries.into_iter().next());
        }
        status
    }

    fn auto_backup_failure(error: &ServiceError) -> backup::rotation::AutoBackupFailure {
        let code = error.stable_code();
        let stage = match error {
            ServiceError::Backup(backup) => backup.stage(),
            ServiceError::Archive(_) => "snapshot",
            _ => "prepare",
        };
        let message = match error {
            ServiceError::Backup(backup) => match backup {
                backup::BackupError::Unsettled("auto_backup_busy") => {
                    "自动副本正在创建，请稍后再试".to_string()
                }
                backup::BackupError::Unsettled(_) => {
                    "有未落定的写入或维护操作挡住自动副本，等保存完成后可单独重试".to_string()
                }
                backup::BackupError::Undecidable(_) => {
                    "整库恢复记录待核对，自动副本已暂停以免覆盖现场".to_string()
                }
                backup::BackupError::Target(_) | backup::BackupError::Io(_) => {
                    "目标不可写、空间不足或盘已断开；保留上一份有效副本，可换位置或稍后重试"
                        .to_string()
                }
                _ => "自动副本创建失败，保留上一份有效副本，可单独重试".to_string(),
            },
            ServiceError::Archive(_) => "无法取得一致档库快照，请稍后单独重试".to_string(),
            _ => "自动副本准备失败，可单独重试；已保存的编辑不受影响".to_string(),
        };
        backup::rotation::AutoBackupFailure {
            at: backup::flow::now_secs(),
            stage: stage.to_string(),
            code,
            message,
        }
    }

    fn auto_backup_maybe_inner(
        &self,
    ) -> Result<Option<backup::rotation::RotationEntry>, ServiceError> {
        let workspace = self.backup_workspace_dir()?;
        self.adjudicate_active_restore(&workspace)?;
        self.maintenance_quiesce()?;
        let result = self.auto_backup_bundle_locked(&workspace);
        self.backup_gate.unseal();
        result
    }

    /// V4-03：自动副本采用与完整包相同的目录包流程，默认携带档库、库内对象及必要的
    /// 库外受管资源；原片与环境依赖保留为引用。只有回读校验并发布的副本才参与轮换。
    fn auto_backup_bundle_locked(
        &self,
        workspace: &Path,
    ) -> Result<Option<backup::rotation::RotationEntry>, ServiceError> {
        use backup::bundle::{collect, package};
        let data_root = workspace.parent().unwrap_or(workspace);
        let now = backup::flow::now_secs();
        if backup::rotation::has_backup_for_day(data_root, now).map_err(ServiceError::Backup)? {
            return Ok(None);
        }
        let dir = backup::rotation::auto_backup_dir(data_root);
        std::fs::create_dir_all(&dir)
            .map_err(|_| ServiceError::Backup(backup::BackupError::Io("auto_dir")))?;
        let dest = dir.join(format!("auto-{now}"));
        if dest.exists() {
            return Ok(backup::rotation::list(data_root)
                .map_err(ServiceError::Backup)?
                .into_iter()
                .find(|entry| entry.path == dest.to_string_lossy()));
        }
        let (stage, inventory) = self.bundle_inventory_staged()?;
        let plan = collect::plan(
            &inventory.manifest,
            data_root,
            collect::CollectOptions {
                include_originals: false,
            },
        )?;
        let published = package::publish(
            &dest,
            &workspace.join(backup::stage::STAGE_DIR),
            &inventory,
            &plan,
            None,
            package::PublishOptions { created_at: now },
        )?;
        drop(stage);
        backup::rotation::rotate(&dir).map_err(ServiceError::Backup)?;
        let size_bytes = published
            .manifest
            .payload
            .iter()
            .map(|p| p.bytes)
            .sum::<u64>()
            .saturating_add(published.manifest.snapshot_bytes);
        Ok(Some(backup::rotation::RotationEntry {
            file_name: published
                .path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default(),
            created_at: now,
            db_version: published.manifest.db_version,
            size_bytes,
            kind: "bundle".to_string(),
            path: published.path.to_string_lossy().to_string(),
        }))
    }

    /// 取消候选：使当前票失效并清理私有暂存。
    pub fn backup_cancel(&self) {
        if let Ok(mut slot) = self.backup_ticket.lock()
            && let Some(old) = slot.take()
        {
            let _ = std::fs::remove_file(&old.staged_snapshot);
        }
    }

    /// 确认整库恢复：消费已验票 → 封门排空 → 停 writer → 同一锁 guard 下 checkpoint／关连接／
    /// 可回退切换。成功后必须重启应用；旧票与新写入都被拒绝。
    ///
    /// # Errors
    ///
    /// 票失效、门位未落定、持有者未退场、I/O 无法裁决或切换失败。
    pub fn backup_restore(
        &self,
        ticket_id: &str,
        digest: &str,
        workspace_dir: &Path,
    ) -> Result<(), ServiceError> {
        let ticket = {
            let slot = self
                .backup_ticket
                .lock()
                .map_err(|_| ServiceError::Fault("backup.ticket"))?;
            backup::flow::consume(slot.as_ref(), ticket_id, digest).map_err(ServiceError::Backup)?
        };
        self.maintenance_quiesce()?;
        let result = self.backup_restore_locked(workspace_dir, &ticket);
        match &result {
            Ok(()) => {
                // 成功后票已消费；暂存仍保留给切换的留存件使用，不在这里删除。
                if let Ok(mut slot) = self.backup_ticket.lock() {
                    *slot = None;
                }
            }
            Err(_) => self.backup_gate.unseal(),
        }
        result
    }

    fn backup_restore_locked(
        &self,
        workspace: &Path,
        ticket: &backup::flow::RestoreTicket,
    ) -> Result<(), ServiceError> {
        self.backup_restore_locked_with_op(workspace, ticket, None, None)
    }

    /// V3-27：与 `backup_restore_locked` 相同，可让完整备份恢复把切库记录绑定到同一次操作 ID。
    /// V4-02：完整恢复在 checkpoint／关连接后复验预检时绑定的当前库已保存位置。
    fn backup_restore_locked_with_op(
        &self,
        workspace: &Path,
        ticket: &backup::flow::RestoreTicket,
        op_id: Option<&str>,
        expected_state: Option<&backup::bundle::restore::CurrentLibraryState>,
    ) -> Result<(), ServiceError> {
        // V4-02：封门排空后先复验预检绑定的已保存位置；不一致时保留已接存档与工作线程，
        // 让用户重新预检后再次确认（不必重启）。
        if let Some(expected) = &expected_state {
            let actual = backup::bundle::restore::library_state(
                &workspace.join(crate::archive::DB_FILE_NAME),
            );
            if !expected.matches(&actual) {
                return Err(ServiceError::Backup(backup::BackupError::Stale(
                    "impact_changed",
                )));
            }
        }
        // 停写入线程；worker.join 把已排队且能写的最后一版写完。
        self.queue.request_stop();
        let worker = lock(&self.writer)?.take();
        if let Some(worker) = worker {
            worker.join();
        }
        // 释放 LUT 库持有的 Arc<Archive>，使下面能独占 Archive。
        *lock(&self.lut)? = None;
        self.bump_archive_epoch();
        let archive = lock(&self.archive)?.take();

        let op_id = op_id.map_or_else(|| backup::flow::new_id("res-"), str::to_string);
        let mut position_stale = false;
        // R1：回退副本必须在 checkpoint／关库**之后**再取摘要并复制，否则最后一笔仍在
        // WAL 的保存不会进回退件。`switch_locked` 的闭包正好在 checkpoint 完成后运行，
        // 因此把准备（取旧库摘要＋复制回退件＋写准备记录）与安装都放进同一持锁闭包。
        let mut execute =
            |db: &Path| -> Result<backup::switch::SwitchPlan, crate::archive::ArchiveError> {
                if let Some(expected) = &expected_state {
                    let actual = backup::bundle::restore::library_state(db);
                    if !expected.matches(&actual) {
                        position_stale = true;
                        return Err(crate::archive::ArchiveError::Write("impact_stale"));
                    }
                }
                let had_original = db.exists();
                let original_sha = if had_original {
                    Some(
                        backup::file_sha256(db)
                            .map_err(|_| crate::archive::ArchiveError::Write("original_sha"))?,
                    )
                } else {
                    None
                };
                let plan = backup::switch::SwitchPlan {
                    op_id: op_id.clone(),
                    workspace_dir: workspace.to_path_buf(),
                    staged_snapshot: ticket.staged_snapshot.clone(),
                    candidate_sha: ticket.digest.clone(),
                    had_original,
                    original_sha,
                    checkpoint_verified: true,
                };
                backup::switch::prepare(&plan)
                    .map_err(|_| crate::archive::ArchiveError::Write("switch_prepare"))?;
                match backup::switch::install(&plan, &backup::switch::SwitchHooks::default())
                    .map_err(|_| crate::archive::ArchiveError::Write("switch_install"))?
                {
                    backup::switch::SwitchOutcome::Committed => Ok(plan),
                    backup::switch::SwitchOutcome::PendingDecision
                    | backup::switch::SwitchOutcome::RolledBack => {
                        Err(crate::archive::ArchiveError::Write("switch_pending"))
                    }
                }
            };

        let switched = if let Some(archive) = archive {
            // 已接档：用同一 WorkspaceLock guard 连续覆盖 checkpoint／关连接／准备／安装。
            let arc = Arc::try_unwrap(archive).map_err(|_| {
                ServiceError::Backup(backup::BackupError::Unsettled("archive_holder"))
            })?;
            arc.switch_locked(execute)
        } else {
            // 空白态：没有已接的存档，独立取得同一把进程锁后再切换；不放宽文件事务。
            let _guard = crate::archive::WorkspaceLock::acquire(workspace).map_err(|_| {
                ServiceError::Backup(backup::BackupError::Unsettled("workspace_lock"))
            })?;
            execute(&workspace.join(crate::archive::DB_FILE_NAME))
        };
        let plan = match switched {
            Ok(plan) => plan,
            Err(error) => {
                if position_stale {
                    return Err(ServiceError::Backup(backup::BackupError::Stale(
                        "impact_changed",
                    )));
                }
                return Err(ServiceError::Archive(error));
            }
        };
        backup::switch::finish(&plan).map_err(ServiceError::Backup)?;
        // 终态记录在启动裁决时被确认后才归档（R2）；这里不删，重启需据此识别交接。
        Ok(())
    }

    /// V3-02/R3 启动升级（兼容入口）：在接库前保留升级前副本、私有副本迁移并校验，
    /// 经可回退切库安装。返回 `true` 表示本次执行了一次升级安装。
    /// 正式启动走 [`Self::boot_and_attach`]，在同一把工作区锁内完成裁决、升级与接库。
    ///
    /// # Errors
    ///
    /// 版本不可解释、保留副本或迁移校验失败、切换不可裁决时返回错误并保留原库。
    pub fn upgrade_on_boot(
        &self,
        data_root: &Path,
        workspace_dir: &Path,
    ) -> Result<bool, ServiceError> {
        let _guard = crate::archive::WorkspaceLock::acquire(workspace_dir)
            .map_err(|_| ServiceError::Backup(backup::BackupError::Unsettled("upgrade_lock")))?;
        Self::upgrade_in_workspace(data_root, workspace_dir)
    }

    /// 在已持有工作区独占锁时执行升级（启动入口与兼容入口共用）。
    fn upgrade_in_workspace(data_root: &Path, workspace_dir: &Path) -> Result<bool, ServiceError> {
        let db_path = workspace_dir.join(crate::archive::DB_FILE_NAME);
        let Some(from_version) =
            backup::upgrade::needs_upgrade(&db_path).map_err(ServiceError::Backup)?
        else {
            return Ok(false);
        };
        let pre = backup::upgrade::preserve_pre_upgrade(&db_path, data_root, from_version)
            .map_err(ServiceError::Backup)?;
        let work_dir = workspace_dir.join("upgrade-work");
        let candidate = backup::upgrade::prepare_candidate(&pre, &work_dir, from_version)
            .map_err(ServiceError::Backup)?;
        let original_sha = backup::file_sha256(&db_path).map_err(ServiceError::Backup)?;
        let op_id = backup::flow::new_id("upg-");
        let plan = backup::switch::SwitchPlan {
            op_id: op_id.clone(),
            workspace_dir: workspace_dir.to_path_buf(),
            staged_snapshot: candidate.staged_snapshot.clone(),
            candidate_sha: candidate.final_sha.clone(),
            had_original: true,
            original_sha: Some(original_sha),
            checkpoint_verified: true,
        };
        backup::switch::prepare(&plan).map_err(ServiceError::Backup)?;
        match backup::switch::install(&plan, &backup::switch::SwitchHooks::default())
            .map_err(ServiceError::Backup)?
        {
            backup::switch::SwitchOutcome::Committed => {}
            backup::switch::SwitchOutcome::PendingDecision
            | backup::switch::SwitchOutcome::RolledBack => {
                return Err(ServiceError::Backup(backup::BackupError::Undecidable(
                    "upgrade_switch",
                )));
            }
        }
        backup::switch::finish(&plan).map_err(ServiceError::Backup)?;
        backup::switch::archive_settled(workspace_dir, &op_id).map_err(ServiceError::Backup)?;
        let _ = std::fs::remove_dir_all(&work_dir);
        Ok(true)
    }

    /// 兼容入口：在持锁下裁决恢复与归属记录；正式启动走 [`Self::boot_and_attach`]。
    /// 返回 `true` 表示完成了一次恢复的交接（档库位可写）。
    ///
    /// # Errors
    ///
    /// 记录不可裁决、无法核对摘要或切换失败。
    pub fn resolve_restore_on_boot(&self, workspace_dir: &Path) -> Result<bool, ServiceError> {
        let _guard = crate::archive::WorkspaceLock::acquire(workspace_dir)
            .map_err(|_| ServiceError::Backup(backup::BackupError::Unsettled("workspace_lock")))?;
        match backup::bundle::restore::adjudicate_boot(workspace_dir) {
            Ok(outcome) => {
                self.set_boot_block(None);
                Ok(outcome.recovered)
            }
            Err(block) => {
                let code = block.code;
                self.set_boot_block(Some(block));
                Err(ServiceError::Backup(backup::BackupError::Undecidable(code)))
            }
        }
    }

    #[must_use]
    pub fn cache_stats(&self) -> CacheStats {
        self.cache
            .lock()
            .map_or(CacheStats::default(), |c| c.stats())
    }

    /// C31/T09：准确目标块缓存的命中/驱逐/驻留统计（C32 工作集诊断）。
    #[must_use]
    pub fn block_cache_stats(&self) -> BlockCacheStats {
        self.block_cache
            .lock()
            .map_or(BlockCacheStats::default(), |c| c.stats())
    }

    #[must_use]
    pub fn budget_snapshot(&self) -> BudgetSnapshot {
        self.budget.snapshot()
    }

    /// V4-19 任务11 · 整幅场景缓冲的分配前租约（PreviewFrame 分项）。
    ///
    /// # Errors
    /// 预算不足或超上限时返回稳定错误（不可重试的排除项按预算分类返回）。
    pub fn budget_lease_for_layout_scene(&self, bytes: u64) -> Result<BudgetLease, ServiceError> {
        self.budget.try_acquire(BudgetKind::PreviewFrame, bytes)
    }

    /// C31/T09 · C32 接续入口：把分项账本、两级缓存与阶段检查点汇成一份只读快照。
    ///
    /// 不改上限、不新增状态、不调度跨任务配额；C32 在同一账本上据此决定准入。
    #[must_use]
    pub fn execution_budget(&self) -> ExecutionBudgetView {
        ExecutionBudgetView {
            budget: self.budget.snapshot(),
            work_cache: self.cache_stats(),
            tile_cache: self.block_cache_stats(),
            stages: self.trace_summary(),
        }
    }

    /// 5.6：故意驱逐一个缓存键并重算，像素必须相同（V16）。
    pub fn evict_work_cache(&self, key: &str) -> bool {
        self.cache.lock().is_ok_and(|mut c| c.evict(key))
    }

    /// A completed multi-image delivery no longer needs offscreen developed
    /// images. Release its cache owners, then offer unused allocator pages to
    /// the OS. Never run this under the batch/workspace lock or during encoding.
    fn reclaim_delivery_residency(&self) {
        let current = self.committed().map(|snap| snap.develop_key());
        if let Ok(mut cache) = self.cache.lock() {
            cache.retain_current(current.as_deref());
        }
        #[cfg(target_os = "macos")]
        {
            #[allow(unsafe_code)]
            unsafe extern "C" {
                fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
            }
            // SAFETY: documented Darwin SDK ABI: NULL examines registered
            // zones, and a goal of 0 advises reclamation of unused pages only.
            // Nothing here revokes a live allocation or changes the Work cap.
            #[allow(unsafe_code)]
            let released = unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
            if self.observe.enabled() {
                self.trace.emit(
                    "delivery.residency_release",
                    TraceContext::source("delivery"),
                    0,
                    &format!("heap_advised_bytes={released}"),
                );
            }
        }
    }

    /// 5.6：切换源解释版本，用于验证快照身份与缓存随之失效。
    #[must_use]
    pub fn apply_version_override(&self) -> Option<String> {
        let version = self.faults.version_override?;
        let mut state = self.state.lock().ok()?;
        let snapshot = state.committed.as_mut()?;
        snapshot.versions.source_interpretation = version.to_string();
        let id = snapshot.imaging_id();
        drop(state);
        if let Ok(mut cache) = self.cache.lock() {
            cache.clear();
        }
        Some(id)
    }

    /// 当前会话已核验的规范路径＋摘要，供正式命令对照调用方冻结的凭据。
    pub fn current_binding(&self) -> Option<SourceBinding> {
        lock(&self.state)
            .ok()
            .and_then(|state| state.binding.clone())
    }
}

/// 离页结论。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaveStatus {
    /// 可以直接离开：没有用户编辑，或最新确认修订已成功落库。
    Free,
    /// 这一版仍在写：等待中，调用方应留在当前页。
    Waiting { revision: u64 },
    /// 这一版写失败：留在当前页，允许重试、取消离页或明确放弃。
    Blocked { revision: u64, code: &'static str },
    /// 没有会话。
    NoSession,
}

/// 冻结的一件成片输入。单张与批次共用同一个执行器，不许两套算法。
#[derive(Debug, Clone)]
pub struct FrozenExport {
    pub snapshot: ImagingSnapshot,
    /// 票内已绑定的外部输入；执行时只读这里，不回读候选位置。
    pub inputs: Vec<Arc<BoundInput>>,
    /// 票内已核验的 LUT 持有者；执行与重试不查本机索引。
    pub local_lut: Vec<lumicraft_core::VerifiedLut>,
    /// C14：票内已核验的确认人物覆盖与驻留租约。
    pub person: Option<person::PersonAttachment>,
    /// C15：票内已核验的确认皮肤精修与驻留租约。
    pub skin: Option<crate::archive::SkinAttachment>,
    /// C16：票内已核验的确认形变；重取只消费这里的附件。
    pub warp: Option<crate::warp::WarpAttachment>,
    /// C17：票内已核验的确认美妆；重取从原槽重新核验。
    pub makeup: Option<crate::archive::MakeupAttachment>,
    /// C18：票内已核验的主体／天空覆盖；执行只认票内附件，不回查档库。
    pub auto: Option<auto_mask::AutoAttachment>,
    /// C19：票内已冻结的合成栈、主体裁切与素材及租约；执行不回查档库／活态定位。
    pub composition: Option<compositing::CompositionAttachment>,
    /// C21：票内已冻结的确认深度附件；执行与重取只认票内附件，不回查档库。
    pub lens: Option<lens::LensAttachment>,
    /// V3-21：票内已冻结的自动景深 v2 深度附件；执行只认票内附件。
    pub photo_blur_depth: Option<lens::PhotoBlurDepthAttachment>,
    /// V3-22/FIX10：票内已冻结的图层树执行绑定及素材持有租约；执行/续跑只认票内绑定，不回查活态方案。
    pub layer_tree: Option<layer_tree::FrozenLayerTree>,
    pub source: SourceRef,
    pub path: PathBuf,
    pub plan_id: String,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub target: PathBuf,
    /// V3-10：接纳时冻结的隐私白名单；执行时按它注入最小 EXIF。
    pub privacy: export_privacy::PrivacySpec,
    pub(crate) output: Option<Arc<export_finish::FrozenOutput>>,
    pub(crate) dimensions: Option<(u32, u32)>,
    pub(crate) journal_key: Option<String>,
    /// V4-02：迁移授权出片策略；普通票为 None。
    pub migration_guard: Option<batch_export::MigrationPublishGuard>,
}

/// 准备失败项的票占位源与快照：只满足类型约束，永不被派工。
#[doc(hidden)]
#[must_use]
pub fn placeholder_export_source() -> SourceRef {
    SourceRef {
        identity: lumicraft_io::ReadOnlyInput::from_bytes(vec![0u8; 32]).identity(),
        container: lumicraft_io::Container::Png,
        byte_len: 0,
        stored_size: (1, 1),
        effective_size: (1, 1),
        orientation: lumicraft_io::OrientationState::Missing,
        orientation_applied_by: lumicraft_io::AppliedBy::IoNormalize,
        color: lumicraft_io::ColorLabel::AssumedSrgb,
        raw: None,
        versions: lumicraft_core::ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.to_string(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "1".into(),
        },
        input_profile: None,
        hdr: None,
    }
}

#[doc(hidden)]
#[must_use]
pub fn placeholder_export_snapshot() -> ImagingSnapshot {
    lumicraft_io::snapshot_with_document(&placeholder_export_source(), &EditDocument::baseline(), 0)
}

/// 导出结果。只带稳定标识与路径，不带像素缓冲——全尺寸成片不走 IPC。
#[derive(Debug, Clone, PartialEq)]
pub struct ExportResult {
    pub task_id: u64,
    pub plan_id: String,
    pub source_label: String,
    pub published: PathBuf,
    pub bytes: u64,
    pub terminal: TerminalState,
    /// V4-03：成片已物理写出，但发布回执未落盘，需只读核对后补记。
    pub receipt_pending: bool,
}

/// V4-15/11：为从当前界面新建的票据标记修正解释（引擎 0.35.0）。
///
/// 旧冻结票与旧队列行保留当初保存的旧引擎标签，继续按接纳时的执行解释出片，
/// 无需转换；新票据即使来自历史版本（v1 段）也按所见解释执行。
pub(crate) fn stamp_blur_interpretation(snapshot: &mut lumicraft_core::ImagingSnapshot) {
    if snapshot.versions.engine != lumicraft_core::LOCAL_REPAIR_ENGINE_VERSION {
        snapshot.versions.engine = lumicraft_core::PHOTO_BLUR_V2_ENGINE_VERSION.to_string();
    }
}

/// 换图前排空在途写入的等待上限。
const REOPEN_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// 离页等待落定的上限。超时不等于失败，只是还没落定，UI 因此留在当前页。
const LEAVE_WAIT_TIMEOUT: Duration = Duration::from_secs(3);

/// V4-17/13：旁路指定人物条目的一个参数 key（只改送显投影）。
fn bypass_portrait_scalar(entry: &mut lumicraft_core::PortraitEntry, key: &str) {
    match key {
        "texture.smooth" => entry.texture.smooth = 0.0,
        "tone.even" => entry.tone.even = 0.0,
        "tone.reduce_red" => entry.tone.reduce_red = 0.0,
        "tone.cool_warm" => entry.tone.cool_warm = 0.0,
        "tone.neck" => entry.tone.neck = 0.0,
        "light.under_eye" => entry.light.under_eye = 0.0,
        "light.shine" => entry.light.shine = 0.0,
        "light.fine_light" => entry.light.fine_light = 0.0,
        _ => {
            if let Some(features) = entry.features.as_mut() {
                bypass_feature_scalar(features, key);
            }
        }
    }
}

fn bypass_feature_scalar(features: &mut lumicraft_core::PortraitFeatures, key: &str) {
    let parts: Vec<&str> = key.split('.').collect();
    match parts.as_slice() {
        ["facial", side, field] if *side == "left_eye" || *side == "right_eye" => {
            let item = if *side == "left_eye" {
                features.facial.left_eye.as_mut()
            } else {
                features.facial.right_eye.as_mut()
            };
            if let Some(item) = item {
                match *field {
                    "whiten" => item.params.whiten = 0.0,
                    "reduce_cast" => item.params.reduce_cast = 0.0,
                    "iris_detail" => item.params.iris_detail = 0.0,
                    "sparkle" => item.params.sparkle = 0.0,
                    _ => {}
                }
            }
        }
        ["facial", "lips", field] => {
            if let Some(item) = features.facial.lips.as_mut() {
                match *field {
                    "hue" => item.params.hue = 0.0,
                    "saturation" => item.params.saturation = 0.0,
                    "wrinkle" => item.params.wrinkle = 0.0,
                    _ => {}
                }
            }
        }
        ["facial", "teeth", field] => {
            if let Some(item) = features.facial.teeth.as_mut() {
                match *field {
                    "reduce_cast" => item.params.reduce_cast = 0.0,
                    "whiten" => item.params.whiten = 0.0,
                    _ => {}
                }
            }
        }
        ["hair", field] => {
            if let Some(item) = features.hair.hair.as_mut() {
                match *field {
                    "tint" => item.params.tint = 0.0,
                    "gloss" => item.params.gloss = 0.0,
                    _ => {}
                }
            }
        }
        ["cosmetic", part, field] => {
            let item = match *part {
                "brow" => features.cosmetic.brow.as_mut(),
                "eyeshadow" => features.cosmetic.eyeshadow.as_mut(),
                "blush" => features.cosmetic.blush.as_mut(),
                "lipstick" => features.cosmetic.lipstick.as_mut(),
                _ => None,
            };
            if let Some(item) = item {
                match *field {
                    "opacity" => item.params.opacity = 0.0,
                    "color" => item.params.color = [1.0, 1.0, 1.0],
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

/// V4-17/13：当前人物对照投影：旁路该人精修、关联祛瑕与逐人形变。
fn bypass_portrait_person(doc: &mut EditDocument, target: &str) {
    let portrait_index = doc.portrait.as_ref().and_then(|segment| {
        segment
            .entries
            .iter()
            .position(|entry| entry.entry_id == target)
    });
    let person_object_id = portrait_index
        .and_then(|index| {
            doc.portrait
                .as_ref()
                .map(|segment| segment.entries[index].person_object_id.clone())
        })
        .or_else(|| {
            doc.refine.as_ref().and_then(|segment| {
                segment
                    .shaping
                    .entries
                    .iter()
                    .find(|entry| entry.entry_id == target)
                    .map(|entry| entry.person_object_id.clone())
            })
        });
    let mut blemish_ids: Vec<u32> = Vec::new();
    if let (Some(index), Some(segment)) = (portrait_index, doc.portrait.as_mut()) {
        let entry = &mut segment.entries[index];
        entry.enabled = false;
        entry.features = None;
        blemish_ids.extend(entry.blemish_repair_ids.iter().copied());
    }
    if !blemish_ids.is_empty() {
        if let Some(sampled) = doc.sampled_repairs.as_mut() {
            sampled
                .items
                .retain(|item| !blemish_ids.contains(&item.id()));
        }
        doc.repair_spots
            .retain(|spot| !blemish_ids.contains(&spot.id));
    }
    if let Some(person) = person_object_id
        && let Some(refine) = doc.refine.as_mut()
    {
        for entry in &mut refine.shaping.entries {
            if entry.person_object_id == person {
                entry.enabled = false;
            }
        }
    }
}

/// 观察配方对应的文档投影。只读，不写回账本。
#[allow(
    clippy::too_many_lines,
    reason = "逐观察模式旁路对应段，集中列出避免遗漏"
)]
fn observed_document(candidate: &EditDocument, observation: &Observation) -> EditDocument {
    match observation {
        Observation::After => candidate.clone(),
        Observation::RefineLiquifyBefore | Observation::RefineShapingBefore => {
            let mut observed = candidate.clone();
            if let Some(segment) = observed.refine.as_mut() {
                if *observation == Observation::RefineLiquifyBefore {
                    segment.liquify.enabled = false;
                } else {
                    segment.shaping.enabled = false;
                }
            }
            observed
        }
        Observation::Before => EditDocument {
            creative_style: None,
            photo_blur: None,
            // V3-07：同构图对照保留扩展段（设计 §3「保留同构图的原图分割对照」）；
            // 只清掉全局/局部/曲线/颜色混合，构图角、裁框与扩展段保持不变。
            frame_extras: candidate.frame_extras.clone(),
            light_color: None,
            crop: candidate.crop,
            framing: candidate.framing,
            ..EditDocument::baseline()
        },
        Observation::CropTool => EditDocument {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            // V3-07：裁剪工具视图要看叠加变换后的画面与框外内容，保留扩展段、只去裁框。
            crop: None,
            ..candidate.clone()
        },
        Observation::EdgeTool => EditDocument {
            creative_style: None,
            photo_blur: None,
            layer_composition: None,
            generative: None,
            // FIX08/R03：修边工具帧保留全局/局部/调色与裁剪几何，但不叠合成层变换；
            // 画面回到未变换的 O 网格，笔迹据此落在正确 S 坐标。只读投影，不写回账本。
            // V3-07：构图扩展段属于照片几何本身，保留以便笔迹落点对准变换后的内容。
            composition: None,
            ..candidate.clone()
        },
        // V4-15 · 景深/动态模糊单项对照：只旁路所选子效果，保留另一项与其他编辑。
        Observation::BlurDepthBefore | Observation::BlurMotionBefore => {
            let mut observed = candidate.clone();
            if let Some(segment) = observed.photo_blur.as_mut() {
                match observation {
                    Observation::BlurDepthBefore => {
                        if let Some(depth) = segment.depth.as_mut() {
                            depth.enabled = false;
                        }
                    }
                    Observation::BlurMotionBefore => {
                        if let Some(motion) = segment.motion.as_mut() {
                            motion.enabled = false;
                        }
                    }
                    _ => {}
                }
            }
            observed
        }
        // V3-15 补齐 · 人像单项/整人前后对照：只改送显文档，不改档库、不进历史。
        // 用组开关旁路对应效果，参数值原样保留；其余人物、其他组与全局编辑照常。
        Observation::PortraitTextureBefore
        | Observation::PortraitToneBefore
        | Observation::PortraitLightBefore
        | Observation::PortraitAllBefore => {
            let mut observed = candidate.clone();
            if let Some(segment) = observed.portrait.as_mut() {
                for entry in &mut segment.entries {
                    match &observation {
                        Observation::PortraitTextureBefore => entry.texture_enabled = false,
                        Observation::PortraitToneBefore => entry.tone_enabled = false,
                        Observation::PortraitLightBefore => entry.light_enabled = false,
                        Observation::PortraitAllBefore => entry.enabled = false,
                        _ => unreachable!(),
                    }
                }
            }
            observed
        }
        // V3-16 · 五官/头发/妆容三组对照：只旁路 features 段对应组，保留 V3-15 精修、
        // 其余组与其他效果。组开关关保留参数，不写档库、不进历史。
        Observation::FeatureFacialBefore
        | Observation::FeatureHairBefore
        | Observation::FeatureCosmeticBefore
        | Observation::FeatureAllBefore
        | Observation::FeatureFacialBeforeId(_)
        | Observation::FeatureHairBeforeId(_)
        | Observation::FeatureCosmeticBeforeId(_)
        | Observation::FeatureAllBeforeId(_) => {
            let mut observed = candidate.clone();
            // 逐人物形式只作用于指定稳定条目；另一人的同名效果保持可见（R3）。
            let target_id = match &observation {
                Observation::FeatureFacialBeforeId(id)
                | Observation::FeatureHairBeforeId(id)
                | Observation::FeatureCosmeticBeforeId(id)
                | Observation::FeatureAllBeforeId(id) => Some(id.as_str()),
                _ => None,
            };
            if let Some(segment) = observed.portrait.as_mut() {
                for entry in &mut segment.entries {
                    if target_id.is_some_and(|id| entry.entry_id != id) {
                        continue;
                    }
                    let Some(features) = entry.features.as_mut() else {
                        continue;
                    };
                    match &observation {
                        Observation::FeatureFacialBefore
                        | Observation::FeatureFacialBeforeId(_) => features.facial_enabled = false,
                        Observation::FeatureHairBefore | Observation::FeatureHairBeforeId(_) => {
                            features.hair_enabled = false;
                        }
                        Observation::FeatureCosmeticBefore
                        | Observation::FeatureCosmeticBeforeId(_) => {
                            features.cosmetic_enabled = false;
                        }
                        Observation::FeatureAllBefore | Observation::FeatureAllBeforeId(_) => {
                            features.facial_enabled = false;
                            features.hair_enabled = false;
                            features.cosmetic_enabled = false;
                        }
                        _ => unreachable!(),
                    }
                }
            }
            observed
        }
        // V4-17/13 · 精确单项字段对照：只旁路指定人物条目的一个参数 key。
        Observation::PortraitFieldBefore { entry_id, key } => {
            let mut observed = candidate.clone();
            if let Some(entry) = observed
                .portrait
                .as_mut()
                .and_then(|segment| segment.find_mut(entry_id))
            {
                bypass_portrait_scalar(entry, key);
            }
            observed
        }
        // V4-17/13 · 当前人物对照：旁路该人精修、关联祛瑕与逐人形变；
        // 保留另一人、全局调整与独立液化。
        Observation::PortraitPersonBefore { entry_id } => {
            let mut observed = candidate.clone();
            bypass_portrait_person(&mut observed, entry_id);
            observed
        }
        // V4-17/13 · 单处修复对照：按修复项 ID 旁路普通修复或本人祛瑕。
        Observation::RepairBefore { repair_id } => {
            let mut observed = candidate.clone();
            if let Some(sampled) = observed.sampled_repairs.as_mut() {
                sampled.items.retain(|item| item.id() != *repair_id);
            }
            observed.repair_spots.retain(|spot| spot.id != *repair_id);
            observed
        }
        // V4-17/13 · 部位对照：只旁路指定形变条目里的单个部位。
        Observation::ShapingPartBefore { entry_id, part_id } => {
            let mut observed = candidate.clone();
            if let Some(segment) = observed.refine.as_mut() {
                let mut index = segment
                    .shaping
                    .entries
                    .iter()
                    .position(|entry| entry.entry_id == *entry_id);
                if index.is_none() {
                    let person = observed
                        .portrait
                        .as_ref()
                        .and_then(|portrait| portrait.find(entry_id))
                        .map(|entry| entry.person_object_id.clone());
                    if let Some(person) = person {
                        index = segment
                            .shaping
                            .entries
                            .iter()
                            .position(|entry| entry.person_object_id == person);
                    }
                }
                if let Some(index) = index {
                    for part in &mut segment.shaping.entries[index].parts {
                        if part.part_id == *part_id {
                            part.enabled = false;
                        }
                    }
                }
            }
            observed
        }
    }
}

#[cfg(test)]
mod feature_observe_tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_core::{
        CosmeticParams, EyeParams, FeatureItem, HairParams, PortraitEntry, PortraitFeatures,
        PortraitSegment,
    };

    fn person(entry_id: &str) -> PortraitEntry {
        let mut entry = PortraitEntry::new(entry_id.to_string(), format!("p-{entry_id}"));
        // 三组都生效：五官（左眼）+ 头发 + 妆容（唇妆）。
        let mut features = PortraitFeatures::default();
        features.facial.left_eye = Some(FeatureItem {
            item_id: format!("{entry_id}-eye"),
            enabled: true,
            range_object_id: Some(format!("{entry_id}-eye-range")),
            protection_object_id: None,
            params: EyeParams {
                whiten: 0.5,
                ..EyeParams::identity()
            },
        });
        features.hair.hair = Some(FeatureItem {
            item_id: format!("{entry_id}-hair"),
            enabled: true,
            range_object_id: Some(format!("{entry_id}-hair-range")),
            protection_object_id: None,
            params: HairParams {
                tint: 0.4,
                ..HairParams::identity()
            },
        });
        features.cosmetic.lipstick = Some(FeatureItem {
            item_id: format!("{entry_id}-lip"),
            enabled: true,
            range_object_id: Some(format!("{entry_id}-lip-range")),
            protection_object_id: None,
            params: CosmeticParams {
                color: [1.2, 0.6, 0.7],
                opacity: 0.6,
            },
        });
        entry.features = Some(features);
        entry
    }

    fn doc() -> EditDocument {
        EditDocument::default().with_portrait(Some(PortraitSegment {
            version: 1,
            entries: vec![person("alice"), person("bob")],
        }))
    }

    fn groups(e: &PortraitEntry) -> (bool, bool, bool) {
        let f = e.features.as_ref().unwrap();
        (f.facial_enabled, f.hair_enabled, f.cosmetic_enabled)
    }

    #[test]
    fn feature_compare_bypasses_only_target_person() {
        let observed =
            observed_document(&doc(), &Observation::FeatureFacialBeforeId("alice".into()));
        let seg = observed.portrait.as_ref().unwrap();
        let alice = seg.find("alice").unwrap();
        let bob = seg.find("bob").unwrap();
        assert_eq!(
            groups(alice),
            (false, true, true),
            "目标人物的五官组被旁路，其他组保留"
        );
        assert_eq!(groups(bob), (true, true, true), "另一人的同名效果保留");
    }

    #[test]
    fn feature_compare_all_bypasses_all_three_groups_of_target() {
        let observed = observed_document(&doc(), &Observation::FeatureAllBeforeId("bob".into()));
        let seg = observed.portrait.as_ref().unwrap();
        assert_eq!(groups(seg.find("bob").unwrap()), (false, false, false));
        assert_eq!(groups(seg.find("alice").unwrap()), (true, true, true));
    }

    #[test]
    fn feature_compare_does_not_touch_v315_skin_groups() {
        let observed =
            observed_document(&doc(), &Observation::FeatureFacialBeforeId("alice".into()));
        let alice = observed.portrait.as_ref().unwrap().find("alice").unwrap();
        assert!(
            alice.texture_enabled && alice.tone_enabled && alice.light_enabled,
            "V3-15 三组不受 V3-16 对照影响"
        );
    }

    #[test]
    fn feature_before_constructs_id_variant_and_roundtrips_label() {
        let obs = Observation::feature_before("hair", "alice");
        assert_eq!(obs, Observation::FeatureHairBeforeId("alice".to_string()));
        assert_eq!(obs.as_str(), "features:hair");
    }

    #[test]
    fn global_feature_compare_still_bypasses_everyone() {
        let observed = observed_document(&doc(), &Observation::FeatureCosmeticBefore);
        let seg = observed.portrait.as_ref().unwrap();
        assert_eq!(groups(seg.find("alice").unwrap()), (true, true, false));
        assert_eq!(groups(seg.find("bob").unwrap()), (true, true, false));
    }
}

fn session_label(source: &SourceRef) -> String {
    source.log_label()
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("state_lock"))
}

/// C32：从租约来源取一份 Work 租约。有任务预留时从预留拆借（不重复计费），
/// 否则直接从账本申请。让正式入口与既有路径共用同一段分配逻辑。
fn acquire_work(
    budget: &ResourceBudget,
    lease: Option<&mut LeaseSource<'_>>,
    bytes: u64,
) -> Result<BudgetLease, ServiceError> {
    match lease {
        Some(source) => source.acquire(BudgetKind::Work, bytes),
        None => budget.try_acquire(BudgetKind::Work, bytes),
    }
}

/// C23 D4 · Q-009 申请点取证：把一次 Work 拒绝记成**受控** trace 详情。
/// 只写稳定站点名与计数／字节，不含路径、文件名、像素或 EXIF。
fn work_reject_detail(site: &'static str, bytes: u64, used: u64, limit: u64, code: &str) -> String {
    format!("site={site} req={bytes} used={used} limit={limit} code={code}")
}

/// 两个路径是否指向同一个文件。先比规范路径（挡符号链接别名），
/// 再比设备号＋inode（挡硬链接别名）；任一方不存在即视为不同文件。
#[must_use]
fn same_file(a: &Path, b: &Path) -> bool {
    let (Ok(ca), Ok(cb)) = (a.canonicalize(), b.canonicalize()) else {
        return false;
    };
    ca == cb || same_inode(&ca, &cb)
}

#[cfg(unix)]
fn same_inode(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let (Ok(ma), Ok(mb)) = (std::fs::metadata(a), std::fs::metadata(b)) else {
        return false;
    };
    ma.dev() == mb.dev() && ma.ino() == mb.ino()
}

#[cfg(not(unix))]
fn same_inode(_a: &Path, _b: &Path) -> bool {
    false
}

/// 从工作图裁出源坐标子区域（行跨距尾部填充不复制）。
fn raw_develop_spec(
    source: &SourceRef,
    plan: &lumicraft_core::RenderPlan,
) -> Option<lumicraft_io::raw::RawDevelopSpec> {
    if source.source_kind() != lumicraft_core::SourceKind::Raw {
        return None;
    }
    if let Some(seg) = plan.snapshot.raw_develop.as_ref() {
        return Some(lumicraft_io::raw::RawDevelopSpec::from_effective(
            &seg.effective(),
        ));
    }
    // V4-12：未手动调整的基线也显式传入本片初值，避免缓存的解码滤镜沿用上一组旋钮
    //（例如把高光恢复从关切回基线时残留）。与解码器刚建好时的系统初值一致。
    let caps = source.raw.as_ref()?.develop_caps;
    Some(lumicraft_io::raw::RawDevelopSpec {
        highlight_recovery: caps.highlight_recovery_default,
        luminance_denoise: caps.luminance_denoise_default,
        color_denoise: caps.color_denoise_default,
        sharpen: caps.sharpen_default,
        distortion_correction: false,
        vignette: 0,
        defringe: 0,
    })
}

/// 去紫边按右/下邻域品红度判定，ROI 需各扩一格保证核心邻域完整。
fn raw_defringe_active(source: &SourceRef, plan: &lumicraft_core::RenderPlan) -> bool {
    raw_develop_spec(source, plan).is_some_and(|spec| spec.defringe > 0)
}

fn crop_working(
    image: &lumicraft_core::WorkingImage,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> Option<lumicraft_core::WorkingImage> {
    let stride = usize::try_from(u64::from(w) * 4).ok()?;
    let mut data = vec![0f32; stride.checked_mul(usize::try_from(h).ok()?)?];
    let src_stride = image.stride();
    let slice = image.as_slice();
    for row in 0..usize::try_from(h).ok()? {
        let start = (usize::try_from(y).ok()? + row) * src_stride + usize::try_from(x).ok()? * 4;
        let end = start.checked_add(stride)?;
        if end > slice.len() {
            return None;
        }
        data[row * stride..(row + 1) * stride].copy_from_slice(&slice[start..end]);
    }
    lumicraft_core::WorkingImage::from_samples(w, h, stride, data).ok()
}

fn limits_from(config: &BudgetConfig) -> Limits {
    Limits {
        max_source_bytes: config.max_source_bytes,
        max_pixels: config.max_pixels,
        max_dimension: 32_768,
    }
}

/// C28：分析只读入口复用与会话相同的解码上限（不引会话/查档）。
pub(crate) fn culling_limits(config: &BudgetConfig) -> Limits {
    limits_from(config)
}

impl Default for EditorService {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorService {
    /// 当前绑定迁移代次（只读诊断）。
    #[must_use]
    pub fn binding_epoch(&self) -> u64 {
        self.binding_generation.load(Ordering::SeqCst)
    }

    /// 登记一批旧绑定为失效并推进代次；在迁移事务提交后调用。
    pub(crate) fn note_binding_invalidation(&self, relocations: &[crate::archive::Relocation]) {
        if let Ok(mut set) = self.invalidated_bindings.lock() {
            for item in relocations {
                set.insert(item.old_binding.clone());
            }
        }
        self.binding_generation.fetch_add(1, Ordering::SeqCst);
    }

    /// 一个绑定是否已因重连失效；清单装批与入槽前核对。
    #[must_use]
    pub(crate) fn binding_invalidated(&self, binding: &SourceBinding) -> bool {
        self.invalidated_bindings
            .lock()
            .is_ok_and(|set| set.contains(binding))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod v415_blur_observe_tests {
    use super::*;

    fn blur_doc() -> lumicraft_core::EditDocument {
        let mut dof = lumicraft_core::DepthOfFieldItem::manual_initial();
        dof.enabled = true;
        let mut motion = lumicraft_core::MotionBlurItem::initial();
        motion.enabled = true;
        motion.length = 200;
        let seg = lumicraft_core::PhotoBlurSegment {
            version: 2,
            depth: Some(dof),
            motion: Some(motion),
        };
        lumicraft_core::EditDocument::baseline().with_photo_blur(Some(seg))
    }

    #[test]
    fn blur_observation_bypasses_only_selected_effect() {
        let doc = blur_doc();
        let depth_before = observed_document(&doc, &Observation::BlurDepthBefore);
        let blur = depth_before.photo_blur.as_ref().unwrap();
        assert!(!blur.depth.as_ref().unwrap().enabled, "景深对照只旁路景深");
        assert!(blur.motion.as_ref().unwrap().enabled, "保留动态模糊");
        assert_eq!(blur.motion.as_ref().unwrap().length, 200);
        let motion_before = observed_document(&doc, &Observation::BlurMotionBefore);
        let blur = motion_before.photo_blur.as_ref().unwrap();
        assert!(blur.depth.as_ref().unwrap().enabled, "保留景深");
        assert!(!blur.motion.as_ref().unwrap().enabled, "只旁路动态模糊");
        // 观察配方不改原文档
        assert!(
            doc.photo_blur
                .as_ref()
                .unwrap()
                .depth
                .as_ref()
                .unwrap()
                .enabled
        );
        assert!(
            doc.photo_blur
                .as_ref()
                .unwrap()
                .motion
                .as_ref()
                .unwrap()
                .enabled
        );
    }
}
