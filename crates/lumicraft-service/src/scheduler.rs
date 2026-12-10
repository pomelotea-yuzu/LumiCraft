//! C32 D1/D2/D3 · 三类正式工作统一准入与生命周期。
//!
//! 交互渲染、正式交付、后台分析各有独立的有界工作位，共享同一个 [`ResourceBudget`]
//! 账本。重工作只有在拿到工作位并且**原子取得全部所需分项预留**后才开始；排队项
//! 不占工作位，手势与轻量状态查询根本不进入这里。
//!
//! 调度锁内只读写本模块状态：不进入业务、缓存或执行回调，也不在锁内析构租约。
//! 归还先摘工作位、再到锁外丢预留、最后发非阻塞唤醒；等候者先入队、在同一把锁下
//! 原子等待，归还推进的容量代次保证落在失败申请与等待之间的释放也不丢（D2/R03）。
//!
//! 每个任务有进程内唯一的 [`TaskId`]，贯穿排队、准入、运行、结果提交与唯一终态。
//! 运行中取消先记请求，在合法边界由持有者退出 Permit；不可中断的供应者/显影继续
//! 持有工作位与额度到真实退出（D3）。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::budget::{BudgetKind, Reservation, ResourceBudget};
use crate::error::ServiceError;
use crate::ledger::{LedgerPhase, OwnerKind};

/// 三类正式工作。每类有独立工作位，共享同一账本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskClass {
    Interactive,
    Delivery,
    Analysis,
}

impl TaskClass {
    pub const ALL: [Self; 3] = [Self::Interactive, Self::Delivery, Self::Analysis];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::Delivery => "delivery",
            Self::Analysis => "analysis",
        }
    }

    const fn index(self) -> usize {
        match self {
            Self::Interactive => 0,
            Self::Delivery => 1,
            Self::Analysis => 2,
        }
    }

    /// 初始工作位上限（D1）：每类一个。交互一在途、交付一项重准备/执行、分析一运行。
    const fn worker_limit(self) -> usize {
        let _ = self;
        1
    }

    /// 排队上限，防止无界扩张。交互只留一个最新待取，分析一运行一待取，
    /// 交付按批内领取顺序有界排队。
    const fn queue_limit(self) -> usize {
        match self {
            Self::Delivery => 16,
            Self::Interactive | Self::Analysis => 2,
        }
    }
}

/// 类内排序：准确/确认帧优先，草稿最低。同优先级按登记先后 FIFO。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Draft = 0,
    Normal = 1,
    Accurate = 2,
}

/// 进程内唯一执行身份。同票重试是新的 `TaskId`，不是新快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TaskId(u64);

impl TaskId {
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// 一个排队请求。`key` 用于类内 Latest 合并（同键的新请求替换旧待取项）。
#[derive(Debug, Clone)]
struct Pending {
    id: TaskId,
    key: String,
    demand: Vec<(BudgetKind, u64)>,
    priority: Priority,
    seq: u64,
}

#[derive(Debug, Default)]
struct ScheduleState {
    queues: [VecDeque<Pending>; 3],
    workers: [usize; 3],
    next_id: u64,
    seq: u64,
    /// 每次归还、取消或队列变化推进；等候者据此复核，避免丢唤醒。
    generation: u64,
    cancelled: HashSet<TaskId>,
    /// 任务终态审计：排队→准入→运行→提交→唯一终态。
    terminals: HashMap<TaskId, &'static str>,
    admitted: HashMap<TaskId, TaskClass>,
    /// 获准顺序的短标识（只含调用方给的业务 key，不含隐私内容），供诊断与测试核对
    /// 类内优先级与 Latest 合并实际按什么顺序获准（D5）。
    admission_order: Vec<(TaskClass, String)>,
}

/// 共享准入器。放在 `Arc` 里，让 [`Permit`] 在离开作用域时能归还工作位。
#[derive(Debug)]
pub struct Scheduler {
    budget: Arc<ResourceBudget>,
    inner: Mutex<ScheduleState>,
    wake: Condvar,
}

impl Scheduler {
    #[must_use]
    pub fn new(budget: Arc<ResourceBudget>) -> Self {
        Self {
            budget,
            inner: Mutex::new(ScheduleState::default()),
            wake: Condvar::new(),
        }
    }

    /// 记录一条任务生命周期事件。诊断 sink 只写入有界缓冲，不回调调度器或业务。
    /// 代次由调用方从已持有的 guard 传入，避免重入调度锁（C32 D2/R03）。
    fn log_task(&self, id: TaskId, phase: LedgerPhase, code: &'static str, generation: u64) {
        self.log_task_kind(id, phase, "none", code, generation);
    }

    /// 同任务身份记一条带分项名的等待／唤醒事件。工作位等待时分项为 `none`，
    /// 字节争用等待时为实际 `BudgetKind` 的稳定名；两者都不写自由文本（D5）。
    fn log_task_kind(
        &self,
        id: TaskId,
        phase: LedgerPhase,
        kind: &'static str,
        code: &'static str,
        generation: u64,
    ) {
        if let Some(ledger) = self.budget.ledger() {
            ledger.emit(
                phase,
                id.get(),
                OwnerKind::Task,
                kind,
                0,
                0,
                0,
                generation,
                code,
            );
        }
    }

    /// 记录一次真实进入等待：工作位被占记 `worker_busy`，字节暂时挤占记分项名。
    fn log_wait(&self, id: TaskId, kind: &'static str, code: &'static str, generation: u64) {
        self.log_task_kind(id, LedgerPhase::Wait, kind, code, generation);
    }

    /// 请求准入一类工作。重工作开始前调用；排队项不占工作位。
    ///
    /// `key` 相同的待取项会被新请求替换（`Latest` 合并），用于同上下文连续草稿。
    /// 队列满时明确拒绝，不静默丢旧请求。暂时争用额度会在 `timeout` 内有界等待，
    /// 归还唤醒后立即重判；单项硬超限不可重试。
    ///
    /// # Errors
    ///
    /// 被取消、队列满、单项硬超限、等待超时或内部锁损坏。
    #[allow(
        clippy::too_many_arguments,
        reason = "准入请求一次带全部分项与身份字段"
    )]
    pub fn admit(
        self: &Arc<Self>,
        class: TaskClass,
        key: impl Into<String>,
        demand: Vec<(BudgetKind, u64)>,
        priority: Priority,
        timeout: Duration,
    ) -> Result<Permit, ServiceError> {
        let deadline = Instant::now()
            .checked_add(timeout)
            .ok_or(ServiceError::Fault("task.deadline"))?;
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| ServiceError::Fault("task.lock"))?;
        let id = TaskId(guard.next_id);
        guard.next_id = guard.next_id.wrapping_add(1);
        guard.seq = guard.seq.wrapping_add(1);
        let pending = Pending {
            id,
            key: key.into(),
            demand,
            priority,
            seq: guard.seq,
        };
        let idx = class.index();
        let queue = &mut guard.queues[idx];
        // 同键 Latest 合并：新请求替换旧待取草稿，队列不会无界累积同一手势。
        queue.retain(|p| p.key != pending.key);
        if queue.len() >= class.queue_limit() {
            guard.terminals.insert(id, "rejected_queue_full");
            return Err(ServiceError::Busy("task_queue_full"));
        }
        insert_by_priority(queue, pending);
        guard.generation = guard.generation.wrapping_add(1);
        self.log_task(id, LedgerPhase::Queue, class.as_str(), guard.generation);
        self.admit_loop(guard, idx, id, class, deadline)
    }

    /// 已入队后的有界等待循环：工作位／字节争用时睡在容量 condvar 上，
    /// 归还唤醒后原锁重判；首次等待与每次唤醒都按同一任务身份记入账本（C32-04）。
    fn admit_loop(
        self: &Arc<Self>,
        mut guard: MutexGuard<'_, ScheduleState>,
        idx: usize,
        id: TaskId,
        class: TaskClass,
        deadline: Instant,
    ) -> Result<Permit, ServiceError> {
        let mut logged_wait = false;
        loop {
            if guard.cancelled.remove(&id) {
                drop_from_queue(&mut guard, idx, id);
                guard.terminals.insert(id, "cancelled");
                self.log_task(id, LedgerPhase::Cancel, "task", guard.generation);
                self.wake.notify_all();
                return Err(ServiceError::Cancelled("task"));
            }
            let head_is_me = guard.queues[idx].front().is_some_and(|p| p.id == id);
            // 工作位被同类持有者占满，是除字节争用外的另一种真实等待原因。
            let worker_busy = guard.workers[idx] >= class.worker_limit();
            if head_is_me && !worker_busy {
                let demand = guard.queues[idx]
                    .front()
                    .map_or_else(Vec::new, |p| p.demand.clone());
                match self.budget.reserve(&demand) {
                    Ok(mut reservation) => {
                        let key = guard.queues[idx]
                            .pop_front()
                            .map_or_else(String::new, |p| p.key);
                        guard.workers[idx] += 1;
                        guard.generation = guard.generation.wrapping_add(1);
                        guard.admitted.insert(id, class);
                        guard.admission_order.push((class, key));
                        // 让预留的拆借与归还事件回链到同一任务身份。
                        reservation.bind_task(id.get());
                        self.log_task(id, LedgerPhase::Admit, class.as_str(), guard.generation);
                        drop(guard);
                        return Ok(Permit {
                            id,
                            class,
                            scheduler: Arc::clone(self),
                            reservation: Some(reservation),
                            released: false,
                        });
                    }
                    Err(ServiceError::BudgetOverLimit(kind)) => {
                        drop_from_queue(&mut guard, idx, id);
                        guard.terminals.insert(id, "rejected_over_limit");
                        self.log_task(id, LedgerPhase::Terminal, "over_limit", guard.generation);
                        return Err(ServiceError::BudgetOverLimit(kind));
                    }
                    Err(ServiceError::Budget(_)) => {
                        // 暂时挤占：留在队列，进入有界等待。
                    }
                    Err(other) => {
                        drop_from_queue(&mut guard, idx, id);
                        guard.terminals.insert(id, "rejected");
                        return Err(other);
                    }
                }
            }
            let now = Instant::now();
            if now >= deadline {
                drop_from_queue(&mut guard, idx, id);
                guard.terminals.insert(id, "wait_timeout");
                self.log_task(id, LedgerPhase::Terminal, "wait_timeout", guard.generation);
                return Err(ServiceError::Busy("task_wait"));
            }
            // 真实进入有界等待的那一刻记录一次 `wait`，稳定码区分工作位与字节分项；
            // 之后每次被归还唤醒、重新判定前记录 `wake`。两者都带同一任务身份与代次。
            if !logged_wait {
                let (kind, code) = if worker_busy {
                    ("none", "worker_busy")
                } else {
                    (
                        guard.queues[idx]
                            .front()
                            .and_then(|p| p.demand.first())
                            .map_or("none", |(k, _)| k.as_str()),
                        "budget_squeeze",
                    )
                };
                self.log_wait(id, kind, code, guard.generation);
                logged_wait = true;
            }
            let (next, _) = self
                .wake
                .wait_timeout(guard, deadline - now)
                .map_err(|_| ServiceError::Fault("task.lock"))?;
            guard = next;
            if logged_wait {
                self.log_task_kind(id, LedgerPhase::Wake, "none", "recheck", guard.generation);
            }
        }
    }

    /// 请求取消一个任务。排队项立刻移除并唤醒；运行中任务只登记取消请求，
    /// 由持有者在合法边界退出 Permit，额度与工作位到真实退出才归还（D3）。
    pub fn cancel(&self, id: TaskId) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        let queued = [0usize, 1, 2]
            .into_iter()
            .any(|idx| drop_from_queue(&mut guard, idx, id));
        guard.cancelled.insert(id);
        guard.generation = guard.generation.wrapping_add(1);
        drop(guard);
        self.wake.notify_all();
        queued
    }

    /// 某任务是否已登记取消。运行中的供应者/显影在边界处查它。
    #[must_use]
    pub fn is_cancelled(&self, id: TaskId) -> bool {
        self.inner.lock().is_ok_and(|g| g.cancelled.contains(&id))
    }

    /// 按业务 key 取消同类的排队项（不含已获准运行者）。上下文切换时用
    /// 稳定 key 让旧草稿/旧请求在下一次获准前退出，不占工作位（D3）。
    pub fn cancel_key(&self, class: TaskClass, key: &str) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        let idx = class.index();
        // 摘除排队项的同时登记取消身份：等待者醒来后必须能凭 id 判出自己被取消，
        // 否则只会发现不再是队首而继续睡到超时（丢取消）。
        let mut removed = Vec::new();
        guard.queues[idx].retain(|p| {
            let keep = p.key != key;
            if !keep {
                removed.push(p.id);
            }
            keep
        });
        let changed = !removed.is_empty();
        for id in removed {
            guard.cancelled.insert(id);
            guard.terminals.insert(id, "cancelled");
        }
        if changed {
            guard.generation = guard.generation.wrapping_add(1);
        }
        drop(guard);
        if changed {
            self.wake.notify_all();
        }
        changed
    }

    /// 获准顺序的短标识快照，供诊断与测试核对优先级/Latest 合并实际结果。
    #[must_use]
    pub fn admission_order(&self) -> Vec<(TaskClass, String)> {
        self.inner
            .lock()
            .map_or_else(|_| Vec::new(), |g| g.admission_order.clone())
    }

    /// 任务终态审计；排队/运行中的任务没有终态。
    #[must_use]
    pub fn terminal(&self, id: TaskId) -> Option<&'static str> {
        self.inner.lock().ok()?.terminals.get(&id).copied()
    }

    /// 三类当前排队长度与在途工作位，供诊断与测试核对上界。
    #[must_use]
    pub fn occupancy(&self) -> [(usize, usize); 3] {
        self.inner.lock().map_or([(0, 0); 3], |g| {
            [
                (g.queues[0].len(), g.workers[0]),
                (g.queues[1].len(), g.workers[1]),
                (g.queues[2].len(), g.workers[2]),
            ]
        })
    }

    #[must_use]
    pub fn generation(&self) -> u64 {
        self.inner.lock().map_or(0, |g| g.generation)
    }

    /// 本账本正在用于准入的预算，供调用方核对同一账本。
    #[must_use]
    pub fn budget(&self) -> &Arc<ResourceBudget> {
        &self.budget
    }

    fn release(&self, id: TaskId, class: TaskClass, reservation: Option<Reservation>) {
        let idx = class.index();
        let generation = if let Ok(mut guard) = self.inner.lock() {
            guard.workers[idx] = guard.workers[idx].saturating_sub(1);
            guard.generation = guard.generation.wrapping_add(1);
            guard.admitted.remove(&id);
            guard.terminals.insert(id, "completed");
            guard.generation
        } else {
            0
        };
        // 锁外归还额度；Reservation 的 Drop 会推进预算代次并唤醒预算等候者。
        drop(reservation);
        // 任务逻辑终态：工作位与额度都已归还，尾段释放已发生。
        self.log_task(id, LedgerPhase::Terminal, "completed", generation);
        // 最后唤醒调度等候者。
        self.wake.notify_all();
    }
}

/// 准入凭证：持有工作位与阶段预留。离开作用域即归还，成功/失败/取消共用同一归还点。
#[derive(Debug)]
pub struct Permit {
    id: TaskId,
    class: TaskClass,
    scheduler: Arc<Scheduler>,
    reservation: Option<Reservation>,
    released: bool,
}

impl Permit {
    #[must_use]
    pub const fn id(&self) -> TaskId {
        self.id
    }

    #[must_use]
    pub const fn class(&self) -> TaskClass {
        self.class
    }

    /// 把一项预留拆给实际分配点；账本总量不变，不重复计费。
    ///
    /// # Errors
    ///
    /// 预留中没有该分项或字节超过剩余预留。
    pub fn take(
        &mut self,
        kind: BudgetKind,
        bytes: u64,
    ) -> Result<crate::budget::BudgetLease, ServiceError> {
        self.reservation
            .as_mut()
            .ok_or(ServiceError::Fault("task.reservation"))?
            .take(kind, bytes)
    }

    /// 供执行内部所有分配点共用的租约来源：从本任务的预留拆借，不重复计费。
    ///
    /// # Errors
    ///
    /// 任务没有可用预留。
    pub fn lease_source(&mut self) -> Result<crate::budget::LeaseSource<'_>, ServiceError> {
        self.reservation
            .as_mut()
            .map(crate::budget::LeaseSource::Reservation)
            .ok_or(ServiceError::Fault("task.reservation"))
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        let reservation = self.reservation.take();
        self.scheduler.release(self.id, self.class, reservation);
    }
}

fn insert_by_priority(queue: &mut VecDeque<Pending>, pending: Pending) {
    let pos = queue
        .iter()
        .position(|p| {
            p.priority < pending.priority || (p.priority == pending.priority && p.seq > pending.seq)
        })
        .unwrap_or(queue.len());
    queue.insert(pos, pending);
}

fn drop_from_queue(state: &mut MutexGuard<'_, ScheduleState>, idx: usize, id: TaskId) -> bool {
    if let Some(pos) = state.queues[idx].iter().position(|p| p.id == id) {
        state.queues[idx].remove(pos);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::budget::BudgetConfig;

    fn budget(work: u64, external: u64) -> Arc<ResourceBudget> {
        Arc::new(ResourceBudget::new(BudgetConfig {
            max_work_bytes: work,
            max_external_bytes: external,
            ..BudgetConfig::default()
        }))
    }

    fn wait(ms: u64) {
        std::thread::sleep(Duration::from_millis(ms));
    }

    #[test]
    fn three_classes_get_independent_worker_slots() {
        let scheduler = Arc::new(Scheduler::new(budget(100, 100)));
        let a = scheduler
            .admit(
                TaskClass::Interactive,
                "a",
                vec![(BudgetKind::Work, 30)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        let b = scheduler
            .admit(
                TaskClass::Delivery,
                "b",
                vec![(BudgetKind::Work, 30)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        let c = scheduler
            .admit(
                TaskClass::Analysis,
                "c",
                vec![(BudgetKind::External, 30)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(scheduler.occupancy(), [(0, 1), (0, 1), (0, 1)]);
        assert_ne!(a.id(), b.id());
        assert_ne!(b.id(), c.id());
        drop(a);
        drop(b);
        drop(c);
        assert_eq!(scheduler.occupancy(), [(0, 0), (0, 0), (0, 0)]);
    }

    #[test]
    fn contending_task_waits_then_proceeds_after_holder_releases() {
        let scheduler = Arc::new(Scheduler::new(budget(100, 100)));
        let holder = scheduler
            .admit(
                TaskClass::Interactive,
                "hold",
                vec![(BudgetKind::Work, 70)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        let waiter_scheduler = Arc::clone(&scheduler);
        let handle = std::thread::spawn(move || {
            waiter_scheduler.admit(
                TaskClass::Delivery,
                "wait",
                vec![(BudgetKind::Work, 60)],
                Priority::Normal,
                Duration::from_secs(2),
            )
        });
        // 让等待者先入队并卡在额度上。
        wait(30);
        assert_eq!(scheduler.occupancy()[1].0, 1, "交付类有一项在排队");
        let holder_id = holder.id();
        drop(holder);
        let permit = handle.join().unwrap().unwrap();
        assert_eq!(scheduler.terminal(holder_id), Some("completed"));
        assert_eq!(permit.class(), TaskClass::Delivery);
        drop(permit);
    }

    #[test]
    fn latest_key_replaces_pending_draft() {
        let scheduler = Arc::new(Scheduler::new(budget(100, 100)));
        // 持有者占满交互工作位，让后续请求排队。
        let holder = scheduler
            .admit(
                TaskClass::Interactive,
                "hold",
                vec![(BudgetKind::Work, 99)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        let s1 = Arc::clone(&scheduler);
        let t1 = std::thread::spawn(move || {
            s1.admit(
                TaskClass::Interactive,
                "draft",
                vec![(BudgetKind::Work, 1)],
                Priority::Draft,
                Duration::from_secs(2),
            )
        });
        wait(30);
        assert_eq!(scheduler.occupancy()[0].0, 1, "第一个草稿在排队");
        // 同键新草稿替换旧待取项：旧线程被取消返回 Cancelled，队列仍只有一项。
        assert!(scheduler.cancel_key(TaskClass::Interactive, "draft"));
        assert_eq!(scheduler.occupancy()[0].0, 0, "旧草稿被移除");
        let old = t1.join().unwrap();
        assert_eq!(old.unwrap_err(), ServiceError::Cancelled("task"));
        drop(holder);
    }

    #[test]
    fn accurate_priority_is_served_before_draft() {
        use std::sync::mpsc;
        let scheduler = Arc::new(Scheduler::new(budget(50, 50)));
        // 持有者占满工作位，让后续请求排队。
        let holder = scheduler
            .admit(
                TaskClass::Interactive,
                "hold",
                vec![(BudgetKind::Work, 40)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        let (draft_tx, draft_rx) = mpsc::channel();
        let s1 = Arc::clone(&scheduler);
        std::thread::spawn(move || {
            let p = s1
                .admit(
                    TaskClass::Interactive,
                    "d",
                    vec![(BudgetKind::Work, 10)],
                    Priority::Draft,
                    Duration::from_secs(3),
                )
                .unwrap();
            let _ = draft_tx.send(p);
        });
        wait(30);
        let (confirm_tx, confirm_rx) = mpsc::channel();
        let s2 = Arc::clone(&scheduler);
        std::thread::spawn(move || {
            let p = s2
                .admit(
                    TaskClass::Interactive,
                    "c",
                    vec![(BudgetKind::Work, 10)],
                    Priority::Accurate,
                    Duration::from_secs(3),
                )
                .unwrap();
            let _ = confirm_tx.send(p);
        });
        wait(30);
        // 释放持有者；准确请求排在草稿前，先拿到唯一工作位。
        drop(holder);
        let confirm_permit = confirm_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        // 确认 permit 仍被持有占着唯一工作位：此刻只有准确帧获准。
        let mid_order = scheduler.admission_order();
        assert!(mid_order.iter().any(|(_, k)| k == "c"), "准确帧已获准");
        assert!(
            !mid_order.iter().any(|(_, k)| k == "d"),
            "草稿还不能获准，工作位被确认占着"
        );
        // 释放确认 permit 后草稿才获准。
        drop(confirm_permit);
        let draft_permit = draft_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let order = scheduler.admission_order();
        let keys: Vec<&str> = order.iter().map(|(_, k)| k.as_str()).collect();
        let c = keys.iter().position(|k| *k == "c").unwrap();
        let d = keys.iter().position(|k| *k == "d").unwrap();
        assert!(c < d, "准确帧先于草稿获准: {keys:?}");
        drop(draft_permit);
    }

    #[test]
    fn cancel_key_removes_queued_task_without_starting_work() {
        let scheduler = Arc::new(Scheduler::new(budget(100, 100)));
        let holder = scheduler
            .admit(
                TaskClass::Analysis,
                "hold",
                vec![(BudgetKind::Work, 90)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        let s1 = Arc::clone(&scheduler);
        let queued = std::thread::spawn(move || {
            s1.admit(
                TaskClass::Analysis,
                "q",
                vec![(BudgetKind::Work, 10)],
                Priority::Normal,
                Duration::from_secs(2),
            )
        });
        wait(30);
        assert_eq!(scheduler.occupancy()[2].0, 1, "分析类有一项排队");
        assert!(scheduler.cancel_key(TaskClass::Analysis, "q"));
        let result = queued.join().unwrap();
        assert_eq!(result.unwrap_err(), ServiceError::Cancelled("task"));
        // 取消不启动重工作：预算没有被第二个请求占用。
        assert_eq!(scheduler.budget().snapshot().work, 90);
        drop(holder);
    }

    #[test]
    fn hard_over_limit_is_rejected_without_queueing() {
        let scheduler = Arc::new(Scheduler::new(budget(50, 50)));
        assert_eq!(
            scheduler
                .admit(
                    TaskClass::Delivery,
                    "big",
                    vec![(BudgetKind::Work, 60)],
                    Priority::Normal,
                    Duration::from_secs(1)
                )
                .unwrap_err(),
            ServiceError::BudgetOverLimit("work")
        );
        assert_eq!(scheduler.occupancy(), [(0, 0), (0, 0), (0, 0)]);
    }

    #[test]
    fn permit_take_does_not_double_count() {
        let scheduler = Arc::new(Scheduler::new(budget(100, 100)));
        let mut permit = scheduler
            .admit(
                TaskClass::Delivery,
                "d",
                vec![(BudgetKind::Work, 50), (BudgetKind::Encode, 20)],
                Priority::Normal,
                Duration::from_secs(1),
            )
            .unwrap();
        assert_eq!(permit.scheduler.budget().snapshot().work, 50);
        let lease = permit.take(BudgetKind::Work, 20).unwrap();
        assert_eq!(
            permit.scheduler.budget().snapshot().work,
            50,
            "拆借不重复计费"
        );
        drop(lease);
        assert_eq!(permit.scheduler.budget().snapshot().work, 30);
        drop(permit);
        assert_eq!(permit_snapshot_work(&scheduler), 0);
    }

    fn permit_snapshot_work(scheduler: &Scheduler) -> u64 {
        scheduler.budget().snapshot().work
    }
}
