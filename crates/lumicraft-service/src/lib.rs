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
#[cfg(test)]
mod br03_tests;
pub mod budget;
pub mod cache;
pub mod composition;
pub mod error;
pub mod export;
pub mod external;
pub mod faults;
pub mod frame;
pub mod gesture;
pub mod patch;
pub mod preset;
pub mod preview;
pub mod save;
pub mod sync;
pub mod trace;
pub mod trial;
pub mod workspace;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use lumicraft_core::neighborhood::{SourceStages, source_stage_scratch_bytes};
use lumicraft_core::{BoundInput, ExternalRef};
pub use lumicraft_core::{
    Domain, EditDocument, Extent, FrameGeometry, ImagingSnapshot, ParamKey, ParamSet, ParamValue,
    RenderPlan, RenderTarget, SourceKind, execute, execute_full_band,
    execute_full_band_with_stages, execute_plan, execute_plan_with_stages,
};
use lumicraft_io::{
    Limits, OutcomeJournal, RawAxes, ReadOnlyInput, SourceRef, Staged, TerminalState,
    VerifiedBytes, exposure_plan, inspect, reopen_and_verify, reuse_session, to_srgb8,
    working_with_axes,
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

use preview::{PreviewGate, PreviewIdentity};
pub use save::{AbandonOutcome, AckOutcome, SaveState};
use save::{SaveQueue, SaveWorker};
use sync::ActiveSync;

pub use archive::{
    IncompatibleReason, PresetIssue, PresetListEntry, PresetRecord, StoredRecord, WorkspaceLock,
};
pub use budget::BudgetSnapshot as ResourceSnapshot;
pub use cache::CacheStats as WorkCacheStats;
pub use composition::{CompositionWire, CropWire, FramingWire, SizeWire};
pub use error::ServiceError;
pub use error::ServiceError as Error;
pub use export::{CancelOutcome, ExportSpec, ExportStart, OutputFormat};
pub use export::{CancelOutcome as ExportCancel, ExportStart as StartResult};
pub use frame::{FRAME_VERSION, FrameMeta, FramePacket};
pub use gesture::{
    CommitOutcome, EditLedger, EditPatch, FreezeReason, GestureToken, LedgerError,
    MAX_UNDO_HISTORY, RevisionRecord,
};
pub use lumicraft_core::{CropRect, GradientEnd, ImageVersions, LinearGradient, ParamScope};
pub use patch::{AdjustmentPatch, ApplyOutcome, PATCH_FORMAT_VERSION, PatchError, PatchValue};
pub use preset::PresetThumb;
pub use preview::{
    Observation, PreviewCompletion, PreviewDecision, PreviewEvent, PreviewFrame, PreviewTask,
    ViewportSignature,
};
pub use sync::{
    SyncBatch, SyncItem, SyncJob, SyncOutcome, SyncPrepareOutcome, SyncRequest, SyncTarget,
};
pub use trial::{TrialAck, TrialState};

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

/// 已验证、尚未接纳的一张候选。只存在于一次激活事务内。
struct PreparedOpen {
    session: Arc<Session>,
    binding: SourceBinding,
    ledger: EditLedger,
    note: ArchiveNote,
    seal_queue: bool,
    activation_id: u64,
    info: OpenInfo,
}

fn is_retryable(error: &ServiceError) -> bool {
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
    cache: Mutex<WorkCache>,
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
    /// BR02 测试／C13 接线：外部输入提供者。产品构建没有安装者。
    external: Mutex<Option<ExternalBinder>>,
    /// 分配探针：只在真正要分配样点缓冲时递增。
    external_allocations: Arc<AtomicU64>,
    /// BR03 隔离测试接线：合成分析供应者。产品构建没有安装者。
    #[cfg(test)]
    analysis_provider: Mutex<Option<Arc<dyn AnalysisProvider>>>,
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
        let budget = Arc::new(ResourceBudget::new(config));
        let cache_bytes = config.max_work_bytes;
        Self {
            cache: Mutex::new(WorkCache::new(&budget, cache_bytes)),
            budget,
            faults,
            state: Mutex::new(ServiceState::default()),
            preview: Mutex::new(PreviewGate::new()),
            export: Mutex::new(ExportGate::new()),
            batch: Mutex::new(None),
            retired_batch: Mutex::new(None),
            last_batch: Mutex::new(None),
            batch_seq: AtomicU64::new(1),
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
            external: Mutex::new(None),
            external_allocations: Arc::new(AtomicU64::new(0)),
            #[cfg(test)]
            analysis_provider: Mutex::new(None),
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

    /// 5.1：打开一张图。失败不改变当前会话，下一次打开仍可成功（V02）。
    ///
    /// C04 追加两件事（任务 1.3）：路径先解析成规范定位路径再同次只读打开；开图后立刻按
    /// （规范路径，已验证摘要）查档，命中就接着已保存修订编辑，未命中只建基线**不写库**。
    /// 换图前该图的在途写入必须先排空，否则查到的可能是旧修订。
    ///
    /// # Errors
    ///
    /// 打开、身份、格式、方向或预算错误沿用 io 的分类。
    pub fn open(&self, path: &Path) -> Result<OpenInfo, ServiceError> {
        let prepared = self.prepare(path, false)?;
        self.accept(prepared, None)
    }

    /// 只读准备一段源：规范路径、身份、预算与会话对象。
    /// 不查档、不分配激活代次、不改会话，供 C10 同步的非活动目标复用。
    ///
    /// # Errors
    ///
    /// 打开、身份、格式、方向或预算错误沿用 io 的分类。
    pub(crate) fn prepare_source(&self, path: &Path) -> Result<PreparedSource, ServiceError> {
        let mut span = self.trace.timed("open", TraceContext::source("session"));
        let canonical = path.canonicalize().map_err(|_| {
            ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Open,
                lumicraft_io::IoErrorCode::NotFound,
            ))
        })?;
        let input = ReadOnlyInput::open(&canonical, self.budget.config().max_source_bytes)?;
        let bytes = VerifiedBytes::establish(input.clone());
        let limits = limits_from(self.budget.config());
        let source = inspect(&bytes, &limits)?;
        let source_lease = self.budget.try_acquire(
            BudgetKind::Source,
            u64::try_from(input.len()).unwrap_or(u64::MAX),
        )?;
        let session = Arc::new(Session {
            path: canonical.clone(),
            source,
            input,
            limits,
            _source_lease: source_lease,
        });
        span.set_detail(format!("source={}", session.source.log_label()));
        let info = OpenInfo {
            source_id: session.source.log_label(),
            identity: session.source.identity.as_hex(),
            source_kind: session.source.source_kind(),
            effective_size: session.source.effective_size,
        };
        let binding = SourceBinding::new(canonical, session.source.identity.as_hex());
        Ok(PreparedSource {
            session,
            binding,
            info,
        })
    }

    /// 准备一张候选：只读、不改会话、不排队、不碰当前画布。
    /// `verify_decode` 为真时走正式解码并复用工作缓存，用于组图接纳前验证；
    /// 预算不足返回可重试错误，绝不在这里把候选标为坏文件。
    fn prepare(&self, path: &Path, verify_decode: bool) -> Result<PreparedOpen, ServiceError> {
        let PreparedSource {
            session,
            binding,
            info,
        } = self.prepare_source(path)?;
        let activation_id = self.activation_seq.fetch_add(1, Ordering::SeqCst);
        let (ledger, note, seal_queue) = self.restore_ledger(&session, &binding, activation_id);
        if verify_decode {
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            let plan = RenderPlan::compile(&snapshot, RenderTarget::Full)?;
            // 冷解码结果留在工作缓存里，首帧直接复用；租约由 working_for 自行归还。
            self.working_for(&session.source, &session.verified()?, &plan)?;
        }
        Ok(PreparedOpen {
            session,
            binding,
            ledger,
            note,
            seal_queue,
            activation_id,
            info,
        })
    }

    /// 接纳已准备的候选：只有这里改会话、存档绑定与激活代次。
    fn accept(
        &self,
        prepared: PreparedOpen,
        workspace: Option<Workspace>,
    ) -> Result<OpenInfo, ServiceError> {
        let PreparedOpen {
            session,
            binding,
            ledger,
            note,
            seal_queue,
            activation_id,
            info,
        } = prepared;
        // 同图重开前排空尚未落定的写入；这是接纳动作，不发生在准备阶段。
        if self.queue.is_dirty(None) {
            let _settled = self.queue.settle(REOPEN_DRAIN_TIMEOUT);
        }
        let mut state = lock(&self.state)?;
        state.session = Some(session);
        state.draft = ledger.candidate().global.clone();
        state.committed = None;
        state.revision = ledger.revision();
        state.seq = 0;
        state.view_generation += 1;
        state.view_intent_high = 0;
        state.published_viewport = None;
        state.ledger = Some(ledger);
        state.binding = Some(binding.clone());
        state.archive_note = Some(note.clone());
        state.activation_id = activation_id;
        state.workspace = workspace;
        self.analysis_invalidate_locked(&mut state);
        let persisted = state_persisted(&note);
        drop(state);
        self.reset_trial_on_activation();
        self.leave_granted.store(false, Ordering::SeqCst);
        lock(&self.preview)?.reset();
        if self.archive_attached() {
            self.queue.attach(binding, persisted);
            if seal_queue {
                self.queue.seal();
            }
        } else {
            state = lock(&self.state)?;
            state.binding = None;
            drop(state);
            self.queue.detach();
        }
        let snapshot = self.snapshot_of_confirmed()?;
        lock(&self.state)?.committed = Some(snapshot);
        Ok(info)
    }

    /// 打开一个临时组：按稳定顺序试到第一张能正式解码的照片。
    /// 全组不可用或超限时返回错误，旧组与当前照片保持不变。
    ///
    /// # Errors
    ///
    /// 清单不可建、全组无法激活或激活事务正忙。
    pub fn open_group(&self, paths: &[PathBuf]) -> Result<serde_json::Value, ServiceError> {
        self.begin_switch()?;
        let result = self.open_group_inner(paths);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn open_group_inner(&self, paths: &[PathBuf]) -> Result<serde_json::Value, ServiceError> {
        let group_no = self.workspace_seq.fetch_add(1, Ordering::SeqCst);
        let prefix = format!("w{group_no}-");
        let Discovery {
            mut entries,
            rejected,
        } = workspace::discover(paths, &prefix)?;
        let mut group = Workspace {
            id: format!("w{group_no}"),
            entries: entries.clone(),
            current: None,
        };
        self.drain_ordinary_writes()?;
        for entry in &mut entries {
            let prepared = match self.prepare(&entry.path, true) {
                Ok(p) => p,
                Err(error) => {
                    if is_retryable(&error) {
                        group.mark_failed(&entry.photo_id, "workspace.busy");
                    } else {
                        group.mark_failed(&entry.photo_id, &error.stable_code());
                    }
                    continue;
                }
            };
            let _info = self.accept(prepared, Some(group.clone_with_current(&entry.photo_id)))?;
            return self.group_wire();
        }
        let _ = rejected;
        Err(ServiceError::Fault("workspace.unusable"))
    }

    /// 切到同组另一张：失败不改变当前照片，可重试错误不标成坏文件。
    ///
    /// # Errors
    ///
    /// 没有组、条目不存在、激活事务正忙或候选打不开时返回稳定错误码。
    pub fn activate_photo(&self, photo_id: &str) -> Result<serde_json::Value, ServiceError> {
        // 占用目标先报可重试的「正在同步」，不标坏、不改当前 ID。
        if self.sync_occupies(photo_id) {
            return Err(ServiceError::Busy("sync.target"));
        }
        self.begin_switch()?;
        let result = self.activate_photo_inner(photo_id);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn activate_photo_inner(&self, photo_id: &str) -> Result<serde_json::Value, ServiceError> {
        let mut group = lock(&self.state)?
            .workspace
            .clone()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        let entry = group
            .find(photo_id)
            .cloned()
            .ok_or(ServiceError::Fault("workspace.photo"))?;
        if self.sync_occupies(photo_id) {
            // 占用只报可重试的忙：不标坏、不改当前 ID。
            return Err(ServiceError::Busy("sync.target"));
        }
        self.drain_ordinary_writes()?;
        let prepared = match self.prepare(&entry.path, true) {
            Ok(p) => p,
            Err(error) => {
                if !is_retryable(&error)
                    && let Ok(mut state) = self.state.lock()
                    && let Some(ws) = state.workspace.as_mut()
                {
                    ws.mark_failed(photo_id, &error.stable_code());
                }
                return Err(error);
            }
        };
        group.clear_failure(photo_id);
        let _info = self.accept(prepared, Some(group.clone_with_current(photo_id)))?;
        self.group_wire()
    }

    fn begin_switch(&self) -> Result<(), ServiceError> {
        // 批未落定时禁止换组／重开；与关闭判定共用这一边界。
        if self.sync_busy() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        self.switching
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| ())
            .map_err(|_| ServiceError::Busy("workspace.switch"))
    }

    /// 查档／换绑定之前真实排空在途普通写；不能用 `attach` 清掉在途元数据当作完成。
    pub(crate) fn drain_ordinary_writes(&self) -> Result<(), ServiceError> {
        if self.queue.is_dirty(None) && !self.queue.settle(REOPEN_DRAIN_TIMEOUT) {
            return Err(ServiceError::Busy("workspace.save_pending"));
        }
        if self.queue.is_dirty(None) {
            return Err(ServiceError::Busy("workspace.save_pending"));
        }
        Ok(())
    }

    /// 组状态 + 当前照片的完整前端回执，与 `prod_open` 共用同一组装。
    fn group_wire(&self) -> Result<serde_json::Value, ServiceError> {
        let state = lock(&self.state)?;
        let workspace = state.workspace.as_ref().map(Workspace::wire);
        let activation = state.activation_id;
        let edit_context = state.ledger.as_ref().map(EditLedger::edit_context);
        drop(state);
        Ok(serde_json::json!({
            "activationId": activation,
            "editContext": edit_context,
            "workspace": workspace,
        }))
    }

    /// 当前激活代次。桌面壳把它当会话令牌，不用内容摘要。
    #[must_use]
    pub fn activation_id(&self) -> u64 {
        lock(&self.state).map_or(0, |s| s.activation_id)
    }

    /// 写入/发布前的激活代次守卫：与变更共用调用点，过期请求一律拒绝。
    /// # Errors
    ///
    /// 请求的代次与当前激活不符时返回 `service.stale.activation`。
    pub fn require_activation(&self, activation: u64) -> Result<(), ServiceError> {
        if self.activation_id() == activation {
            Ok(())
        } else {
            Err(ServiceError::Stale("activation"))
        }
    }

    #[must_use]
    pub fn workspace_snapshot(&self) -> Option<Workspace> {
        lock(&self.state).ok().and_then(|s| s.workspace.clone())
    }

    /// 缩略图只能按当前组内的 `photo_id` 取路径；路径不出现在前端协议里。
    ///
    /// # Errors
    ///
    /// 没有组、组编号不符或条目不存在时返回稳定错误码。
    pub fn workspace_path(
        &self,
        workspace_id: &str,
        photo_id: &str,
    ) -> Result<PathBuf, ServiceError> {
        let state = lock(&self.state)?;
        let group = state
            .workspace
            .as_ref()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if group.id != workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
        group
            .find(photo_id)
            .map(|e| e.path.clone())
            .ok_or(ServiceError::Fault("workspace.photo"))
    }

    /// 浏览小图：普通图有界解码，RAW 返回不支持（前端用文件名占位）。
    /// 像素与 IPC 字节共用 `IpcCopy` 租约，随响应归还。
    ///
    /// # Errors
    ///
    /// 组/条目不存在、RAW 不可生成小图或预算不足时返回稳定错误码。
    pub fn workspace_thumbnail(
        &self,
        workspace_id: &str,
        photo_id: &str,
    ) -> Result<(Vec<u8>, BudgetLease), ServiceError> {
        let path = self.workspace_path(workspace_id, photo_id)?;
        let bytes = lumicraft_io::thumbnail_png(&path)?;
        let lease = self.budget.try_acquire(
            BudgetKind::IpcCopy,
            u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        )?;
        Ok((bytes, lease))
    }

    /// 查档并建立账本：四种结果都必须可区分，且任何一种都不写库（W04）。
    /// 第三个返回值表示本会话是否必须持续封档（不兼容或存档不可用）。
    fn restore_ledger(
        &self,
        session: &Arc<Session>,
        binding: &SourceBinding,
        activation: u64,
    ) -> (EditLedger, ArchiveNote, bool) {
        let extent = session.source.effective_size;
        let kind = session.source.source_kind();
        let baseline = || {
            (
                EditLedger::new(EditDocument::baseline(), 0, kind, extent, activation),
                ArchiveNote::Detached,
                false,
            )
        };
        let Some(archive) = self.archive_handle() else {
            let (ledger, _, _) = baseline();
            return (ledger, ArchiveNote::Detached, false);
        };
        match archive.lookup(binding, kind, extent) {
            Ok(Lookup::Matched(record)) => {
                let doc = record.document.clone();
                (
                    EditLedger::new(doc, record.revision, kind, extent, activation),
                    ArchiveNote::Restored {
                        revision: record.revision,
                    },
                    false,
                )
            }
            Ok(Lookup::Clean) => {
                let (ledger, _, _) = baseline();
                (ledger, ArchiveNote::Fresh, false)
            }
            Ok(Lookup::SourceChanged { other_revisions }) => {
                let (ledger, _, _) = baseline();
                (
                    ledger,
                    ArchiveNote::SourceChanged {
                        records: other_revisions,
                    },
                    false,
                )
            }
            Ok(Lookup::Incompatible(reason)) => {
                let (ledger, _, _) = baseline();
                // 只返回封档决定：准备阶段不得改队列，接纳时再落实。
                (ledger, ArchiveNote::Incompatible(reason), true)
            }
            Err(_) => {
                let (ledger, _, _) = baseline();
                (ledger, ArchiveNote::Detached, true)
            }
        }
    }

    #[must_use]
    pub fn open_info(&self) -> Option<OpenInfo> {
        let state = self.state.lock().ok()?;
        let session = state.session.as_ref()?;
        Some(OpenInfo {
            source_id: session.source.log_label(),
            identity: session.source.identity.as_hex(),
            source_kind: session.source.source_kind(),
            effective_size: session.source.effective_size,
        })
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
        let revision = ledger.revision();
        let document = ledger.confirmed().clone();
        let versions = snapshot.versions.clone();
        drop(state);
        self.enqueue_save_ticket(&binding, revision, &document, &versions);
    }

    /// 用已冻结的票据入队：应用预设后不再从当前会话重取绑定／文档／修订。
    fn enqueue_save_ticket(
        &self,
        binding: &SourceBinding,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) {
        self.queue.enqueue(binding, revision, document, versions);
    }

    /// 发布新视图：核对会话、几何与单调意图号，**只在这里推进视图代次**。
    ///
    /// # Errors
    ///
    /// 没有会话、几何非法或意图号不递增。
    pub fn publish_viewport(
        &self,
        intent: u64,
        viewport: ViewportSignature,
    ) -> Result<PublishedView, ServiceError> {
        if viewport.width == 0
            || viewport.height == 0
            || viewport.width > 16_384
            || viewport.height > 16_384
        {
            return Err(ServiceError::Fault("invalid_viewport"));
        }
        let generation = {
            let mut state = lock(&self.state)?;
            state.session.as_ref().ok_or(ServiceError::NoSession)?;
            if intent <= state.view_intent_high {
                return Err(ServiceError::Stale("view_intent"));
            }
            state.view_intent_high = intent;
            state.view_generation += 1;
            state.published_viewport = Some(viewport);
            state.view_generation
        };
        if let Ok(mut gate) = self.preview.lock() {
            gate.publish_view(generation, viewport);
        }
        Ok(PublishedView {
            intent,
            generation,
            viewport,
        })
    }

    /// 把已接纳的帧封成交给 Tauri 的字节：`IpcCopy` 按实际封包长度预留，
    /// 租约随返回的 [`FramePacket`] 活到调用方交出响应为止。
    ///
    /// # Errors
    ///
    /// 元数据或长度不符，或 IPC 预算拒绝。
    pub fn encode_frame(&self, meta: &FrameMeta, rgba: &[u8]) -> Result<FramePacket, ServiceError> {
        crate::frame::encode_leased(meta, rgba, &self.budget)
    }

    /// 按已发布视图登记一次预览请求：预览本身**不写视图**。
    ///
    /// # Errors
    ///
    /// 没有会话；所引用的代次／视口已被更新的发布取代（`stale_context`）。
    pub fn request_preview_published(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
    ) -> Result<PreviewDecision, ServiceError> {
        let (session, mut snapshot, view, edit) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            if state.view_generation != published.generation
                || state.published_viewport != Some(published.viewport)
            {
                return Err(ServiceError::Stale("stale_context"));
            }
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
                snapshot,
                published.generation,
                ledger.render_generation(),
            )
        };
        let identity = PreviewIdentity {
            source_id: session.source.log_label(),
            view_generation: view,
            viewport: published.viewport,
            edit_generation: edit,
        };
        let inputs = self.prepare_preview_inputs(&identity, seq, &mut snapshot)?;
        let plan = RenderPlan::compile_with_inputs(&snapshot, target, &inputs)?;
        let mut gate = lock(&self.preview)?;
        gate.observe(identity.clone());
        gate.request(
            identity,
            seq,
            plan.plan_id,
            target,
            snapshot,
            inputs,
            None,
            None,
        )
    }

    pub fn bump_view_generation(&self) -> u64 {
        let Ok(mut state) = self.state.lock() else {
            return 0;
        };
        state.view_generation += 1;
        let next = state.view_generation;
        drop(state);
        if let Ok(mut gate) = self.preview.lock() {
            gate.bump_view_generation();
        }
        next
    }

    /// 采纳外部（GUI）的视图代次，作为唯一权威写入服务状态。
    ///
    /// 生产壳每次预览请求前调用：视图切换完全由前端驱动，后端不再自己推进计数，
    /// 否则两份计数失步会让每一帧都被 `accepted=false` 丢弃、画布永远停在旧图。
    /// 直接赋值而非取 max：前端是唯一权威，迟到请求的顺序由序号栅栏单独防御。
    pub fn set_view_generation(&self, generation: u64) {
        if let Ok(mut state) = self.state.lock() {
            state.view_generation = generation;
        }
    }

    /// 当前文档（按观察配方投影）的构图回执：G／O 尺寸、映射参数与构图身份。
    ///
    /// 前端必须先拿到它再发 100% 取片：裁片坐标落在 O 上，G 与源网格在旋转后完全不同；
    /// 回执里的 `composition_id` 同时是帧与映射的对齐锚点（设计 §D4）。
    ///
    /// # Errors
    ///
    /// 没有会话，或文档里的构图角／裁框不能组成合法几何。
    pub fn composition(&self, observation: Observation) -> Result<CompositionWire, ServiceError> {
        let (source, document, generation) = {
            let state = lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let candidate = state.trial.as_ref().map_or_else(
                || ledger.candidate().clone(),
                |trial| trial.document.clone(),
            );
            (
                session.source.effective_size,
                observed_document(&candidate, observation),
                ledger.render_generation(),
            )
        };
        let extent = Extent::new(source.0, source.1);
        let geometry = if document.crop.is_some() {
            FrameGeometry::new(extent, document.framing, document.crop)
        } else {
            FrameGeometry::grid_of(extent, document.framing)
        }
        .map_err(ServiceError::Document)?;
        Ok(CompositionWire::of(&geometry, generation, observation))
    }

    /// 慢绑定接线：先登记上下文与序号，锁外准备，入队边界再原子复核。
    fn prepare_preview_inputs(
        &self,
        identity: &PreviewIdentity,
        seq: u64,
        snapshot: &mut ImagingSnapshot,
    ) -> Result<Vec<Arc<BoundInput>>, ServiceError> {
        let Some(binder) = self.external_binder() else {
            return Ok(Vec::new());
        };
        *snapshot = binder.capture(snapshot);
        {
            let mut gate = lock(&self.preview)?;
            gate.begin_prepare(identity, seq)?;
        }
        let prepared = binder.prepare(&snapshot.external_refs);
        let mut gate = lock(&self.preview)?;
        if !gate.finish_prepare(identity, seq) {
            return Err(ServiceError::Stale("binding_context"));
        }
        prepared
    }

    /// 5.2：登记一次预览请求。视口尺寸是物理像素，DPR 只作诊断，不进编辑快照。
    ///
    /// C04 起预览渲染的是**候选文档**（有活跃草稿时是草稿，否则是确认修订），
    /// 并把该输入冻结进票据；`edit_generation` 用账本的渲染代次而非修订号，
    /// 因此"改了但没提交"的帧也能被后续状态作废。
    ///
    /// # Errors
    ///
    /// 没有会话／快照、目标几何非法或与当前上下文不符。
    pub fn request_preview(
        &self,
        seq: u64,
        viewport: ViewportSignature,
        target: RenderTarget,
    ) -> Result<PreviewDecision, ServiceError> {
        self.request_preview_observed(seq, viewport, target, Observation::After)
    }

    /// 按观察配方登记预览请求。配方只改送显内容，**不改文档、不产生修订、不影响导出**。
    ///
    /// # Errors
    ///
    /// 见 [`Self::request_preview`]。
    pub fn request_preview_observed(
        &self,
        seq: u64,
        viewport: ViewportSignature,
        target: RenderTarget,
        observation: Observation,
    ) -> Result<PreviewDecision, ServiceError> {
        let (session, mut snapshot, view, edit) = {
            let state = lock(&self.state)?;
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
                snapshot,
                state.view_generation,
                ledger.render_generation(),
            )
        };
        let identity = PreviewIdentity {
            source_id: session.source.log_label(),
            view_generation: view,
            viewport,
            edit_generation: edit,
        };
        let inputs = self.prepare_preview_inputs(&identity, seq, &mut snapshot)?;
        let plan = RenderPlan::compile_with_inputs(&snapshot, target, &inputs)?;
        let mut gate = lock(&self.preview)?;
        gate.observe(identity.clone());
        gate.request(
            identity,
            seq,
            plan.plan_id,
            target,
            snapshot,
            inputs,
            None,
            None,
        )
    }

    /// 带构图回执的预览请求：**先核对同代几何，再取票**（C06 T07）。
    ///
    /// 前端拿到 [`Self::composition`] 之后才能算 100% 裁片；这里再核一次，旧尺寸、
    /// 旧代次的请求一律拒绝——不允许拿旧 G／O 去钳新视口，也不允许回一帧旧映射。
    ///
    /// # Errors
    ///
    /// 没有会话、几何或计划非法，或 `compositionId`／`editGeneration` 与当前文档不符。
    pub fn request_preview_composed(
        &self,
        seq: u64,
        published: PublishedView,
        target: RenderTarget,
        observation: Observation,
        composition_id: &str,
        edit_generation: u64,
    ) -> Result<PreviewDecision, ServiceError> {
        let current = self.composition(observation)?;
        if current.composition_id != composition_id || current.edit_generation != edit_generation {
            return Err(ServiceError::Stale("composition"));
        }
        self.request_preview_published(seq, published, target, observation)
    }

    /// 执行一张预览票。可由调用方放到后台线程；不持状态锁。
    ///
    /// # Errors
    ///
    /// 上下文已变、计划身份不符、解码／执行／预算失败。
    pub fn execute_preview(&self, task: &PreviewTask) -> Result<PreviewFrame, ServiceError> {
        let session = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            if session.source.log_label() != task.identity.source_id {
                return Err(ServiceError::Stale("preview_context"));
            }
            session
        };
        self.faults.pause(FaultPoint::BeforeExecute);
        let bytes = session.verified()?;
        // 被新请求取代时不再白算：块之间与修补候选之间都可中止。
        let superseded = || lock(&self.preview).is_ok_and(|gate| gate.is_superseded(task));
        let delivered = self.render(
            &session.source,
            &bytes,
            &task.snapshot,
            task.target,
            &task.plan_id,
            &task.inputs,
            Some(&superseded),
            task.analysis_binding.as_ref(),
        )?;
        // 先在**分配之前**按实际交付尺寸申请帧租约，再转 sRGB8；
        // 租约放进帧里，随最后一个持有者释放。
        let expected = u64::from(delivered.width())
            .checked_mul(u64::from(delivered.height()))
            .and_then(|pixels| pixels.checked_mul(4))
            .ok_or(ServiceError::Fault("frame_size_overflow"))?;
        let lease = self
            .budget
            .try_acquire(BudgetKind::PreviewFrame, expected)?;
        let pixels = to_srgb8(&delivered, lumicraft_io::AlphaHandling::Keep);
        drop(delivered);
        if u64::try_from(pixels.rgba.len()).unwrap_or(u64::MAX) != expected {
            return Err(ServiceError::Fault("frame_length"));
        }
        Ok(PreviewFrame {
            token: task.token,
            seq: task.seq,
            identity: task.identity.clone(),
            plan_id: task.plan_id.clone(),
            pixels,
            lease: Some(std::sync::Arc::new(lease)),
        })
    }

    /// 把执行结果交回状态机。**只有当前在途票**能改变画布。
    #[must_use]
    pub fn complete_preview(
        &self,
        token: u64,
        outcome: Result<PreviewFrame, ServiceError>,
    ) -> PreviewCompletion {
        let generation = lock(&self.state).map_or(0, |state| state.analysis.generation);
        match lock(&self.preview) {
            Ok(mut gate) => gate.complete(token, outcome, generation),
            Err(_) => PreviewCompletion {
                events: vec![preview::PreviewEvent::Discarded {
                    token,
                    reason: preview::RejectReason::UnknownToken,
                }],
            },
        }
    }

    /// 5.3：提交一次单张导出。只接受当前已提交快照；第二项明确忙。
    ///
    /// # Errors
    ///
    /// 没有快照、传入的不是已提交值、目标格式不受支持或计划编译失败。
    pub fn submit_export(&self, spec: ExportSpec) -> Result<ExportStart, ServiceError> {
        // 接纳点一次性取会话与确认快照：分两次从可变状态读，换图正好插在中间就会把 A 的
        // 内容绑到 B 的重验路径上（设计 §1）。
        let (session, snapshot) = {
            let state = lock(&self.state)?;
            let session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
            (
                session,
                state.committed.clone().ok_or(ServiceError::NotCommitted)?,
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
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full)?;
        let mut gate = lock(&self.export)?;
        match gate.submit(spec, session.source.clone(), session.path.clone()) {
            ExportStart::Accepted(mut task) => {
                task.plan_id.clone_from(&plan.plan_id);
                gate.bind_plan(task.id, plan.plan_id);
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

    /// 在一次导出任务里执行：重验源 → 渲染 → 编码 → 原子发布。
    ///
    /// 草稿／视图／新快照在此之后怎么变都不影响这个任务：它消费的是入场时冻结的
    /// [`ExportSpec`]，不是服务的当前状态。
    ///
    /// # Errors
    ///
    /// 来源变化、取消、预算、编码或发布失败。
    pub fn run_export(&self, id: u64) -> Result<ExportResult, ServiceError> {
        let task = {
            let gate = lock(&self.export)?;
            gate.in_flight()
                .filter(|t| t.id == id)
                .cloned()
                .ok_or(ServiceError::Stale("export_task"))?
        };
        let result = self.export_inner(&task);
        lock(&self.export)?.finish(id);
        result
    }

    fn export_inner(&self, task: &ExportTask) -> Result<ExportResult, ServiceError> {
        if task.spec.snapshot.source.as_hex() != task.source.identity.as_hex() {
            return Err(ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Identity,
                lumicraft_io::IoErrorCode::SourceChanged,
            )));
        }
        self.faults.pause(FaultPoint::BeforeVerify);
        self.require_not_cancelled(task)?;
        // 执行前重开并核对：缓存命中也不能绕过这一步（V03）。
        let _identity = self.trace.timed(
            "identity",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        let verified = reopen_and_verify(
            &task.path,
            task.source.identity,
            self.budget.config().max_source_bytes,
        )?;
        self.faults.pause(FaultPoint::BeforeExecute);
        self.require_not_cancelled(task)?;
        let plan = RenderPlan::compile(&task.spec.snapshot, RenderTarget::Full)?;
        if plan.plan_id != task.plan_id {
            return Err(ServiceError::Stale("plan"));
        }
        let working = self.working_for(&task.source, &verified, &plan)?;
        let (width, height) = Self::frame_size(&plan, &working.image)?;
        // 导出侧的中止判据：取消标志由导出门禁持有，取一次即可，不在带循环里加锁。
        let cancel_flag = lock(&self.export)?.cancel_flag().clone();
        let cancel = || cancel_flag.load(Ordering::SeqCst);
        // 一次整张导出只有一份点决策表：各带的供体与评分结果必须相同。
        let stages =
            SourceStages::of(&plan, &working.image).map(|stages| stages.with_cancel(&cancel));
        // 有活跃 C08 算子时，租约覆盖整个导出带循环（设计 D3）。
        let band_temp = Self::band_temp_bytes(width)?;
        let _scratch = self.lease_source_scratch(&plan, stages.as_ref(), band_temp)?;
        let _output = self.trace.timed(
            "output",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        let _encode = self.trace.timed(
            "encode",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        let _slot = self.budget.try_acquire(BudgetKind::ExportSlot, 1)?;
        let faults = self.faults.file_fault();
        let mut journal = OutcomeJournal::new();
        let mut target_file = Staged::stage(&task.spec.target, &format!("export{}", task.id))?;
        let written = match task.spec.format {
            OutputFormat::Png => self.write_png_export(
                &plan,
                &working.image,
                (width, height),
                &mut target_file,
                faults,
                stages.as_ref(),
            ),
            OutputFormat::Jpeg => self.write_jpeg_export(
                &plan,
                &working.image,
                (width, height),
                &mut target_file,
                faults,
                stages.as_ref(),
            ),
        };
        let _written = match written {
            Ok(bytes) => bytes,
            Err(e) => {
                let _ = journal.record(TerminalState::Failed("write"));
                return Err(e);
            }
        };
        self.faults.pause(FaultPoint::BeforePublish);
        if self.cancelled(task) {
            target_file.cancel(&mut journal)?;
            return Err(ServiceError::Cancelled("export"));
        }
        let _publish = self.trace.timed(
            "publish",
            TraceContext::source(task.source.log_label()).with_task(task.id),
        );
        let written = target_file.publish(&faults, &mut journal)?;
        lock(&self.export)?.mark_published(task.id);
        self.faults.pause(FaultPoint::AfterPublish);
        Ok(ExportResult {
            task_id: task.id,
            plan_id: task.plan_id.clone(),
            source_label: task.source.log_label(),
            published: task.spec.target.clone(),
            bytes: written,
            terminal: TerminalState::Published,
        })
    }

    /// 从冻结票执行一件成片：单张旧入口与 C11 批次共用这一条路。
    ///
    /// 先重验原片（缓存命中也不绕过），按票的规格编译并核对计划，再按 Full 行带或
    /// 有租约的 Fit 输出编码，最后由 `Staged` 原子发布。票之外的当前会话状态一概不读。
    ///
    /// # Errors
    ///
    /// 源变化、取消、预算、计划不符、编码或发布失败。
    pub fn execute_frozen(
        &self,
        frozen: &FrozenExport,
        cancel: &AtomicBool,
    ) -> Result<ExportResult, ServiceError> {
        if frozen.snapshot.source.as_hex() != frozen.source.identity.as_hex() {
            return Err(ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Identity,
                lumicraft_io::IoErrorCode::SourceChanged,
            )));
        }
        if cancel.load(Ordering::SeqCst) {
            return Err(ServiceError::Cancelled("export"));
        }
        let verified = reopen_and_verify(
            &frozen.path,
            frozen.source.identity,
            self.budget.config().max_source_bytes,
        )?;
        let target = frozen.size.render_target();
        let plan = RenderPlan::compile_with_inputs(&frozen.snapshot, target, &frozen.inputs)?;
        if plan.plan_id != frozen.plan_id {
            return Err(ServiceError::Stale("plan"));
        }
        let working = self.working_for(&frozen.source, &verified, &plan)?;
        let full = Self::frame_size(&plan, &working.image)?;
        if same_file(&frozen.target, &frozen.path) {
            return Err(ServiceError::Fault("target_is_source"));
        }
        let _slot = self.budget.try_acquire(BudgetKind::ExportSlot, 1)?;
        let faults = self.faults.file_fault();
        let mut staged = Staged::stage(&frozen.target, "frozen")?;
        let stop_now = || cancel.load(Ordering::SeqCst);
        match frozen.size {
            OutputSize::Original => {
                let source_stages = SourceStages::of(&plan, &working.image)
                    .map(|stages| stages.with_cancel(&stop_now));
                let temp = Self::band_temp_bytes(full.0)?;
                let _scratch = self.lease_source_scratch(&plan, source_stages.as_ref(), temp)?;
                match frozen.format {
                    OutputFormat::Png => self.write_png_export(
                        &plan,
                        &working.image,
                        full,
                        &mut staged,
                        faults,
                        source_stages.as_ref(),
                    )?,
                    OutputFormat::Jpeg => self.write_jpeg_export(
                        &plan,
                        &working.image,
                        full,
                        &mut staged,
                        faults,
                        source_stages.as_ref(),
                    )?,
                };
            }
            OutputSize::Fit2048 => {
                let temp = lumicraft_core::target_temp_bytes(&plan.target, full)
                    .map_err(ServiceError::Exec)?;
                let source_stages = SourceStages::of(&plan, &working.image)
                    .map(|stages| stages.with_cancel(&stop_now));
                let _scratch = self.lease_source_scratch(&plan, source_stages.as_ref(), temp)?;
                let image = lumicraft_core::execute_plan_with_stages(
                    &plan,
                    &working.image,
                    self.budget.config().max_pixels,
                    source_stages.as_ref(),
                )?;
                let srgb = lumicraft_io::to_srgb8(&image, frozen.format.alpha());
                let encoded = match frozen.format {
                    OutputFormat::Png => lumicraft_io::encode_png(&srgb)?,
                    OutputFormat::Jpeg => lumicraft_io::encode_jpeg(&srgb)?,
                };
                let len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
                let _encode = self.budget.try_acquire(BudgetKind::Encode, len)?;
                staged.write(&encoded, &faults)?;
            }
        }
        if cancel.load(Ordering::SeqCst) {
            let mut journal = OutcomeJournal::new();
            staged.cancel(&mut journal)?;
            return Err(ServiceError::Cancelled("export"));
        }
        let mut journal = OutcomeJournal::new();
        let bytes = staged.publish(&faults, &mut journal)?;
        Ok(ExportResult {
            task_id: 0,
            plan_id: plan.plan_id,
            source_label: frozen.source.log_label(),
            published: frozen.target.clone(),
            bytes,
            terminal: TerminalState::Published,
        })
    }

    /// 成片网格尺寸：随构图角变化（转 90° 后宽高互换，细转后按 G 的裁框）。
    ///
    /// 几何不合法时**报错而不是退回源尺寸**：退回会把错误构图静默写成一张猜出来的图。
    fn frame_size(
        plan: &RenderPlan,
        working: &lumicraft_core::WorkingImage,
    ) -> Result<(u32, u32), ServiceError> {
        let source = lumicraft_core::Extent::new(working.width(), working.height());
        let extent = plan.output_extent(source)?;
        Ok((extent.width, extent.height))
    }

    /// 生产 Full 的行带高度：每带不超过 4 MiB 的 `RGBAf32` 行。
    fn band_rows(width: u32) -> u32 {
        let row_bytes = u64::from(width).saturating_mul(16).max(1);
        let rows = (4 * 1024 * 1024 / row_bytes).clamp(1, 1024);
        u32::try_from(rows).unwrap_or(1)
    }

    /// 单带输出的临时量上界（字节）：带内浮点图 ＋ sRGB8 缓冲。
    fn band_temp_bytes(width: u32) -> Result<u64, ServiceError> {
        let rows = u64::from(Self::band_rows(width));
        let pixels = u64::from(width)
            .checked_mul(rows)
            .ok_or(ServiceError::Budget("work_overflow"))?;
        pixels
            .checked_mul(16 + 4)
            .ok_or(ServiceError::Budget("work_overflow"))
    }

    /// 成片网格是否全不透明：PNG 用它预判 RGB／RGBA 颜色类型。
    ///
    /// 有构图角时一律按 RGBA 写出：旧的源网格轴对齐扫描不能证明 G 的区域完全不透明
    /// （细转的角落可能落在源四边形之外），零旋转才保留扫描与 RGB 快路（设计 §D4）。
    fn frame_is_opaque(plan: &RenderPlan, working: &lumicraft_core::WorkingImage) -> bool {
        if !plan.framing().is_neutral() {
            return false;
        }
        let (x0, y0, width, height) = match plan.crop() {
            Some(crop) => (crop.x, crop.y, crop.width, crop.height),
            None => (0, 0, working.width(), working.height()),
        };
        for y in y0..y0 + height {
            for x in x0..x0 + width {
                if working.pixel(x, y).map(|px| px[3]) != Some(1.0) {
                    return false;
                }
            }
        }
        true
    }

    /// 分带把成片填进紧凑 RGB8（JPEG 用，不先建整幅 RGBA8）。
    fn frame_rgb8(
        plan: &RenderPlan,
        working: &lumicraft_core::WorkingImage,
        size: (u32, u32),
        stages: Option<&SourceStages<'_>>,
    ) -> Result<Vec<u8>, ServiceError> {
        let (width, height) = size;
        let bytes = usize::try_from(u64::from(width) * u64::from(height) * 3)
            .map_err(|_| ServiceError::Budget("encode_overflow"))?;
        let mut rgb = Vec::with_capacity(bytes);
        let band = Self::band_rows(width);
        let mut y = 0u32;
        while y < height {
            let rows = band.min(height - y);
            let band_image = execute_full_band_with_stages(plan, working, y, rows, stages)?;
            let srgb = to_srgb8(
                &band_image,
                lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
            );
            for px in srgb.rgba.chunks(SAMPLES) {
                rgb.extend_from_slice(&px[..3]);
            }
            y += rows;
        }
        Ok(rgb)
    }

    /// 分带把 Full 直接写成 PNG 流：不物化整幅 RGBA8、filtered 向量或整段 IDAT。
    fn stream_png(
        plan: &RenderPlan,
        working: &lumicraft_core::WorkingImage,
        size: (u32, u32),
        opaque: bool,
        writer: &mut dyn std::io::Write,
        stages: Option<&SourceStages<'_>>,
    ) -> Result<(), ServiceError> {
        let (width, height) = size;
        let mut png = lumicraft_io::PngRowWriter::new(writer, width, height, opaque)?;
        let channels = png.channels();
        let band = Self::band_rows(width);
        let mut row = Vec::new();
        let mut y = 0u32;
        while y < height {
            let rows = band.min(height - y);
            let band_image = execute_full_band_with_stages(plan, working, y, rows, stages)?;
            let srgb = to_srgb8(&band_image, lumicraft_io::AlphaHandling::Keep);
            let row_rgba = usize::try_from(u64::from(width) * 4)
                .map_err(|_| ServiceError::Budget("encode_overflow"))?;
            for band_row in 0..rows {
                let start = band_row as usize * row_rgba;
                row.clear();
                for px in srgb.rgba[start..start + row_rgba].chunks(SAMPLES) {
                    if channels == 3 {
                        row.extend_from_slice(&px[..3]);
                    } else {
                        row.extend_from_slice(px);
                    }
                }
                png.write_row(&row)?;
            }
            y += rows;
        }
        png.finish()?;
        Ok(())
    }

    fn write_png_export(
        &self,
        plan: &RenderPlan,
        working: &lumicraft_core::WorkingImage,
        size: (u32, u32),
        target_file: &mut Staged,
        faults: lumicraft_io::Faults,
        stages: Option<&SourceStages<'_>>,
    ) -> Result<u64, ServiceError> {
        let opaque = Self::frame_is_opaque(plan, working);
        let _encode_lease = self
            .budget
            .try_acquire(BudgetKind::Encode, lumicraft_io::PNG_STREAM_BYTES)?;
        let mut failure: Option<ServiceError> = None;
        let result = target_file.write_with(&faults, |writer| {
            match Self::stream_png(plan, working, size, opaque, writer, stages) {
                Ok(()) => Ok(()),
                Err(error) => {
                    failure = Some(error);
                    Err(lumicraft_io::IoError::new(
                        lumicraft_io::Stage::Encode,
                        lumicraft_io::IoErrorCode::EncodeFailed,
                    ))
                }
            }
        });
        match result {
            Ok(bytes) => Ok(bytes),
            Err(error) => Err(failure.unwrap_or_else(|| error.into())),
        }
    }

    fn write_jpeg_export(
        &self,
        plan: &RenderPlan,
        working: &lumicraft_core::WorkingImage,
        size: (u32, u32),
        target_file: &mut Staged,
        faults: lumicraft_io::Faults,
        stages: Option<&SourceStages<'_>>,
    ) -> Result<u64, ServiceError> {
        let (width, height) = size;
        let rgb_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|pixels| pixels.checked_mul(3))
            .ok_or(ServiceError::Budget("encode_overflow"))?;
        let _rgb_lease = self.budget.try_acquire(BudgetKind::Encode, rgb_bytes)?;
        let rgb = Self::frame_rgb8(plan, working, size, stages)?;
        let encoded = lumicraft_io::encode_jpeg_rgb(width, height, &rgb)?;
        drop(rgb);
        let encoded_len = u64::try_from(encoded.len()).unwrap_or(u64::MAX);
        let _encoded_lease = self.budget.try_acquire(BudgetKind::Encode, encoded_len)?;
        target_file.write(&encoded, &faults)?;
        Ok(encoded_len)
    }

    fn require_not_cancelled(&self, task: &ExportTask) -> Result<(), ServiceError> {
        if self.cancelled(task) {
            Err(ServiceError::Cancelled("export"))
        } else {
            Ok(())
        }
    }

    fn cancelled(&self, task: &ExportTask) -> bool {
        let flag = match lock(&self.export) {
            Ok(gate) => Arc::clone(gate.cancel_flag()),
            Err(_) => return false,
        };
        let _ = task;
        flag.load(std::sync::atomic::Ordering::SeqCst)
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
    ) -> Result<lumicraft_core::WorkingImage, ServiceError> {
        let plan = match analysis {
            Some(binding) => RenderPlan::compile_with_analysis(
                snapshot,
                target,
                inputs,
                binding.coverage.request(),
                binding,
            )?,
            None => RenderPlan::compile_with_inputs(snapshot, target, inputs)?,
        };
        if !expected_plan.is_empty() && plan.plan_id != expected_plan {
            return Err(ServiceError::Stale("plan"));
        }
        let working = self.working_for(source, bytes, &plan)?;
        let ctx = TraceContext::source(session_label(source));
        let _span = self.trace.timed("execute", ctx);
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
        // 计划里带着裁剪与局部渐变：预览与导出都从同一份 RenderPlan 取值执行
        Ok(execute_plan_with_stages(
            &plan,
            &working.image,
            self.budget.config().max_pixels,
            stages.as_ref(),
        )?)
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

    fn working_for(
        &self,
        source: &SourceRef,
        bytes: &VerifiedBytes,
        plan: &RenderPlan,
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
        // 先做一次短期租约：预算不够时在分配之前就失败；缓存条目会另行长期持有。
        let decode_samples = match samples {
            Some(bytes) => Some(self.budget.try_acquire(BudgetKind::Work, bytes)?),
            None => None,
        };
        drop(self.budget.try_acquire(BudgetKind::Work, needed)?);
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
        // 原生样本已随解码释放，租约交回；浮点图由缓存条目接管
        drop(decode_samples);
        lock(&self.cache)?.insert(&key, image)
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
        *slot = Some(archive);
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
        if self.queue.retry().is_some() {
            return Ok(());
        }
        // 失败记录被"明确放弃"清空后，界面上仍是「未保存」：按当前确认值重新入队一次，
        // 否则重试按钮永远无处可试（设计 §2「失败可重试」）。
        let confirmed = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.ledger.as_ref().map(EditLedger::revision));
        let Some(revision) = confirmed else {
            return Err(ServiceError::Stale("nothing_to_retry"));
        };
        if self
            .queue
            .saved_revision()
            .is_some_and(|saved| saved >= revision)
        {
            return Err(ServiceError::Stale("nothing_to_retry"));
        }
        self.enqueue_save();
        if self.queue.pending_count() == 0 && self.queue.in_flight_revision().is_none() {
            return Err(ServiceError::Stale("nothing_to_retry"));
        }
        Ok(())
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

    #[must_use]
    pub fn budget_snapshot(&self) -> BudgetSnapshot {
        self.budget.snapshot()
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

/// 存档查档结论对应的已保存修订（用于队列初始状态）。
fn state_persisted(note: &ArchiveNote) -> Option<u64> {
    match note {
        ArchiveNote::Restored { revision } => Some(*revision),
        _ => None,
    }
}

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
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::cast_possible_truncation,
        clippy::manual_let_else,
        clippy::match_wildcard_for_single_variants,
        clippy::trivially_copy_pass_by_ref
    )]

    use super::*;
    use lumicraft_io::Faults;
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    fn png_2x2(rgba: &[u8; 4]) -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.write_all(&2u32.to_be_bytes()).unwrap();
        ihdr.write_all(&2u32.to_be_bytes()).unwrap();
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut raw = Vec::new();
        for _ in 0..2 {
            raw.push(0u8);
            raw.extend_from_slice(rgba);
            raw.extend_from_slice(rgba);
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        for (tag, body) in [
            (&b"IHDR"[..], &ihdr[..]),
            (&b"IDAT"[..], &compress(&raw)[..]),
            (&b"IEND"[..], &[][..]),
        ] {
            let mut chunk = Vec::new();
            chunk.extend_from_slice(&(body.len() as u32).to_be_bytes());
            chunk.extend_from_slice(tag);
            chunk.extend_from_slice(body);
            let crc = crc32(tag, body);
            chunk.extend_from_slice(&crc.to_be_bytes());
            out.extend_from_slice(&chunk);
        }
        out
    }

    fn compress(raw: &[u8]) -> Vec<u8> {
        use flate2::write::ZlibEncoder;
        let mut e = ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        e.write_all(raw).unwrap();
        e.finish().unwrap()
    }

    fn crc32(tag: &[u8], body: &[u8]) -> u32 {
        let mut h = 0xFFFF_FFFFu32;
        for b in tag.iter().chain(body.iter()) {
            h ^= u32::from(*b);
            for _ in 0..8 {
                h = (h >> 1) ^ (0xEDB8_8320 & (h & 1).wrapping_neg());
            }
        }
        !h
    }

    static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    fn dir(tag: &str) -> PathBuf {
        let n = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!(
            "lumicraft-service-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn open_service(rgba: &[u8; 4]) -> (PathBuf, EditorService) {
        let d = dir("open");
        let path = d.join("source.png");
        std::fs::write(&path, png_2x2(rgba)).unwrap();
        let service = EditorService::new();
        service.open(&path).unwrap();
        (d, service)
    }

    fn viewport() -> ViewportSignature {
        ViewportSignature {
            width: 4,
            height: 4,
            dpr_milli: 2000,
            pan_x: 0,
            pan_y: 0,
        }
    }

    fn first_frame(service: &EditorService, seq: u64) -> PreviewFrame {
        let decision = service
            .request_preview(
                seq,
                viewport(),
                RenderTarget::Fit {
                    width: 4,
                    height: 4,
                },
            )
            .unwrap();
        let task = match decision {
            PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
        };
        let frame = service.execute_preview(&task).unwrap();
        let _ = service.complete_preview(task.token, Ok(frame.clone()));
        frame
    }

    /// 任意尺寸、每像素不同的 PNG：细转取样要靠它看插值，而不是均匀场。
    fn png_rgba(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.write_all(&width.to_be_bytes()).unwrap();
        ihdr.write_all(&height.to_be_bytes()).unwrap();
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut raw = Vec::new();
        for y in 0..height as usize {
            raw.push(0u8);
            for x in 0..width as usize {
                raw.extend_from_slice(&pixels[y * width as usize + x]);
            }
        }
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        for (tag, body) in [
            (&b"IHDR"[..], &ihdr[..]),
            (&b"IDAT"[..], &compress(&raw)[..]),
            (&b"IEND"[..], &[][..]),
        ] {
            let mut chunk = Vec::new();
            chunk.extend_from_slice(&(body.len() as u32).to_be_bytes());
            chunk.extend_from_slice(tag);
            chunk.extend_from_slice(body);
            let crc = crc32(tag, body);
            chunk.extend_from_slice(&crc.to_be_bytes());
            out.extend_from_slice(&chunk);
        }
        out
    }

    #[test]
    fn fine_rotation_export_matches_preview_and_uses_rgba() {
        // 3×3 每像素不同色；细转 20° 后裁到内接框，预览与导出必须逐像素一致
        let d = dir("rotated");
        let path = d.join("source.png");
        let pixels: Vec<[u8; 4]> = (0..9u8).map(|i| [i * 25, 90, 200 - i * 10, 255]).collect();
        std::fs::write(&path, png_rgba(3, 3, &pixels)).unwrap();
        let service = EditorService::new();
        service.open(&path).unwrap();

        let framing = lumicraft_core::Framing {
            quarter_turns: 0,
            angle_tenths: 200,
        };
        let viewer =
            lumicraft_core::FrameGeometry::grid_of(lumicraft_core::Extent::new(3, 3), framing)
                .unwrap();
        let grid = viewer.grid();
        let crop = lumicraft_core::fit_crop(
            &viewer,
            lumicraft_core::CropRect::full(grid.width, grid.height),
            None,
        )
        .unwrap();
        let token = service.begin_gesture().unwrap();
        service
            .draft_apply(
                token,
                &[EditPatch::Framing(framing), EditPatch::Crop(Some(crop))],
            )
            .unwrap();
        service.draft_commit(token).unwrap();
        let snapshot = service.commit().unwrap();
        assert_eq!(snapshot.framing, framing);
        assert_eq!(snapshot.crop, Some(crop));

        // 预览按同一个快照交付：尺寸就是裁框尺寸
        let frame = first_frame(&service, 1);
        assert_eq!(
            (frame.pixels.width, frame.pixels.height),
            (crop.width, crop.height)
        );

        let target = d.join("rotated.png");
        let task = match service
            .submit_export(ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: target.clone(),
            })
            .unwrap()
        {
            ExportStart::Accepted(t) => t,
            _ => panic!("首个导出必须接纳"),
        };
        service.run_export(task.id).unwrap();
        let bytes = std::fs::read(&target).unwrap();
        // IHDR：8 字节签名 + 4 长度 + 4 类型 + 4 宽 + 4 高 + 1 位深，下一字节是颜色类型
        assert_eq!(bytes[25], 6, "有构图角时 PNG 必须用 RGBA，不能走 RGB 快路");
        let reopened = image::open(&target).unwrap().to_rgba8();
        assert_eq!(
            (reopened.width(), reopened.height()),
            (crop.width, crop.height)
        );
        assert_eq!(
            reopened.as_raw(),
            &frame.pixels.rgba,
            "同一确认快照的预览与导出必须逐像素一致"
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn composition_reports_rotated_grid_and_the_crop_per_observation() {
        let (d, service) = open_service(&[64, 96, 128, 255]);
        // 先转 90°：G 与源网格宽高互换，零细转允许缺裁框（O 就等于 G）
        let token = service.begin_gesture().unwrap();
        service
            .draft_apply(
                token,
                &[EditPatch::Framing(lumicraft_core::Framing {
                    quarter_turns: 1,
                    angle_tenths: 0,
                })],
            )
            .unwrap();
        service.draft_commit(token).unwrap();
        let after = service.composition(Observation::After).unwrap();
        assert_eq!((after.source.width, after.source.height), (2, 2));
        assert_eq!((after.grid.width, after.grid.height), (2, 2));
        assert_eq!((after.output.width, after.output.height), (2, 2));
        assert_eq!(after.framing.quarter_turns, 1);

        // 再加细转与裁框：O 是裁框、G 是 ceil 边界框，工具视图看整个 G
        let framing = lumicraft_core::Framing {
            quarter_turns: 1,
            angle_tenths: 200,
        };
        let viewer =
            lumicraft_core::FrameGeometry::grid_of(lumicraft_core::Extent::new(2, 2), framing)
                .unwrap();
        let grid = viewer.grid();
        let crop = lumicraft_core::fit_crop(
            &viewer,
            lumicraft_core::CropRect::full(grid.width, grid.height),
            None,
        )
        .unwrap();
        let token = service.begin_gesture().unwrap();
        service
            .draft_apply(
                token,
                &[EditPatch::Framing(framing), EditPatch::Crop(Some(crop))],
            )
            .unwrap();
        service.draft_commit(token).unwrap();

        let after = service.composition(Observation::After).unwrap();
        let crop_view = service.composition(Observation::CropTool).unwrap();
        assert_eq!(
            (after.output.width, after.output.height),
            (crop.width, crop.height),
            "成片尺寸就是裁框"
        );
        assert_eq!(
            (crop_view.output.width, crop_view.output.height),
            (after.grid.width, after.grid.height),
            "工具视图看的是整个 G"
        );
        assert_eq!(crop_view.crop, None);
        assert_ne!(
            crop_view.composition_id, after.composition_id,
            "不同几何必须有不同的构图身份"
        );
        // 「前」保留构图：几何与「后」一致，只有颜色与局部不同
        let before = service.composition(Observation::Before).unwrap();
        assert_eq!(before.composition_id, after.composition_id);
        assert_eq!(before.edit_generation, after.edit_generation);
        // 四角是源四边形在 G 里的位置，顺时针且有限
        for corner in after.quad {
            assert!(corner[0].is_finite() && corner[1].is_finite());
        }
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn preview_with_a_stale_composition_is_refused_before_it_renders() {
        let (d, service) = open_service(&[64, 96, 128, 255]);
        let published = service.publish_viewport(1, viewport()).unwrap();
        let geometry = service.composition(Observation::After).unwrap();
        let target = RenderTarget::Fit {
            width: 4,
            height: 4,
        };
        // 同代几何：接纳
        assert!(matches!(
            service.request_preview_composed(
                1,
                published,
                target,
                Observation::After,
                &geometry.composition_id,
                geometry.edit_generation,
            ),
            Ok(PreviewDecision::Start(_))
        ));
        // 改构图（但还没重新取几何）：旧身份必须被拒，而不是拿旧尺寸钳新视口
        let token = service.begin_gesture().unwrap();
        service
            .draft_apply(
                token,
                &[EditPatch::Framing(lumicraft_core::Framing {
                    quarter_turns: 1,
                    angle_tenths: 0,
                })],
            )
            .unwrap();
        service.draft_commit(token).unwrap();
        assert_eq!(
            service.request_preview_composed(
                2,
                published,
                target,
                Observation::After,
                &geometry.composition_id,
                geometry.edit_generation,
            ),
            Err(ServiceError::Stale("composition"))
        );
        // 取到新几何后可以开跑
        let fresh = service.composition(Observation::After).unwrap();
        // 上一张票仍在飞，新请求进待处理槽也算接纳
        assert!(matches!(
            service.request_preview_composed(
                3,
                published,
                target,
                Observation::After,
                &fresh.composition_id,
                fresh.edit_generation,
            ),
            Ok(PreviewDecision::Start(_) | PreviewDecision::Queue(_))
        ));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn switching_source_invalidates_the_previous_geometry() {
        let (d, service) = open_service(&[64, 96, 128, 255]);
        let published = service.publish_viewport(1, viewport()).unwrap();
        let old = service.composition(Observation::After).unwrap();
        // 另开一张不同尺寸的图：构图身份与编辑代次都不再属于旧文档
        let other = d.join("other.png");
        let pixels: Vec<[u8; 4]> = (0..12).map(|i| [i * 10, 20, 30, 255]).collect();
        std::fs::write(&other, png_rgba(4, 3, &pixels)).unwrap();
        service.open(&other).unwrap();
        let fresh = service.composition(Observation::After).unwrap();
        assert_ne!(fresh.composition_id, old.composition_id);
        assert_eq!(
            service.request_preview_composed(
                1,
                published,
                RenderTarget::Fit {
                    width: 4,
                    height: 4
                },
                Observation::After,
                &old.composition_id,
                old.edit_generation,
            ),
            Err(ServiceError::Stale("composition"))
        );
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn open_preview_commit_export_closed_loop() {
        let (d, service) = open_service(&[64, 96, 128, 255]);
        service
            .set_param("exposure.ev", ParamValue::F32(1.0))
            .unwrap();
        let snapshot = service.commit().unwrap();
        let decision = service
            .request_preview(
                1,
                viewport(),
                RenderTarget::Fit {
                    width: 4,
                    height: 4,
                },
            )
            .unwrap();
        let PreviewDecision::Start(task) = decision else {
            panic!("首个预览请求必须开跑")
        };
        let frame = service.execute_preview(&task).unwrap();
        assert_eq!(
            (frame.pixels.width, frame.pixels.height),
            (2, 2),
            "只缩不放"
        );
        let accepted = service.complete_preview(task.token, Ok(frame));
        assert!(
            accepted
                .events
                .iter()
                .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
        );

        let target = d.join("out.png");
        let spec = ExportSpec {
            snapshot,
            format: OutputFormat::Png,
            target: target.clone(),
        };
        let task = match service.submit_export(spec).unwrap() {
            ExportStart::Accepted(t) => t,
            _ => panic!("首个导出必须接纳"),
        };
        let result = service.run_export(task.id).unwrap();
        assert_eq!(result.published, target);
        assert_eq!(result.terminal, TerminalState::Published);
        let reopened = image::open(&target).unwrap().to_rgba8();
        assert_eq!((reopened.width(), reopened.height()), (2, 2));
        let got = reopened.get_pixel(1, 1).0;
        assert_eq!(got[3], 255, "PNG 保留 alpha");
        assert!(got[0] > 64, "+1EV 必须真的变亮");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn export_freezes_committed_snapshot_and_rejects_second() {
        let (d, service) = open_service(&[40, 60, 80, 255]);
        let a = service.commit().unwrap();
        let first = d.join("a.png");
        let task = match service
            .submit_export(ExportSpec {
                snapshot: a.clone(),
                format: OutputFormat::Png,
                target: first.clone(),
            })
            .unwrap()
        {
            ExportStart::Accepted(t) => t,
            _ => panic!(),
        };
        assert_eq!(
            service.submit_export(ExportSpec {
                snapshot: a.clone(),
                format: OutputFormat::Png,
                target: d.join("b.png"),
            }),
            Ok(ExportStart::Busy)
        );
        // 执行前改草稿并提交 B；在途任务仍只能用 A
        service
            .set_param("exposure.ev", ParamValue::F32(2.0))
            .unwrap();
        let b = service.commit().unwrap();
        assert_ne!(a.imaging_id(), b.imaging_id());
        service.run_export(task.id).unwrap();
        let second = d.join("c.png");
        let task_b = match service
            .submit_export(ExportSpec {
                snapshot: b,
                format: OutputFormat::Png,
                target: second.clone(),
            })
            .unwrap()
        {
            ExportStart::Accepted(t) => t,
            _ => panic!(),
        };
        service.run_export(task_b.id).unwrap();
        let a_bytes = std::fs::read(&first).unwrap();
        let b_bytes = std::fs::read(&second).unwrap();
        assert_ne!(a_bytes, b_bytes, "+2EV 的 B 必须与 A 不同");
        let reopened = image::open(&first).unwrap().to_rgba8();
        assert!(
            reopened.get_pixel(0, 0).0[0] < 200,
            "第一次导出的是 A 而非 B"
        );
        assert!(!d.join("b.png").exists(), "忙任务不该产出第二个成片");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn export_reverifies_source_before_execution() {
        let (d, service) = open_service(&[30, 50, 70, 255]);
        let snapshot = service.commit().unwrap();
        let target = d.join("out.png");
        let task = match service
            .submit_export(ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: target.clone(),
            })
            .unwrap()
        {
            ExportStart::Accepted(t) => t,
            _ => panic!(),
        };
        let source = d.join("source.png");
        std::fs::write(&source, png_2x2(&[90, 90, 90, 255])).unwrap();
        let err = service.run_export(task.id).unwrap_err();
        assert_eq!(err.stable_code(), "io.identity.source_changed");
        assert!(!target.exists(), "源变了不得发布成片");
        assert!(!service.export_busy(), "失败后忙状态必须释放");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn cache_hit_eviction_and_version_override() {
        let (_d, service) = open_service(&[11, 22, 33, 255]);
        let snapshot = service.commit().unwrap();
        let a = first_frame(&service, 1).pixels;
        let b = first_frame(&service, 2);
        assert_eq!(a, b.pixels, "驱逐与命中都不能改变像素");
        assert!(service.cache_stats().hits >= 1);
        assert!(
            service.evict_work_cache(&snapshot.develop_key()),
            "显影缓存按键只含上游项"
        );
        let c = first_frame(&service, 3).pixels;
        assert_eq!(a, c, "驱逐后重算必须像素等价");

        let tight = EditorService::with_config(
            BudgetConfig::default(),
            FaultInjector::none().with_version_override("probe-2"),
        );
        let d2 = dir("version");
        let source = d2.join("s.png");
        std::fs::write(&source, png_2x2(&[10, 20, 30, 255])).unwrap();
        tight.open(&source).unwrap();
        let before = tight.commit().unwrap().imaging_id();
        let after = tight.apply_version_override().unwrap();
        assert_ne!(before, after, "源解释版本切换必须换快照身份");
        std::fs::remove_dir_all(&d2).ok();
    }

    #[test]
    fn stale_viewport_and_edit_generation_are_refused() {
        let (_d, service) = open_service(&[70, 80, 90, 255]);
        service.commit().unwrap();
        let task = match service
            .request_preview(
                1,
                viewport(),
                RenderTarget::Fit {
                    width: 4,
                    height: 4,
                },
            )
            .unwrap()
        {
            PreviewDecision::Start(t) => t,
            _ => panic!(),
        };
        service.bump_view_generation();
        let done = service.complete_preview(task.token, service.execute_preview(&task));
        assert!(
            done.events.iter().any(|e| matches!(
                e,
                PreviewEvent::Discarded {
                    reason: preview::RejectReason::StaleView,
                    ..
                }
            )),
            "视图代次变化后旧帧不能上画布"
        );
        assert!(
            matches!(
                service.request_preview(
                    2,
                    viewport(),
                    RenderTarget::Fit {
                        width: 4,
                        height: 4
                    }
                ),
                Ok(PreviewDecision::Start(_))
            ),
            "新视图的下一帧仍可正常开跑"
        );
    }

    #[test]
    fn tight_budget_fails_before_allocation_then_recovers() {
        let d = dir("budget");
        let source = d.join("s.png");
        std::fs::write(&source, png_2x2(&[5, 5, 5, 255])).unwrap();
        let tight = BudgetConfig {
            max_frame_bytes: 1,
            ..BudgetConfig::default()
        };
        let service = EditorService::with_config(tight, FaultInjector::none());
        service.open(&source).unwrap();
        service.commit().unwrap();
        let task = match service
            .request_preview(
                1,
                viewport(),
                RenderTarget::Fit {
                    width: 4,
                    height: 4,
                },
            )
            .unwrap()
        {
            PreviewDecision::Start(t) => t,
            _ => panic!(),
        };
        assert_eq!(
            service.execute_preview(&task).unwrap_err(),
            ServiceError::Budget("preview_frame")
        );
        assert_eq!(
            service.budget_snapshot().preview_frame,
            0,
            "归还后不得留占用"
        );
        assert!(service.budget_snapshot().rejects > 0);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn file_faults_leave_no_output_and_next_task_succeeds() {
        for fault in [
            Faults::BeforeWrite,
            Faults::DuringWrite,
            Faults::OnSync,
            Faults::BeforeLink,
        ] {
            let d = dir("fault");
            let source = d.join("s.png");
            std::fs::write(&source, png_2x2(&[20, 40, 60, 255])).unwrap();
            let service = EditorService::with_config(
                BudgetConfig::default(),
                FaultInjector::none().with_file_fault(fault),
            );
            service.open(&source).unwrap();
            let snapshot = service.commit().unwrap();
            let target = d.join("out.png");
            let task = match service
                .submit_export(ExportSpec {
                    snapshot,
                    format: OutputFormat::Png,
                    target: target.clone(),
                })
                .unwrap()
            {
                ExportStart::Accepted(t) => t,
                _ => panic!(),
            };
            assert!(service.run_export(task.id).is_err(), "{fault:?} 必须失败");
            assert!(!target.exists(), "{fault:?} 留下了成片名");
            assert!(!service.export_busy());
            let leftovers: Vec<_> = std::fs::read_dir(&d)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().starts_with(".lumicraft-"))
                .collect();
            assert!(leftovers.is_empty(), "{fault:?} 留下了临时文件");
            std::fs::remove_dir_all(&d).ok();
        }
    }

    #[test]
    fn cancel_before_publish_removes_temp_and_late_cancel_is_too_late() {
        let (d, _ignored) = open_service(&[60, 70, 80, 255]);
        let source = d.join("source.png");
        let delayed = Arc::new(EditorService::with_config(
            BudgetConfig::default(),
            FaultInjector::none().with_delay(FaultPoint::BeforePublish, Duration::from_millis(200)),
        ));
        delayed.open(&source).unwrap();
        let snapshot = delayed.commit().unwrap();
        let target = d.join("cancelled.png");
        let task = match delayed
            .submit_export(ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: target.clone(),
            })
            .unwrap()
        {
            ExportStart::Accepted(t) => t,
            _ => panic!(),
        };
        let worker = {
            let service = Arc::clone(&delayed);
            let id = task.id;
            std::thread::spawn(move || service.run_export(id))
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(!worker.is_finished(), "注入的发布前延迟应仍在等待");
        assert_eq!(delayed.cancel_export(task.id), CancelOutcome::Pending);
        let result = worker.join().unwrap();
        assert_eq!(result, Err(ServiceError::Cancelled("export")));
        assert!(!target.exists(), "截止点之前取消不得留下成片");
        assert!(!delayed.export_busy(), "失败／取消后忙状态必须释放");

        // 发布成功后迟到取消
        let normal = EditorService::new();
        normal.open(&source).unwrap();
        let snapshot = normal.commit().unwrap();
        let target2 = d.join("published.png");
        let t2 = match normal
            .submit_export(ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: target2.clone(),
            })
            .unwrap()
        {
            ExportStart::Accepted(t) => t,
            _ => panic!(),
        };
        normal.run_export(t2.id).unwrap();
        assert_eq!(normal.cancel_export(t2.id), CancelOutcome::TooLate);
        assert!(target2.exists(), "迟到取消不得回滚成片");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn service_entry_does_not_depend_on_tauri_types() {
        // 编译期事实：本 crate 的依赖只有 core 与 io（见 Cargo.toml）。
        let service = EditorService::new();
        assert!(!service.export_busy());
        assert_eq!(service.open_info(), None);
        assert_eq!(service.committed(), None);
    }

    #[test]
    fn c09_budget_and_busy_errors_are_retryable_not_bad_files() {
        assert!(is_retryable(&ServiceError::Budget("work")));
        assert!(is_retryable(&ServiceError::Busy("workspace.switch")));
        assert!(is_retryable(&ServiceError::Cancelled("workspace.open")));
        assert!(!is_retryable(&ServiceError::Fault("io.decode.corrupt")));
    }
}
