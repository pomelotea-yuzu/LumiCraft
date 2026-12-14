//! 已知工作集的分项预算与按实际占用收账（任务 5.5、V17、C32 D2）。
//!
//! 每一项都有独立上限：源字节、工作图、预览帧、IPC 拷贝、编码缓冲和并发导出槽。
//! [`BudgetLease`] 在 `Drop` 时归还，**成功与失败路径共用同一个归还点**；
//! 分配前先做 checked 估算，拒绝时不留下任何已占额度。
//!
//! C32 在此之上加一层「阶段预留」：一次工作同时需要多个分项时，用
//! [`ResourceBudget::reserve`] 原子取得全部额度（全成功或一项都不占），再把预留
//! 拆借给实际分配点的 [`BudgetLease`]。预留就已经计入同一账本，拆借不重复计费；
//! 未移交的预留随 `Reservation` 离开作用域归还。每次归还推进容量代次并唤醒等候者，
//! 等候者在持有账本锁的状态下原子等待，释放落在失败申请与等待之间的窗口也不会丢唤醒。
//!
//! 这是进程内计数，不承诺覆盖平台解码器／WebContent 的私有分配；那部分在 6.3／V22 另测。

use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use lumicraft_core::estimate_bytes;

use crate::error::ServiceError;
use crate::ledger::{LedgerLog, LedgerPhase, OwnerKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetKind {
    Source,
    /// BR02 外部输入：原字节、解码临时量与规范表共用同一分项额度。
    External,
    Work,
    PreviewFrame,
    IpcCopy,
    Encode,
    ExportSlot,
}

impl BudgetKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::External => "external",
            Self::Work => "work",
            Self::PreviewFrame => "preview_frame",
            Self::IpcCopy => "ipc_copy",
            Self::Encode => "encode",
            Self::ExportSlot => "export_slot",
        }
    }
}

/// 本切片的默认上限。来源：1.2 登记的样机尺寸与本项目控制的工作缓冲；
/// 6.3／V22 的 Release 观测可以据此调整，但不拿 C02 原型的 RSS 当门槛。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetConfig {
    pub max_source_bytes: u64,
    /// 默认 256 MiB：一类合成样点表或一份已核准的随包深度模型工作集。
    /// C21 T01 实测：Depth Anything V2 Small（Apple Core ML F16）冷加载+推理
    /// RSS 增量约 187 MiB（`artifacts/c21-verification/probe/T01-conclusion.md`，M5 Pro），
    /// 原 64 MiB 装不下；用户 2026-12-12 授权提额度继续 F16，作为 C21 专属 External 配额。
    /// 峰值仍只允许原字节与解码临时量/框架驻留重叠，消费者按实际字节租、先租后加载。
    pub max_external_bytes: u64,
    pub max_pixels: u64,
    pub max_work_bytes: u64,
    pub max_frame_bytes: u64,
    pub max_ipc_bytes: u64,
    pub max_encode_bytes: u64,
    pub max_exports: u64,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            max_source_bytes: 512 * 1024 * 1024,
            // C21：见字段注释（T01 实测 187 MiB，用户授权提升）。
            max_external_bytes: 256 * 1024 * 1024,
            max_pixels: 200_000_000,
            // 5568×3712 单张 f32 RGBA 约 315 MiB：留下工作图 + 一次执行副本的余量
            max_work_bytes: 1_100_000_000,
            max_frame_bytes: 96 * 1024 * 1024,
            max_ipc_bytes: 96 * 1024 * 1024,
            max_encode_bytes: 256 * 1024 * 1024,
            max_exports: 1,
        }
    }
}

impl BudgetConfig {
    const fn limit(self, kind: BudgetKind) -> u64 {
        match kind {
            BudgetKind::Source => self.max_source_bytes,
            BudgetKind::External => self.max_external_bytes,
            BudgetKind::Work => self.max_work_bytes,
            BudgetKind::PreviewFrame => self.max_frame_bytes,
            BudgetKind::IpcCopy => self.max_ipc_bytes,
            BudgetKind::Encode => self.max_encode_bytes,
            BudgetKind::ExportSlot => self.max_exports,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BudgetSnapshot {
    pub source: u64,
    pub external: u64,
    pub work: u64,
    pub preview_frame: u64,
    pub ipc_copy: u64,
    pub encode: u64,
    pub export_slot: u64,
    pub peak_external: u64,
    pub peak_work: u64,
    pub peak_frame: u64,
    pub peak_ipc: u64,
    pub rejects: u64,
}

/// 某分项的高水位，供账本事件记录事件后的同账本峰值（D5）。
fn peak_of(snap: &BudgetSnapshot, kind: BudgetKind) -> u64 {
    match kind {
        BudgetKind::External => snap.peak_external,
        BudgetKind::Work => snap.peak_work,
        BudgetKind::PreviewFrame => snap.peak_frame,
        BudgetKind::IpcCopy => snap.peak_ipc,
        _ => snap.used(kind),
    }
}

impl BudgetSnapshot {
    fn used(self, kind: BudgetKind) -> u64 {
        match kind {
            BudgetKind::Source => self.source,
            BudgetKind::External => self.external,
            BudgetKind::Work => self.work,
            BudgetKind::PreviewFrame => self.preview_frame,
            BudgetKind::IpcCopy => self.ipc_copy,
            BudgetKind::Encode => self.encode,
            BudgetKind::ExportSlot => self.export_slot,
        }
    }

    fn add(&mut self, kind: BudgetKind, bytes: u64) {
        match kind {
            BudgetKind::Source => self.source += bytes,
            BudgetKind::External => {
                self.external += bytes;
                self.peak_external = self.peak_external.max(self.external);
            }
            BudgetKind::Work => {
                self.work += bytes;
                self.peak_work = self.peak_work.max(self.work);
            }
            BudgetKind::PreviewFrame => {
                self.preview_frame += bytes;
                self.peak_frame = self.peak_frame.max(self.preview_frame);
            }
            BudgetKind::IpcCopy => {
                self.ipc_copy += bytes;
                self.peak_ipc = self.peak_ipc.max(self.ipc_copy);
            }
            BudgetKind::Encode => self.encode += bytes,
            BudgetKind::ExportSlot => self.export_slot += bytes,
        }
    }

    fn sub(&mut self, kind: BudgetKind, bytes: u64) {
        let used = self.used(kind);
        debug_assert!(used >= bytes, "预算归还超过已占用额度");
        match kind {
            BudgetKind::Source => self.source = used - bytes,
            BudgetKind::External => self.external = used - bytes,
            BudgetKind::Work => self.work = used - bytes,
            BudgetKind::PreviewFrame => self.preview_frame = used - bytes,
            BudgetKind::IpcCopy => self.ipc_copy = used - bytes,
            BudgetKind::Encode => self.encode = used - bytes,
            BudgetKind::ExportSlot => self.export_slot = used - bytes,
        }
    }
}

#[derive(Debug, Default)]
struct BudgetState {
    snapshot: BudgetSnapshot,
    /// 每次归还推进。等候者先登记、再复核代次与可用性，消除丢唤醒（C32 D2）。
    generation: u64,
}

#[derive(Debug, Clone)]
pub struct ResourceBudget {
    config: BudgetConfig,
    state: Arc<Mutex<BudgetState>>,
    wake: Arc<Condvar>,
    /// C32 D5：可选的结构化账本日志。产品服务构造时注入；独立单测可不带。
    ledger: Option<Arc<LedgerLog>>,
}

impl ResourceBudget {
    #[must_use]
    pub fn new(config: BudgetConfig) -> Self {
        Self {
            config,
            state: Arc::new(Mutex::new(BudgetState::default())),
            wake: Arc::new(Condvar::new()),
            ledger: None,
        }
    }

    /// 注入账本日志，返回自身以便链式构造。所有后续预留/租约事件都进同一日志。
    #[must_use]
    pub fn with_ledger(mut self, ledger: Arc<LedgerLog>) -> Self {
        self.ledger = Some(ledger);
        self
    }

    #[must_use]
    pub const fn ledger(&self) -> Option<&Arc<LedgerLog>> {
        self.ledger.as_ref()
    }

    /// 记录一条账本事件；未注入日志时是空操作。
    #[allow(
        clippy::too_many_arguments,
        reason = "账本事件一次带全部分项与身份字段"
    )]
    fn log(
        &self,
        guard: &MutexGuard<'_, BudgetState>,
        phase: LedgerPhase,
        task_id: u64,
        owner: OwnerKind,
        kind: BudgetKind,
        bytes: u64,
        code: &'static str,
    ) {
        if let Some(ledger) = &self.ledger {
            ledger.emit(
                phase,
                task_id,
                owner,
                kind.as_str(),
                bytes,
                guard.snapshot.used(kind),
                peak_of(&guard.snapshot, kind),
                guard.generation,
                code,
            );
        }
    }

    #[must_use]
    pub const fn config(&self) -> &BudgetConfig {
        &self.config
    }

    /// 分配前先算 `w×h×16`；溢出与零尺寸都在核心层被拒。
    ///
    /// # Errors
    ///
    /// 尺寸非法或算术溢出时报 [`ServiceError::Budget`]。
    pub fn estimate_work_bytes(width: u32, height: u32) -> Result<u64, ServiceError> {
        estimate_bytes(width, height)
            .map(|v| v as u64)
            .map_err(|_| ServiceError::Budget("work_overflow"))
    }

    /// 占用一类资源；失败时只增加拒绝计数，不改动任何已占额度。
    ///
    /// C25 D4：单项字节超过该类硬上限时报 [`ServiceError::BudgetOverLimit`]
    /// （不可重试的明确超限）；能装入上限但被现有占用挡住时报
    /// [`ServiceError::Budget`]（可重试的暂时挤占）。
    ///
    /// # Errors
    ///
    /// 超过分项上限、字节数溢出或内部锁损坏。
    pub fn try_acquire(&self, kind: BudgetKind, bytes: u64) -> Result<BudgetLease, ServiceError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| ServiceError::Fault("budget_lock"))?;
        let limit = self.config.limit(kind);
        let used = guard.snapshot.used(kind);
        if bytes > limit {
            guard.snapshot.rejects += 1;
            self.log(
                &guard,
                LedgerPhase::ReserveFail,
                0,
                OwnerKind::Lease,
                kind,
                bytes,
                "over_limit",
            );
            return Err(ServiceError::BudgetOverLimit(kind.as_str()));
        }
        if bytes > limit.saturating_sub(used) {
            guard.snapshot.rejects += 1;
            self.log(
                &guard,
                LedgerPhase::ReserveFail,
                0,
                OwnerKind::Lease,
                kind,
                bytes,
                "squeeze",
            );
            return Err(ServiceError::Budget(kind.as_str()));
        }
        guard.snapshot.add(kind, bytes);
        self.log(
            &guard,
            LedgerPhase::Reserve,
            0,
            OwnerKind::Lease,
            kind,
            bytes,
            "ok",
        );
        drop(guard);
        Ok(BudgetLease::new(
            kind,
            bytes,
            Arc::clone(&self.state),
            Arc::clone(&self.wake),
            self.ledger.clone(),
            0,
        ))
    }

    /// 原子取得多个分项的全额预留：全部能装下才占账，否则一项都不占。
    ///
    /// C32 D2：同类申请先合并再判，避免逐项通过但合计越界。返回的 [`Reservation`]
    /// 本身就是同一账本的占用，可用 [`Reservation::take`] 拆给实际分配点，不重复计费。
    ///
    /// # Errors
    ///
    /// 任一项单独超过硬上限报 [`ServiceError::BudgetOverLimit`]；合计被现有占用挡住
    /// 报可重试的 [`ServiceError::Budget`]；字节溢出或锁损坏报 [`ServiceError::Fault`]。
    pub fn reserve(&self, spec: &[(BudgetKind, u64)]) -> Result<Reservation, ServiceError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| ServiceError::Fault("budget_lock"))?;
        let entries = match self.reserve_locked(&mut guard, spec) {
            Ok(entries) => entries,
            Err(error) => {
                if matches!(
                    error,
                    ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_)
                ) {
                    guard.snapshot.rejects += 1;
                }
                // 失败分项记 ReserveFail，稳定码区分硬超限与暂时挤占。
                if let Some((kind, bytes)) = spec.first() {
                    let code = if matches!(error, ServiceError::BudgetOverLimit(_)) {
                        "over_limit"
                    } else {
                        "squeeze"
                    };
                    self.log(
                        &guard,
                        LedgerPhase::ReserveFail,
                        0,
                        OwnerKind::Reservation,
                        *kind,
                        *bytes,
                        code,
                    );
                }
                return Err(error);
            }
        };
        for &(kind, bytes) in &entries {
            self.log(
                &guard,
                LedgerPhase::Reserve,
                0,
                OwnerKind::Reservation,
                kind,
                bytes,
                "ok",
            );
        }
        drop(guard);
        Ok(Reservation::new(
            entries,
            Arc::clone(&self.state),
            Arc::clone(&self.wake),
            self.ledger.clone(),
            0,
        ))
    }

    /// 在账本锁内合并、核验并占用一组分项；成功返回合并后的占用明细。
    fn reserve_locked(
        &self,
        guard: &mut MutexGuard<'_, BudgetState>,
        spec: &[(BudgetKind, u64)],
    ) -> Result<Vec<(BudgetKind, u64)>, ServiceError> {
        let mut merged: Vec<(BudgetKind, u64)> = Vec::new();
        for &(kind, bytes) in spec {
            if let Some(entry) = merged.iter_mut().find(|(k, _)| *k == kind) {
                entry.1 = entry
                    .1
                    .checked_add(bytes)
                    .ok_or(ServiceError::Fault("reserve_overflow"))?;
            } else {
                merged.push((kind, bytes));
            }
        }
        for &(kind, bytes) in &merged {
            if bytes > self.config.limit(kind) {
                return Err(ServiceError::BudgetOverLimit(kind.as_str()));
            }
        }
        for &(kind, bytes) in &merged {
            let used = guard.snapshot.used(kind);
            if bytes > self.config.limit(kind).saturating_sub(used) {
                return Err(ServiceError::Budget(kind.as_str()));
            }
        }
        for &(kind, bytes) in &merged {
            guard.snapshot.add(kind, bytes);
        }
        Ok(merged)
    }

    /// 有界等待一组分项的预留。归还容量会在同一把账本锁下推进代次并唤醒，
    /// 申请失败到进入等待之间始终持有锁，故不会丢掉落在该窗口的归还（C32 D2）。
    ///
    /// # Errors
    ///
    /// 单项硬超限、等待超时、溢出或锁损坏；暂时挤占会等待到额度归还或超时。
    pub fn wait_reserve(
        &self,
        spec: &[(BudgetKind, u64)],
        timeout: Duration,
    ) -> Result<Reservation, ServiceError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| ServiceError::Fault("budget_lock"))?;
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(ServiceError::Fault("wait_deadline"))?;
        let mut waited = false;
        loop {
            match self.reserve_locked(&mut guard, spec) {
                Ok(entries) => {
                    if waited {
                        for &(kind, bytes) in &entries {
                            self.log(
                                &guard,
                                LedgerPhase::Wake,
                                0,
                                OwnerKind::Reservation,
                                kind,
                                bytes,
                                "ok",
                            );
                        }
                    }
                    for &(kind, bytes) in &entries {
                        self.log(
                            &guard,
                            LedgerPhase::Reserve,
                            0,
                            OwnerKind::Reservation,
                            kind,
                            bytes,
                            "ok",
                        );
                    }
                    drop(guard);
                    return Ok(Reservation::new(
                        entries,
                        Arc::clone(&self.state),
                        Arc::clone(&self.wake),
                        self.ledger.clone(),
                        0,
                    ));
                }
                Err(ServiceError::Budget(_)) => {}
                Err(other) => {
                    if matches!(other, ServiceError::BudgetOverLimit(_)) {
                        guard.snapshot.rejects += 1;
                        if let Some((kind, bytes)) = spec.first() {
                            self.log(
                                &guard,
                                LedgerPhase::ReserveFail,
                                0,
                                OwnerKind::Reservation,
                                *kind,
                                *bytes,
                                "over_limit",
                            );
                        }
                    }
                    return Err(other);
                }
            }
            let observed = guard.generation;
            let now = Instant::now();
            if now >= deadline {
                guard.snapshot.rejects += 1;
                self.log(
                    &guard,
                    LedgerPhase::ReserveFail,
                    0,
                    OwnerKind::Reservation,
                    spec.first().map_or(BudgetKind::Work, |(k, _)| *k),
                    0,
                    "wait_timeout",
                );
                return Err(ServiceError::Budget("wait_timeout"));
            }
            if !waited {
                self.log(
                    &guard,
                    LedgerPhase::Wait,
                    0,
                    OwnerKind::Reservation,
                    spec.first().map_or(BudgetKind::Work, |(k, _)| *k),
                    0,
                    "squeeze",
                );
                waited = true;
            }
            let (next, _) = self
                .wake
                .wait_timeout(guard, deadline - now)
                .map_err(|_| ServiceError::Fault("budget_lock"))?;
            guard = next;
            debug_assert!(guard.generation >= observed, "容量代次只增不减");
        }
    }

    /// 当前容量代次，供等候者登记与测试核对"最后退租落在失败与登记之间"。
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.state.lock().map_or(0, |g| g.generation)
    }

    fn release(
        state: &mut BudgetState,
        kind: BudgetKind,
        bytes: u64,
        wake: &Condvar,
        ledger: Option<&Arc<LedgerLog>>,
        task_id: u64,
        owner: OwnerKind,
    ) {
        state.snapshot.sub(kind, bytes);
        state.generation = state.generation.wrapping_add(1);
        if let Some(ledger) = ledger {
            ledger.emit(
                LedgerPhase::Release,
                task_id,
                owner,
                kind.as_str(),
                bytes,
                state.snapshot.used(kind),
                peak_of(&state.snapshot, kind),
                state.generation,
                "ok",
            );
        }
        wake.notify_all();
    }

    #[must_use]
    pub fn snapshot(&self) -> BudgetSnapshot {
        self.state
            .lock()
            .map_or(BudgetSnapshot::default(), |g| g.snapshot)
    }

    /// 该类资源当前还可租的字节数（上限减实际占用），供驱逐后复核实际退租（D3/T09）。
    #[must_use]
    pub fn available(&self, kind: BudgetKind) -> u64 {
        self.state.lock().map_or(0, |g| {
            self.config
                .limit(kind)
                .saturating_sub(g.snapshot.used(kind))
        })
    }

    /// 单类资源硬上限，供分配前判断"装不下"是暂时挤占还是明确超限。
    #[must_use]
    pub const fn limit(&self, kind: BudgetKind) -> u64 {
        self.config.limit(kind)
    }
}

/// 一份已占额度。离开作用域即归还，失败路径无需额外的清理分支。
#[derive(Debug)]
pub struct BudgetLease {
    kind: BudgetKind,
    bytes: u64,
    budget: Arc<Mutex<BudgetState>>,
    wake: Arc<Condvar>,
    /// C32 D5：账本日志与任务身份，归还时发 Release 事件；单测可为 None。
    ledger: Option<Arc<LedgerLog>>,
    task_id: u64,
}

impl BudgetLease {
    fn new(
        kind: BudgetKind,
        bytes: u64,
        budget: Arc<Mutex<BudgetState>>,
        wake: Arc<Condvar>,
        ledger: Option<Arc<LedgerLog>>,
        task_id: u64,
    ) -> Self {
        Self {
            kind,
            bytes,
            budget,
            wake,
            ledger,
            task_id,
        }
    }

    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }

    pub(crate) fn covers(&self, budget: &ResourceBudget, kind: BudgetKind, bytes: u64) -> bool {
        self.kind == kind && self.bytes >= bytes && Arc::ptr_eq(&self.budget, &budget.state)
    }

    /// 关联一个任务身份，供归还事件回链。
    pub fn bind_task(&mut self, task_id: u64) {
        self.task_id = task_id;
    }
}

impl Drop for BudgetLease {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.budget.lock() {
            ResourceBudget::release(
                &mut guard,
                self.kind,
                self.bytes,
                &self.wake,
                self.ledger.as_ref(),
                self.task_id,
                OwnerKind::Lease,
            );
        }
    }
}

/// 一组原子取得的预留。每项仍是同一账本的实际占用；
/// [`Reservation::take`] 把其中一部分移交为 [`BudgetLease`]（账本总量不变），
/// 未移交的部分随本对象离开作用域归还（C32 D2）。
#[derive(Debug)]
pub struct Reservation {
    entries: Vec<(BudgetKind, u64)>,
    budget: Arc<Mutex<BudgetState>>,
    wake: Arc<Condvar>,
    ledger: Option<Arc<LedgerLog>>,
    task_id: u64,
}

impl Reservation {
    fn new(
        entries: Vec<(BudgetKind, u64)>,
        budget: Arc<Mutex<BudgetState>>,
        wake: Arc<Condvar>,
        ledger: Option<Arc<LedgerLog>>,
        task_id: u64,
    ) -> Self {
        Self {
            entries,
            budget,
            wake,
            ledger,
            task_id,
        }
    }

    /// 关联任务身份，供拆借与归还事件回链到同一执行任务。
    pub fn bind_task(&mut self, task_id: u64) {
        self.task_id = task_id;
    }

    /// 从预留中移交一项给实际分配点。账本占用已在预留时计入，此处不再增加，
    /// 因此拆借不重复计费；移交后该部分由返回的租约负责归还。
    ///
    /// # Errors
    ///
    /// 预留里没有该分项，或移交字节超过该项剩余预留。
    pub fn take(&mut self, kind: BudgetKind, bytes: u64) -> Result<BudgetLease, ServiceError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|(k, _)| *k == kind)
            .ok_or(ServiceError::Fault("reserve.kind"))?;
        if bytes > entry.1 {
            return Err(ServiceError::Fault("reserve.bytes"));
        }
        entry.1 -= bytes;
        if let (Some(ledger), Ok(guard)) = (&self.ledger, self.budget.lock()) {
            ledger.emit(
                LedgerPhase::Take,
                self.task_id,
                OwnerKind::Lease,
                kind.as_str(),
                bytes,
                guard.snapshot.used(kind),
                peak_of(&guard.snapshot, kind),
                guard.generation,
                "ok",
            );
        }
        Ok(BudgetLease::new(
            kind,
            bytes,
            Arc::clone(&self.budget),
            Arc::clone(&self.wake),
            self.ledger.clone(),
            self.task_id,
        ))
    }

    /// 本预留里某分项尚未移交的字节数，供调用方核对拆借是否完整。
    #[must_use]
    pub fn remaining(&self, kind: BudgetKind) -> u64 {
        self.entries
            .iter()
            .find(|(k, _)| *k == kind)
            .map_or(0, |(_, bytes)| *bytes)
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.budget.lock() {
            for &(kind, bytes) in &self.entries {
                if bytes > 0 {
                    ResourceBudget::release(
                        &mut guard,
                        kind,
                        bytes,
                        &self.wake,
                        self.ledger.as_ref(),
                        self.task_id,
                        OwnerKind::Reservation,
                    );
                }
            }
        }
    }
}

/// 租约来源：默认从账本直接取（既有路径/测试不变），或从一个阶段预留拆借（C32 正式入口）。
///
/// 正式入口先用 [`ResourceBudget::reserve`] 原子预留峰值，把返回的 [`Reservation`] 放进
/// [`Permit`](crate::scheduler::Permit)，内部分配点经这里 `take`，账本总量不变、不重复计费。
#[derive(Debug)]
pub enum LeaseSource<'a> {
    /// 直接从账本申请（既有行为）。
    Budget(&'a ResourceBudget),
    /// 从已获准任务的预留中拆借。
    Reservation(&'a mut Reservation),
}

impl LeaseSource<'_> {
    /// 取一份租约：`Budget` 走原子申请，`Reservation` 走预留拆借（不重复计费）。
    ///
    /// # Errors
    ///
    /// 预算拒绝/超限，或预留不足/分项不符。
    pub fn acquire(&mut self, kind: BudgetKind, bytes: u64) -> Result<BudgetLease, ServiceError> {
        match self {
            Self::Budget(budget) => budget.try_acquire(kind, bytes),
            Self::Reservation(reservation) => reservation.take(kind, bytes),
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn leases_return_on_success_and_failure_paths() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            ..BudgetConfig::default()
        });
        {
            let a = budget.try_acquire(BudgetKind::Work, 60).unwrap();
            assert_eq!(budget.snapshot().work, 60);
            assert_eq!(a.bytes(), 60);
            let e = budget.try_acquire(BudgetKind::Work, 50).unwrap_err();
            assert_eq!(e, ServiceError::Budget("work"));
            assert_eq!(budget.snapshot().rejects, 1);
        }
        assert_eq!(budget.snapshot().work, 0, "租约离开作用域必须归还");
        assert!(budget.try_acquire(BudgetKind::Work, 100).is_ok());
        assert_eq!(budget.snapshot().peak_work, 100);
    }

    /// C25 D4：单项超硬上限与暂时挤占必须是两类错误。
    #[test]
    fn single_item_over_hard_limit_is_distinct_from_temporary_squeeze() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            ..BudgetConfig::default()
        });
        // 单项 150 > 上限 100：硬超限，不可重试
        assert_eq!(
            budget.try_acquire(BudgetKind::Work, 150).unwrap_err(),
            ServiceError::BudgetOverLimit("work")
        );
        // 能装入上限但被暂时占用：可重试的预算错
        let hold = budget.try_acquire(BudgetKind::Work, 80).unwrap();
        assert_eq!(
            budget.try_acquire(BudgetKind::Work, 30).unwrap_err(),
            ServiceError::Budget("work")
        );
        drop(hold);
        assert!(
            budget.try_acquire(BudgetKind::Work, 30).is_ok(),
            "释放后重试成功"
        );
    }

    #[test]
    fn work_estimate_rejects_overflow_before_allocation() {
        assert!(ResourceBudget::estimate_work_bytes(u32::MAX, u32::MAX).is_err());
        assert!(ResourceBudget::estimate_work_bytes(0, 10).is_err());
        assert_eq!(
            ResourceBudget::estimate_work_bytes(2, 3).unwrap(),
            2 * 3 * 4 * 4
        );
    }

    #[test]
    fn external_input_leases_track_overlap_and_peak() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_external_bytes: 100,
            ..BudgetConfig::default()
        });
        {
            let raw = budget.try_acquire(BudgetKind::External, 60).unwrap();
            let decoded = budget.try_acquire(BudgetKind::External, 40).unwrap();
            assert_eq!(budget.snapshot().external, 100);
            assert_eq!(budget.snapshot().peak_external, 100);
            assert!(matches!(
                budget.try_acquire(BudgetKind::External, 1),
                Err(ServiceError::Budget("external"))
            ));
            drop(decoded);
            assert_eq!(budget.snapshot().external, 60);
            drop(raw);
        }
        assert_eq!(budget.snapshot().external, 0);
        assert_eq!(budget.snapshot().peak_external, 100);
    }

    #[test]
    fn export_slot_is_a_separate_limit() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_exports: 1,
            ..BudgetConfig::default()
        });
        let one = budget.try_acquire(BudgetKind::ExportSlot, 1).unwrap();
        assert!(matches!(
            budget.try_acquire(BudgetKind::ExportSlot, 1),
            Err(ServiceError::Budget("export_slot"))
        ));
        drop(one);
        assert!(budget.try_acquire(BudgetKind::ExportSlot, 1).is_ok());
    }

    #[test]
    fn reserve_is_atomic_across_kinds() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            max_frame_bytes: 100,
            ..BudgetConfig::default()
        });
        let hold = budget.try_acquire(BudgetKind::Work, 70).unwrap();
        let spec = [(BudgetKind::Work, 40), (BudgetKind::PreviewFrame, 30)];
        // Work 装不下：整组都不占，PreviewFrame 也不应被占用。
        assert_eq!(
            budget.reserve(&spec).unwrap_err(),
            ServiceError::Budget("work")
        );
        assert_eq!(budget.snapshot().preview_frame, 0);
        drop(hold);
        let reservation = budget.reserve(&spec).unwrap();
        let snap = budget.snapshot();
        assert_eq!(snap.work, 40);
        assert_eq!(snap.preview_frame, 30);
        drop(reservation);
        let snap = budget.snapshot();
        assert_eq!(snap.work, 0);
        assert_eq!(snap.preview_frame, 0);
    }

    #[test]
    fn reserve_merges_same_kind_before_check() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            ..BudgetConfig::default()
        });
        // 两项各 60 都单独装得下，但合并后合计 120 超过硬上限 100：
        // 释放别的占用也装不下，按 C25 D4 是不可重试的明确超限，且整组不占账。
        let spec = [(BudgetKind::Work, 60), (BudgetKind::Work, 60)];
        assert_eq!(
            budget.reserve(&spec).unwrap_err(),
            ServiceError::BudgetOverLimit("work")
        );
        assert_eq!(budget.snapshot().work, 0);
    }

    #[test]
    fn reservation_take_does_not_double_count() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            ..BudgetConfig::default()
        });
        let mut reservation = budget.reserve(&[(BudgetKind::Work, 80)]).unwrap();
        assert_eq!(budget.snapshot().work, 80);
        let lease = reservation.take(BudgetKind::Work, 30).unwrap();
        // 拆借不改变账本总量：预留里剩 50，租约持 30，合计仍是 80。
        assert_eq!(budget.snapshot().work, 80);
        assert_eq!(reservation.remaining(BudgetKind::Work), 50);
        drop(reservation);
        assert_eq!(budget.snapshot().work, 30, "只有租约那份仍占用");
        drop(lease);
        assert_eq!(budget.snapshot().work, 0);
    }

    #[test]
    fn wait_reserve_wakes_on_release_without_lost_wakeup() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            ..BudgetConfig::default()
        }));
        let hold = budget.try_acquire(BudgetKind::Work, 100).unwrap();
        let waiter_budget = Arc::clone(&budget);
        let handle = std::thread::spawn(move || {
            waiter_budget.wait_reserve(&[(BudgetKind::Work, 40)], Duration::from_secs(2))
        });
        // 归还发生在等待者登记之前也不丢：归还推进代次并唤醒，等待者醒来重判。
        std::thread::sleep(Duration::from_millis(20));
        drop(hold);
        let reservation = handle.join().unwrap().unwrap();
        assert_eq!(budget.snapshot().work, 40);
        assert_eq!(
            budget.snapshot().rejects,
            0,
            "a successful bounded wait is not a failed request"
        );
        assert!(budget.generation() >= 1, "归还推进了容量代次");
        drop(reservation);
        assert_eq!(budget.snapshot().work, 0);
    }

    #[test]
    fn wait_reserve_times_out_when_no_release() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 10,
            ..BudgetConfig::default()
        });
        let _hold = budget.try_acquire(BudgetKind::Work, 10).unwrap();
        let started = Instant::now();
        assert!(matches!(
            budget.wait_reserve(&[(BudgetKind::Work, 5)], Duration::from_millis(30)),
            Err(ServiceError::Budget("wait_timeout"))
        ));
        assert!(started.elapsed() >= Duration::from_millis(25));
        assert_eq!(
            budget.snapshot().rejects,
            1,
            "one terminal refusal, not one per recheck"
        );
    }
}
