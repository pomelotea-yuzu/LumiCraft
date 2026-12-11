//! 普通 Rust 服务：会话、预览、导出、缓存与资源调度（C03 任务 5.x）。
//!
//! 这一层**不依赖 Tauri**：桌面壳只把选文件、视口、参数和错误显示接过来，不在这里重算
//! 曝光／方向／颜色。所有方法都接 `&self`，内部状态用短临界区的 mutex 保护，便于 6.x
//! 放到后台线程；渲染不持状态锁，因此一个导出在跑时草稿、视图与取消仍可推进。
//!
//! 边界：core 不含路径与平台对象；io 不依赖 Tauri；Apple FFI 只存在于 io 的 `raw/apple.rs`。

pub mod analysis;
pub mod archive;
pub mod batch_export;
pub mod block_cache;
#[cfg(test)]
mod br03_tests;
pub mod budget;
pub mod cache;
mod compare_flow;
#[doc(hidden)]
pub mod composite_test;
pub mod composition;
pub mod error;
pub mod export;
mod export_exec;
pub mod export_manifest;
#[cfg(test)]
mod export_probe;
pub mod external;
pub mod faults;
#[cfg(test)]
mod fix03_tests;
#[cfg(test)]
mod fix05_tests;
pub mod frame;
/// C32 · 帧传输一次性登记与 ACK/到期原子仲裁。
pub mod frame_ledger;
pub mod gesture;
pub mod ledger;
pub mod lut;
mod lut_trial;
pub mod makeup;
pub mod patch;
pub mod person;
pub mod preset;
pub mod preview;
mod preview_flow;
pub mod save;
/// C32 · 三类任务统一准入与生命周期。
pub mod scheduler;
mod session_flow;
pub mod skin;
pub mod sync;
pub mod trace;
pub mod trial;
mod variant_flow;
pub mod warp;
pub mod warp_analysis;
pub mod workspace;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use lumicraft_core::neighborhood::{SourceStages, source_stage_scratch_bytes};
use lumicraft_core::{BoundInput, ExternalRef, WorkKey};
pub use lumicraft_core::{
    Domain, EditDocument, Extent, FrameGeometry, ImagingSnapshot, ParamKey, ParamSet, ParamValue,
    RenderPlan, RenderTarget, SourceKind, execute, execute_full_band,
    execute_full_band_with_stages, execute_plan, execute_plan_with_stages,
};
use lumicraft_io::{
    Limits, OutcomeJournal, PublishIntent, PublishJournal, PublishSettlement, RawAxes,
    ReadOnlyInput, SourceRef, Staged, TerminalState, UnsettledPublish, VerifiedBytes,
    exposure_plan, inspect, reuse_session, to_srgb8, working_with_axes,
};

/// RGBA 每像素样本数。
const SAMPLES: usize = 4;

use analysis::AnalysisState;
#[cfg(test)]
use analysis::{AnalysisDecision, AnalysisProvider, AnalysisTicket};
use archive::{Archive, Lookup, SourceBinding, TxBarrier};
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
}

use preview::{PreviewGate, PreviewIdentity};
pub use save::{AbandonOutcome, AckOutcome, FailedSave, RetryReject, SaveState};
use save::{SaveQueue, SaveWorker};
pub use scheduler::{Permit as TaskPermit, Priority as TaskPriority, Scheduler, TaskClass, TaskId};
use sync::ActiveSync;

pub use archive::LutQuery;
pub use archive::{
    HeaderStatus, IncompatibleReason, PresetIssue, PresetListEntry, PresetRecord, StoredRecord,
    VariantEntry, VariantHeaderSnapshot, WorkspaceLock,
};
use block_cache::BlockCacheStats;
pub use block_cache::BlockCacheStats as TileCacheStats;
pub use budget::{BudgetSnapshot as ResourceSnapshot, LeaseSource};
pub use cache::CacheStats as WorkCacheStats;
pub use compare_flow::{CompareOpen, CompareViewInfo};
pub use composition::{CompositionWire, CropWire, FramingWire, SizeWire};
pub use error::ServiceError;
pub use error::ServiceError as Error;
pub use export::{CancelOutcome, ExportSpec, ExportStart, OutputFormat};
pub use export::{CancelOutcome as ExportCancel, ExportStart as StartResult};
pub use frame::{
    COMPARE_FRAME_VERSION, CompareFrameMeta, FRAME_VERSION, FrameMeta, FramePacket, decode_compare,
};
pub use gesture::{
    CommitOutcome, EditLedger, EditPatch, FreezeReason, GestureToken, LedgerError,
    MAX_UNDO_HISTORY, RevisionRecord,
};
pub use ledger::{LedgerEvent, LedgerLog, LedgerPhase, OwnerKind as LedgerOwner};
pub use lumicraft_core::{CropRect, GradientEnd, ImageVersions, LinearGradient, ParamScope};
pub use lut::LutImport;
pub use lut_trial::LutTrialAck;
pub use patch::{
    AdjustmentPatch, ApplyOutcome, LutPatch, LutPatchSelection, PATCH_FORMAT_VERSION,
    PATCH_FORMAT_VERSION_V2, PatchError, PatchValue,
};
pub use person::{PersonCandidateWire, PersonConfirmWire, PersonDetectionWire};
pub use preset::PresetThumb;
pub use preview::{
    Observation, PreviewCompletion, PreviewDecision, PreviewEvent, PreviewFrame, PreviewTask,
    ViewportSignature,
};
pub use sync::{
    SyncBatch, SyncItem, SyncJob, SyncOutcome, SyncPrecheck, SyncPrecheckRequest, SyncPrecheckRow,
    SyncPrepareOutcome, SyncRequest, SyncSourceConfirmation, SyncTarget, SyncTargetChoice,
    SyncTargetExpectation,
};
pub use trial::{TrialAck, TrialState};
pub use variant_flow::{VariantRequest, VariantSwitch};

pub use trace::{
    IPC_BOUNDARY, MEMORY_BOUNDARY, TraceContext, TraceEvent, TraceLog, TraceLog as ServiceTrace,
    TraceSummary,
};
pub use workspace::{Discovery, EntryWire, Workspace, WorkspaceEntry, discover};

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
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenInfo {
    pub source_id: String,
    pub identity: String,
    pub source_kind: SourceKind,
    pub effective_size: (u32, u32),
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
            default_alias: None,
            archive_note: None,
            activation_id: 0,
            workspace: None,
            trial: None,
            trial_intent_high: 0,
            analysis: AnalysisState::default(),
        }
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

#[derive(Debug)]
pub struct EditorService {
    budget: Arc<ResourceBudget>,
    /// C32 D5 · 结构化账本事件日志：预算预留/拆借/归还与任务生命周期共用一份。
    ledger: Arc<LedgerLog>,
    /// C32 · 三类正式工作统一准入：与 `budget` 共用同一账本，交互/交付/分析各有
    /// 独立有界工作位；重工作开始前在此取得凭证，排队不占工作位。
    scheduler: Arc<Scheduler>,
    cache: Mutex<WorkCache>,
    /// C31 目标块／前缀块复用缓存：与显影缓存分工，共用 Work 分项预算。
    /// 初始驻留上限取 `max_work_bytes` 的 1/8（D1），锁定实测配置后再定是否调整。
    block_cache: Mutex<block_cache::BlockCache>,
    faults: FaultInjector,
    state: Mutex<ServiceState>,
    preview: Mutex<PreviewGate>,
    export: Mutex<ExportGate>,
    /// C11 唯一批次工作位：准备即占用，所有终态在此归还。
    batch: Mutex<Option<ActiveBatch>>,
    /// 已终态但保留冻结票的批次：只服务针对性重试。
    retired_batch: Mutex<Option<batch_export::RetiredBatch>>,
    last_batch: Mutex<Option<batch_export::ExportBatch>>,
    batch_seq: AtomicU64,
    /// FIX05 · 一次性确认清单、代次门与接纳核验位；不占批次工作位。
    manifest: Mutex<export_manifest::ManifestState>,
    trace: Arc<TraceLog>,
    /// 已接入的本机存档（`None` = 只读诊断路径）。
    archive: Mutex<Option<Arc<Archive>>>,
    /// 保存队列＋后台写入线程（任务 1.3）。
    queue: Arc<SaveQueue>,
    writer: Mutex<Option<SaveWorker>>,
    /// 用户已明确放弃待保存编辑：此后的离页请求一律放行，否则"放弃并继续"会被
    /// 自己刚清空的队列重新拦下（设计 §1）。
    leave_granted: AtomicBool,
    /// 接纳代次与临时组编号；只增不复用。
    activation_seq: AtomicU64,
    workspace_seq: AtomicU64,
    /// 一次只运行一个激活事务：排队中的重复切图在入口被拒。
    switching: AtomicBool,
    /// C10 同步批次：与激活门共用接纳边界，占用目标直到事务终态。
    sync: Mutex<Option<ActiveSync>>,
    /// 最近一批终态：让前端在占用释放后仍能读到真实结果。
    last_sync: Mutex<Option<crate::sync::SyncBatch>>,
    sync_seq: AtomicU64,
    /// 试用令牌只增不复用。
    trial_seq: AtomicU64,
    /// UI02 参考小图的在途 IPC 租约：前端明确归还才释放。
    preset_thumbs: Mutex<std::collections::HashMap<u64, BudgetLease>>,
    preset_thumb_seq: AtomicU64,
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
    /// C13 本机 LUT 库：接入存档后建立，孤立诊断路径下为空。
    lut: Mutex<Option<Arc<lut::LutLibrary>>>,
    /// BR02 测试／C13 接线：外部输入提供者。产品构建没有安装者。
    external: Mutex<Option<ExternalBinder>>,
    /// 分配探针：只在真正要分配样点缓冲时递增。
    external_allocations: Arc<AtomicU64>,
    /// BR03 隔离测试接线：合成分析供应者。产品构建没有安装者。
    #[cfg(test)]
    analysis_provider: Mutex<Option<Arc<dyn AnalysisProvider>>>,
    /// C14 当前代次的人物候选集；确认提交成功后才转成存档对象。
    person_slot: Mutex<person::PersonSlot>,
    /// C14 隔离测试接线：合成人物供应者；产品构建没有安装入口。
    person_provider: Mutex<Option<Arc<dyn person::PersonProvider>>>,
    /// C15 当前代次的皮肤候选集；确认提交后才转成档库中的不可变对象。
    skin_slot: Mutex<skin::SkinSlotState>,
    /// C15 隔离测试接线：合成皮肤供应者；产品路径只使用 Vision 适配。
    skin_provider: Mutex<Option<Arc<dyn skin::SkinProvider>>>,
    /// C17 当前代次的美妆候选集；确认提交后才转成档库中的不可变对象。
    makeup_slot: Mutex<makeup::MakeupSlotState>,
    /// C17 隔离测试接线：合成美妆供应者；产品路径只使用 Vision 适配。
    makeup_provider: Mutex<Option<Arc<dyn makeup::MakeupProvider>>>,
    /// C16 当前代次的形变候选集；确认提交后才转成档库中的不可变对象。
    warp_slot: Mutex<crate::warp::WarpSlotState>,
    /// C16 隔离测试接线：合成形变供应者；产品路径只使用 Vision 适配。
    warp_provider: Mutex<Option<crate::warp_analysis::SharedWarpProvider>>,
    /// C26 同图比较会话：只持有不可变快照与独立侧别意图。
    compare: Mutex<Option<compare_flow::CompareState>>,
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

impl EditorService {
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(BudgetConfig::default(), FaultInjector::none())
    }

    #[must_use]
    pub fn with_config(config: BudgetConfig, faults: FaultInjector) -> Self {
        let config = faults.budget_override.unwrap_or(config);
        let ledger = Arc::new(LedgerLog::new());
        let budget = Arc::new(ResourceBudget::new(config).with_ledger(Arc::clone(&ledger)));
        let cache_bytes = config.max_work_bytes;
        let block_cache_bytes = cache_bytes / 8;
        Self {
            cache: Mutex::new(WorkCache::new(&budget, cache_bytes)),
            block_cache: Mutex::new(block_cache::BlockCache::new(&budget, block_cache_bytes)),
            scheduler: Arc::new(Scheduler::new(Arc::clone(&budget))),
            ledger,
            budget,
            faults,
            state: Mutex::new(ServiceState::default()),
            preview: Mutex::new(PreviewGate::new()),
            export: Mutex::new(ExportGate::new()),
            batch: Mutex::new(None),
            retired_batch: Mutex::new(None),
            last_batch: Mutex::new(None),
            batch_seq: AtomicU64::new(1),
            manifest: Mutex::new(export_manifest::ManifestState::default()),
            trace: Arc::new(TraceLog::new()),
            archive: Mutex::new(None),
            queue: Arc::new(SaveQueue::new()),
            writer: Mutex::new(None),
            leave_granted: AtomicBool::new(false),
            activation_seq: AtomicU64::new(1),
            workspace_seq: AtomicU64::new(1),
            switching: AtomicBool::new(false),
            sync: Mutex::new(None),
            last_sync: Mutex::new(None),
            sync_seq: AtomicU64::new(1),
            trial_seq: AtomicU64::new(1),
            preset_thumbs: Mutex::new(std::collections::HashMap::new()),
            preset_thumb_seq: AtomicU64::new(1),
            frame_leases: Mutex::new(std::collections::HashMap::new()),
            frame_ledger: Mutex::new(frame_ledger::FrameAckLedger::new()),
            frame_quarantined: AtomicBool::new(false),
            lut: Mutex::new(None),
            external: Mutex::new(None),
            external_allocations: Arc::new(AtomicU64::new(0)),
            compare: Mutex::new(None),
            #[cfg(test)]
            analysis_provider: Mutex::new(None),
            person_slot: Mutex::new(person::PersonSlot::default()),
            person_provider: Mutex::new(None),
            skin_slot: Mutex::new(skin::SkinSlotState::default()),
            skin_provider: Mutex::new(None),
            makeup_slot: Mutex::new(makeup::MakeupSlotState::default()),
            makeup_provider: Mutex::new(None),
            warp_slot: Mutex::new(crate::warp::WarpSlotState::default()),
            warp_provider: Mutex::new(None),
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
                .and_then(|p| p.checked_mul(8))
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
            let observed = observed_document(&candidate, observation);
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
            self.publish_committed()?;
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
        {
            let mut state = lock(&self.state)?;
            state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let draft = ledger.apply_intent(token, intent, seq, patches)?;
            if draft.content_key() != ledger.confirmed().content_key() {
                state.draft = draft.global.clone();
            }
            Ok(draft)
        }
        .inspect(|_| self.sync_preview_generations())
    }

    /// 确认显式意图：内容变了才产生一个修订；重复结束返回受控回执。
    ///
    /// # Errors
    ///
    /// 令牌／意图过期或冻结。
    pub fn draft_commit_intent(
        &self,
        token: GestureToken,
        intent: u64,
    ) -> Result<CommitOutcome, ServiceError> {
        self.invalidate_trial();
        let outcome = {
            let mut state = lock(&self.state)?;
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
            outcome.0
        };
        self.sync_preview_generations();
        if matches!(outcome, CommitOutcome::Committed { .. }) {
            self.publish_committed()?;
        }
        Ok(outcome)
    }

    /// 取消显式意图；可以早于 begin 抵达（登记墓碑，迟到 begin 被拒）。
    ///
    /// # Errors
    ///
    /// 没有会话。
    pub fn draft_cancel_intent(&self, intent: u64) -> Result<EditDocument, ServiceError> {
        self.invalidate_trial();
        let restored = {
            let mut state = lock(&self.state)?;
            let restored = state
                .ledger
                .as_mut()
                .ok_or(ServiceError::NoSession)?
                .cancel_intent(intent);
            state.draft = restored.global.clone();
            restored
        };
        self.sync_preview_generations();
        Ok(restored)
    }

    /// 撤销：恢复完整文档内容，作为**新修订**发布并排队保存。
    ///
    /// # Errors
    ///
    /// 「前」对比或离页冻结中返回 `service.stale.frozen`；否则历史为空。
    pub fn undo(&self) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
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
        self.publish_committed()?;
        Ok(record)
    }

    /// 重做。
    ///
    /// # Errors
    ///
    /// 冻结中返回 `service.stale.frozen`；否则无内容可重做。
    pub fn redo(&self) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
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
        self.publish_committed()?;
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

    /// 从**一次**服务端确认态快照捕获按项补丁。同步与预设只走这一个入口。
    ///
    /// 激活／上下文令牌可选；传入时先在同一状态锁内核对，过期请求不得读到新图的编辑。
    ///
    /// # Errors
    ///
    /// 没有会话、令牌过期、空项／表外 key，或确认文档不合法。
    pub fn capture_confirmed_patch(
        &self,
        keys: &[String],
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<AdjustmentPatch, ServiceError> {
        let state = lock(&self.state)?;
        if activation.is_some_and(|value| value != state.activation_id) {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if edit_context.is_some_and(|value| value != ledger.edit_context()) {
            return Err(ServiceError::Stale("edit_context"));
        }
        let selected = patch::select_keys(keys)?;
        Ok(patch::capture(ledger.confirmed(), &selected))
    }

    /// 按显式 LUT 选择投影并冻结一个补丁；未选不写分支，选中非零引用时验资源。
    ///
    /// # Errors
    ///
    /// 归属不符、key 非法或所选资源不可用。
    pub fn capture_patch_with_lut(
        &self,
        keys: &[String],
        lut: crate::patch::LutPatchSelection,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<AdjustmentPatch, ServiceError> {
        let state = lock(&self.state)?;
        if activation.is_some_and(|value| value != state.activation_id) {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if edit_context.is_some_and(|value| value != ledger.edit_context()) {
            return Err(ServiceError::Stale("edit_context"));
        }
        let selected = patch::select_keys(keys).unwrap_or_default();
        let mut outcome = patch::capture(ledger.confirmed(), &selected);
        let local_lut = patch::capture_lut(ledger.confirmed(), lut);
        if local_lut.is_some() {
            outcome.format_version = crate::patch::PATCH_FORMAT_VERSION_V2;
            outcome.local_lut = local_lut;
        }
        drop(state);
        self.verify_patch_resources(&outcome)?;
        Ok(outcome)
    }

    /// 命名保存确认编辑，显式带 LUT 选择；只存引用不复制表。
    ///
    /// # Errors
    ///
    /// 投影或资源校验失败、未接入存档、名称非法或重名。
    pub fn save_preset_with_lut(
        &self,
        name: &str,
        keys: &[String],
        lut: crate::patch::LutPatchSelection,
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<PresetRecord, ServiceError> {
        let patch = self.capture_patch_with_lut(keys, lut, activation, edit_context)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.create_preset(name, &patch)?)
    }

    /// 命名保存当前确认编辑的所选参数。不写照片修订，也不进当前保存队列。
    ///
    /// # Errors
    ///
    /// 捕获失败、未接入存档、名称非法或重名。
    pub fn save_preset(
        &self,
        name: &str,
        keys: &[String],
        activation: Option<u64>,
        edit_context: Option<u64>,
    ) -> Result<PresetRecord, ServiceError> {
        let patch = self.capture_confirmed_patch(keys, activation, edit_context)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.create_preset(name, &patch)?)
    }

    /// 预设目录；坏项按条标不可用，不清库也不封照片存档。
    ///
    /// # Errors
    ///
    /// 未接入存档或 SQL 失败。
    pub fn list_presets(&self) -> Result<Vec<PresetListEntry>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.list_presets()?)
    }

    /// 读取一条可用预设。
    ///
    /// # Errors
    ///
    /// 未接入存档、条目不存在或条目损坏。
    pub fn load_preset(&self, id: &str) -> Result<PresetRecord, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.load_preset(id)?)
    }

    /// 参考小图：只按预设补丁与内容指纹出图，不读当前照片。
    /// 返回的载荷受 `IpcCopy` 租约保护，直到前端显式归还。
    ///
    /// # Errors
    ///
    /// 条目不存在、指纹不符、补丁不能作用于普通参考图或预算不足。
    pub fn preset_thumbnail(&self, id: &str, patch_id: &str) -> Result<PresetThumb, ServiceError> {
        let record = self.load_preset(id)?;
        let fingerprint = preset::patch_fingerprint(&record.patch);
        if fingerprint != patch_id {
            return Err(ServiceError::Stale("preset.patch"));
        }
        let (png, lease) = preset::render_reference_thumbnail(&record.patch, &self.budget)?;
        let token = self.preset_thumb_seq.fetch_add(1, Ordering::SeqCst);
        lock(&self.preset_thumbs)?.insert(token, lease);
        Ok(PresetThumb {
            token,
            patch_id: fingerprint,
            png_base64: preset::base64(&png),
            bytes: png.len(),
        })
    }

    /// 前端已收取／丢弃载荷后归还 IPC 租约；重复归还返回 `false`。
    pub fn release_preset_thumbnail(&self, token: u64) -> bool {
        match self.preset_thumbs.lock() {
            Ok(mut map) => map.remove(&token).is_some(),
            Err(_) => false,
        }
    }

    /// 在途小图载荷数；压力测试用它确认关闭／重开不增加工作位。
    #[must_use]
    pub fn preset_thumbnail_outstanding(&self) -> usize {
        self.preset_thumbs.lock().map_or(0, |map| map.len())
    }

    /// C31/T08：登记一帧的 IPC 租约（D3/R02）。
    ///
    /// 桌面桥在把字节移交给 Tauri **之前**调用：租约从 `FramePacket` 转入待确认表，
    /// 不再随命令返回而释放。`key` 由调用方按请求身份构造并带类型前缀（画布帧
    /// `preview:<seq>`、比较帧 `compare:<session>:<side>:<intent>`），错归属/重复 ack
    /// 不能释放别人的包；同一 key 再次登记时旧租约先归还，避免迟到请求泄漏。
    #[allow(
        clippy::collapsible_if,
        reason = "租约登记与 token 登记分属两张表，先判定再登记更清晰"
    )]
    #[must_use]
    pub fn hold_frame(&self, packet: FramePacket, key: String) -> Vec<u8> {
        use std::collections::hash_map::Entry;
        let (bytes, lease) = packet.into_parts();
        // C32 D3/R07：同一 key 不可覆盖。只有真正新增才登记一次性 token 与租约；
        // 迟到的重复登记丢弃新租约，旧 Promise 的 ACK 只能退原包。
        let mut registered = false;
        if let Ok(mut map) = self.frame_leases.lock() {
            if let Entry::Vacant(slot) = map.entry(key.clone()) {
                slot.insert(lease);
                registered = true;
            }
            // Occupied 时 lease 未移动进 map，随本作用域 drop 归还。
        }
        if registered {
            if let Ok(mut ledger) = self.frame_ledger.lock() {
                ledger.register(key);
            }
        }
        bytes
    }

    /// 登记一份已按请求身份租好的 IPC 租约（C31/T08）。
    ///
    /// 供比较帧这类"封包组装与租约都在服务内完成"的路径使用：把已经拿到的租约
    /// 转入待确认表，前端 ack 前不退租。C32/R07：同一 key 再次登记不可覆盖，
    /// 保留原租约，新租约立即归还。
    #[allow(
        clippy::collapsible_if,
        reason = "租约登记与 token 登记分属两张表，先判定再登记更清晰"
    )]
    pub fn hold_lease(&self, key: String, lease: BudgetLease) {
        use std::collections::hash_map::Entry;
        let mut registered = false;
        if let Ok(mut map) = self.frame_leases.lock() {
            if let Entry::Vacant(slot) = map.entry(key.clone()) {
                slot.insert(lease);
                registered = true;
            }
        }
        if registered {
            if let Ok(mut ledger) = self.frame_ledger.lock() {
                ledger.register(key);
            }
        }
    }

    /// 前端已收取／丢弃帧载荷后按请求身份归还 IPC 租约；重复归还返回 `false`（幂等）。
    /// C32/R07：先在登记表原子仲裁 ACK，只有确认是 Pending/已 Ack 的同一 key 才退租，
    /// 过期或错 key 不能借 ACK 退掉别人的包。
    pub fn release_frame(&self, key: &str) -> bool {
        let acked = match self.frame_ledger.lock() {
            Ok(mut ledger) => matches!(
                ledger.ack(key),
                frame_ledger::AckOutcome::Acked(_) | frame_ledger::AckOutcome::AlreadyAcked
            ),
            Err(_) => false,
        };
        if !acked {
            return false;
        }
        match self.frame_leases.lock() {
            Ok(mut map) => map.remove(key).is_some(),
            Err(_) => false,
        }
    }

    /// C32/R07：把登记超过 `timeout` 且仍未 ACK 的帧标记到期并隔离本实例。
    /// 只做隔离与诊断，不退租——真实未应答的租约等旧进程退出由系统回收（C31）。
    /// 返回被隔离的帧数（一次性，反复调用不会重复计数）。
    pub fn expire_stale_frames(&self, timeout: std::time::Duration) -> usize {
        let cutoff = std::time::Instant::now().checked_sub(timeout);
        let Some(cutoff) = cutoff else {
            return 0;
        };
        let expired = match self.frame_ledger.lock() {
            Ok(mut ledger) => ledger.expire_before(cutoff),
            Err(_) => return 0,
        };
        if expired.is_empty() {
            return 0;
        }
        let _ = self.quarantine_frames();
        expired.len()
    }

    /// 未闭环帧传输数（Pending），供诊断核对在途 ACK。
    #[must_use]
    pub fn frame_pending(&self) -> usize {
        self.frame_ledger
            .lock()
            .map_or(0, |ledger| ledger.pending_count())
    }

    /// 在途帧载荷数：治理与诊断用，确认命令返回不等于消费完成。
    #[must_use]
    pub fn frame_lease_outstanding(&self) -> usize {
        self.frame_leases.lock().map_or(0, |map| map.len())
    }

    /// C31/T08：隔离本实例的帧接纳。真实封包从未被前端收包时调用，
    /// 不释放任何租约、不靠超时恢复；返回调用前是否已隔离（幂等）。
    #[must_use]
    pub fn quarantine_frames(&self) -> bool {
        self.frame_quarantined.swap(true, Ordering::AcqRel)
    }

    /// 本实例是否已因未应答帧被隔离；正式帧入口据此拒绝新请求。
    #[must_use]
    pub fn frames_quarantined(&self) -> bool {
        self.frame_quarantined.load(Ordering::Acquire)
    }

    /// 仅调试构建开放屏障，供 UI02 竞态测试停在「已校验、未安装」之间。
    #[cfg(debug_assertions)]
    pub fn set_trial_barrier(&self, barrier: Option<std::sync::Arc<std::sync::Barrier>>) {
        if let Ok(mut slot) = self.trial_barrier.lock() {
            *slot = barrier;
        }
    }

    /// 仅调试构建开放：让应用停在令牌消费之前，与取消／换图交错。
    #[cfg(debug_assertions)]
    pub fn set_trial_apply_barrier(&self, barrier: Option<std::sync::Arc<std::sync::Barrier>>) {
        if let Ok(mut slot) = self.trial_apply_barrier.lock() {
            *slot = barrier;
        }
    }

    /// 在「已校验、未安装」处再停一次，等测试完成取消后再放行。
    #[cfg(debug_assertions)]
    pub fn set_trial_resume_barrier(&self, barrier: Option<std::sync::Arc<std::sync::Barrier>>) {
        if let Ok(mut slot) = self.trial_resume_barrier.lock() {
            *slot = barrier;
        }
    }

    #[cfg(debug_assertions)]
    pub fn set_trial_apply_resume_barrier(
        &self,
        barrier: Option<std::sync::Arc<std::sync::Barrier>>,
    ) {
        if let Ok(mut slot) = self.trial_apply_resume_barrier.lock() {
            *slot = barrier;
        }
    }

    /// 5.1：把草稿固定成快照。导出只接受这里交出去的值。
    ///
    /// # Errors
    ///
    /// 没有会话，或草稿与源类型不自洽。
    pub fn commit(&self) -> Result<ImagingSnapshot, ServiceError> {
        let changed = {
            let mut state = lock(&self.state)?;
            let outcome = {
                let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
                let outcome = ledger.commit_current()?;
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
            return self.publish_committed();
        }
        // 同值／空提交：修订不变，返回当前确认快照，不写库也不进历史。
        self.snapshot_of_confirmed()
    }

    /// 把账本里的确认文档编成快照，更新 `committed` 并排队保存。
    fn publish_committed(&self) -> Result<ImagingSnapshot, ServiceError> {
        let snapshot = self.snapshot_of_confirmed()?;
        lock(&self.state)?.committed = Some(snapshot.clone());
        self.enqueue_save();
        Ok(snapshot)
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
        let revision = ledger.revision();
        let document = ledger.confirmed().clone();
        let versions = snapshot.versions.clone();
        drop(state);
        self.enqueue_save_ticket(&binding, &variant_id, revision, &document, &versions);
    }

    /// 用已冻结的票据入队：应用预设后不再从当前会话重取绑定／文档／修订。
    fn enqueue_save_ticket(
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
    pub fn submit_export(&self, spec: ExportSpec) -> Result<ExportStart, ServiceError> {
        // 接纳点一次性取会话与确认快照：分两次从可变状态读，换图正好插在中间就会把 A 的
        // 内容绑到 B 的重验路径上（设计 §1）。
        let (session, snapshot, skin_slot, warp_slot, makeup_slot) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            let document = state
                .ledger
                .as_ref()
                .ok_or(ServiceError::NoSession)?
                .confirmed();
            (
                session,
                state.committed.clone().ok_or(ServiceError::NotCommitted)?,
                document.skin.clone(),
                document.warp.clone(),
                document.makeup.clone(),
            )
        };
        if spec.snapshot != snapshot {
            return Err(ServiceError::Stale("export_snapshot"));
        }
        if same_file(&spec.target, &session.path) {
            // "目标就是原片"要在接纳点拒掉：不覆盖式发布只挡"目标已存在"，
            // 挡不住用户把另存为指回原片（W06）。
            return Err(ServiceError::Fault("target_is_source"));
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
        let plan = RenderPlan::compile_with_makeup(
            &snapshot,
            RenderTarget::Full,
            &[],
            person.as_ref().map(|attachment| &attachment.binding),
            local_lut.as_ref(),
            skin.as_ref().map(|attachment| &attachment.binding),
            warp.as_ref().map(|attachment| &attachment.binding),
            makeup.as_ref().map(|attachment| &attachment.binding),
        )?;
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
                task.person = person;
                task.skin = skin;
                task.makeup = makeup;
                task.warp = warp;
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
        local_lut: Option<&lumicraft_core::VerifiedLut>,
        person: Option<&lumicraft_core::PersonMaskBinding>,
        skin: Option<&lumicraft_core::SkinBinding>,
        warp: Option<&lumicraft_core::WarpBinding>,
        makeup: Option<&lumicraft_core::MakeupBinding>,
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
            &mut None,
        )
    }

    /// C32：与 [`Self::render`] 相同，额外接受已获准任务的租约来源，让工作图分配
    /// 从准入预留拆借而非重复申请。既有调用点走 [`Self::render`] 传 `None`。
    #[allow(clippy::too_many_arguments)]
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
        local_lut: Option<&lumicraft_core::VerifiedLut>,
        person: Option<&lumicraft_core::PersonMaskBinding>,
        skin: Option<&lumicraft_core::SkinBinding>,
        warp: Option<&lumicraft_core::WarpBinding>,
        makeup: Option<&lumicraft_core::MakeupBinding>,
        lease: &mut Option<&mut LeaseSource<'_>>,
    ) -> Result<RenderedWork, ServiceError> {
        let plan = if skin.is_some() || makeup.is_some() {
            // C17：皮肤与美妆共用同一正式配方；形变与 BR03 绑定沿用同一目标。
            RenderPlan::compile_with_makeup(
                snapshot, target, inputs, person, local_lut, skin, warp, makeup,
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
            // C16：统一到 compile_with_warp（warp 可为 None），与预览/出票接纳点
            // 的编译入口完全同源，避免票内 plan_id 与执行重编译不一致。
            RenderPlan::compile_with_warp(snapshot, target, inputs, person, local_lut, None, warp)?
        };
        if !expected_plan.is_empty() && plan.plan_id != expected_plan {
            return Err(ServiceError::Stale("plan"));
        }
        let working = self.working_for_with(source, bytes, &plan, lease)?;
        let ctx = TraceContext::source(session_label(source));
        let _span = self.trace.timed("execute", ctx);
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
        })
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
        let lease = self.budget.try_acquire(BudgetKind::Work, bytes)?;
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
        let lease = self
            .budget
            .try_acquire(BudgetKind::Work, output_and_stages)?;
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
            RenderTarget::Fit { .. } => return Ok(None),
        };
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
                            self.budget.reserve(&spec)?
                        }
                        other => other?,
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
                        self.budget.try_acquire(BudgetKind::Work, block_bytes)?,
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
        let needed =
            ResourceBudget::estimate_work_bytes(source.effective_size.0, source.effective_size.1)?;
        // 普通图解码会同时持有存储方向的 RGBA16 样本（8 B／像素）与唯一浮点图：
        // 先按两者之和腾退空闲缓存并逐项预留，转换结束释放样本后再交给缓存持有。
        let samples = match source.source_kind() {
            lumicraft_core::SourceKind::Ordinary => {
                let bytes = u64::from(source.effective_size.0)
                    .checked_mul(u64::from(source.effective_size.1))
                    .and_then(|pixels| pixels.checked_mul(8))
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
        // C31/T07：预算不够时在分配之前就失败。工作图的租约从解码前一直持有，
        // 解码成功后把**同一租约**移交缓存条目（消除"预检 drop 后裸分配、到
        // insert 才补账"的窗口）。原生样本租约独立，转换结束即退。
        // C32：正式入口的预留已覆盖 samples + work 的峰值，这里从同一预留拆借；
        // 既有路径（lease=None）仍直接从账本申请，行为不变。
        let decode_samples = match samples {
            Some(bytes) => Some(acquire_work(&self.budget, lease.as_deref_mut(), bytes)?),
            None => None,
        };
        let work_lease = acquire_work(&self.budget, lease.as_deref_mut(), needed)?;
        // 上游 EV 与 RAW 两轴都从计划一次性取出：缓存键与显影参数同源。
        let upstream = plan.develop_inputs();
        let exposure = exposure_plan(source, upstream.exposure_ev)?;
        let axes = match source.source_kind() {
            lumicraft_core::SourceKind::Raw => RawAxes {
                temperature_offset: upstream.temperature,
                tint_offset: upstream.tint,
            },
            lumicraft_core::SourceKind::Ordinary => RawAxes {
                temperature_offset: 0.0,
                tint_offset: 0.0,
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
        drop(decode_samples);
        lock(&self.cache)?.insert_with_lease(&key, image, work_lease)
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
        let mut slot = lock(&self.archive)?;
        let mut writer = lock(&self.writer)?;
        if writer.is_none() {
            *writer = Some(SaveWorker::start(
                Arc::clone(&archive),
                Arc::clone(&self.queue),
            ));
        }
        *slot = Some(Arc::clone(&archive));
        drop(slot);
        drop(writer);
        *lock(&self.lut)? = Some(Arc::new(lut::LutLibrary::new(
            data_dir,
            archive,
            Arc::clone(&self.budget),
        )));
        Ok(())
    }

    #[must_use]
    pub fn archive_attached(&self) -> bool {
        self.archive.lock().is_ok_and(|a| a.is_some())
    }

    /// 已接入的存档句柄（诊断与故障注入用）。
    #[must_use]
    pub fn archive(&self) -> Option<Arc<Archive>> {
        self.archive_handle()
    }

    fn archive_handle(&self) -> Option<Arc<Archive>> {
        self.archive.lock().ok().and_then(|a| a.clone())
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
        let journal = self
            .publish_journal()
            .ok_or(ServiceError::Fault("publish_journal_unavailable"))?;
        let mut out = Vec::new();
        for item in journal.unsettled() {
            if item.in_flight {
                out.push(PublishView::from(item, "settling"));
                continue;
            }
            // 只读核对：不跟随符号链接、不改目标。
            if journal.verify_target(&item.intent) {
                // 可证才补持久回执；已有时 settle 返回错误但事实不变，视作幂等成功。
                let _ = journal.settle(&item.intent.key, &PublishSettlement::Published);
                out.push(PublishView::from(item, "published"));
            } else {
                out.push(PublishView::from(item, "needs_review"));
            }
        }
        Ok(out)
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
        let Ok(state) = lock(&self.state) else {
            return SaveView {
                activation: 0,
                revision: None,
                state: SaveState::Detached,
                retry: None,
                pending: false,
                in_flight: false,
            };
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
        SaveView {
            activation: state.activation_id,
            revision,
            state: save,
            retry,
            pending: work.0,
            in_flight: work.1,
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
        if self.queue.retry_or_wait(
            binding,
            variant,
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
        let archive = lock(&self.archive)?.take();
        if let Some(archive) = archive {
            // 仍有其它 Arc 引用（例如在途任务）时不强制关闭。
            if let Some(archive) = Arc::into_inner(archive) {
                archive.close()?;
            }
        }
        Ok(())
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
    pub local_lut: Option<lumicraft_core::VerifiedLut>,
    /// C14：票内已核验的确认人物覆盖与驻留租约。
    pub person: Option<person::PersonAttachment>,
    /// C15：票内已核验的确认皮肤精修与驻留租约。
    pub skin: Option<crate::archive::SkinAttachment>,
    /// C16：票内已核验的确认形变；重取只消费这里的附件。
    pub warp: Option<crate::warp::WarpAttachment>,
    /// C17：票内已核验的确认美妆；重取从原槽重新核验。
    pub makeup: Option<crate::archive::MakeupAttachment>,
    pub source: SourceRef,
    pub path: PathBuf,
    pub plan_id: String,
    pub format: OutputFormat,
    pub size: OutputSize,
    pub target: PathBuf,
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
}

/// 换图前排空在途写入的等待上限。
const REOPEN_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

/// 离页等待落定的上限。超时不等于失败，只是还没落定，UI 因此留在当前页。
const LEAVE_WAIT_TIMEOUT: Duration = Duration::from_secs(3);

/// 观察配方对应的文档投影。只读，不写回账本。
fn observed_document(candidate: &EditDocument, observation: Observation) -> EditDocument {
    match observation {
        Observation::After => candidate.clone(),
        Observation::Before => EditDocument {
            // 默认全局、无局部、无曲线与颜色混合，但构图与裁框保持不变
            crop: candidate.crop,
            framing: candidate.framing,
            ..EditDocument::baseline()
        },
        Observation::CropTool => EditDocument {
            crop: None,
            ..candidate.clone()
        },
    }
}

fn session_label(source: &SourceRef) -> String {
    source.log_label()
}

fn lock<T>(mutex: &Mutex<T>) -> Result<MutexGuard<'_, T>, ServiceError> {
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

fn limits_from(config: &BudgetConfig) -> Limits {
    Limits {
        max_source_bytes: config.max_source_bytes,
        max_pixels: config.max_pixels,
        max_dimension: 32_768,
    }
}

impl Default for EditorService {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
