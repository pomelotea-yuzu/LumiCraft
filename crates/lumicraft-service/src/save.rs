//! 保存队列与保存状态（任务 1.3）。
//!
//! 队列解决的是三个真实问题，而不是"后台写一下"：
//! 1. **合并**：连续提交时，尚未开写的旧待办被新修订替换——同一张图不该把中间态逐个落盘；
//!    已经开始写的（在途）不撤销，因为它可能已经进了事务。
//! 2. **归属**：完成通知带着任务编号回来，只有与在途任务一致的回执才能改状态。迟到的
//!    成功通知**不得**把当前确认修订标成"已保存"（设计 §2、W03）。
//! 3. **离页**：换图／退出要能等到"这一版到底落没落"，失败时留在当前页并可重试；
//!    明确放弃只移除未开写的待办，不回滚已提交的事务。
//!
//! 写盘发生在独立线程里，服务状态锁与 UI 都不参与事务（设计 §2）。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lumicraft_core::{EditDocument, ImageVersions};

use crate::archive::{
    Archive, ArchiveError, HistoryPosition, HistoryStepRecord, SourceBinding, VariantSave,
};
use crate::confirm::SaveTicket;

/// 队列里的一次保存待办。
#[derive(Debug, Clone, PartialEq)]
pub struct SaveTask {
    pub id: u64,
    pub binding: SourceBinding,
    /// 该修订所属方案；不同方案的同号修订不得合并或在回执时互相冒充。
    pub variant_id: String,
    pub revision: u64,
    pub document: EditDocument,
    pub versions: ImageVersions,
    /// V3-02：与文档同事务落盘的历史步骤与位置。留空的对象路径不带历史。
    pub history: Option<TaskHistory>,
}

/// 一次保存携带的历史负载。
#[derive(Debug, Clone, PartialEq)]
pub struct TaskHistory {
    /// 可落盘的完整步骤集合（当前步 + 两栈引用的所有步骤）。
    pub steps: Vec<HistoryStepRecord>,
    pub position: HistoryPosition,
}

/// 对外可见的保存状态。UI 只显示这四种加上"未接入存档"。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    /// 没有接入存档（诊断入口、只读场景）：编辑可用，持久化不可用。
    Detached,
    /// 当前确认修订已成功落库。
    Saved { revision: u64 },
    /// 有已确认但尚未落库的修订。
    Unsaved { revision: u64 },
    /// 正在写这一版。
    Saving { revision: u64 },
    /// 这一版写失败，可重试。稳定码不带路径。
    Failed { revision: u64, code: &'static str },
}

impl SaveState {
    /// 是否还有"没落定"的编辑（离页判据）。
    #[must_use]
    pub const fn is_pending(&self) -> bool {
        matches!(
            self,
            Self::Unsaved { .. } | Self::Saving { .. } | Self::Failed { .. }
        )
    }

    #[must_use]
    pub const fn revision(&self) -> Option<u64> {
        match self {
            Self::Saved { revision }
            | Self::Unsaved { revision }
            | Self::Saving { revision }
            | Self::Failed { revision, .. } => Some(*revision),
            Self::Detached => None,
        }
    }
}

/// 已展示给用户的失败保存：只带一次性凭据与目标归属，不带路径或文档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailedSave {
    pub token: u64,
    pub revision: u64,
    pub variant_id: String,
    pub code: &'static str,
}

/// 就地重试的拒绝原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryReject {
    Stale,
    Duplicate,
}

/// 明确放弃的结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AbandonOutcome {
    /// 被移除的未开写待办数。
    pub removed: usize,
    /// 仍在途的修订号（等待它自己落定，不回滚）。
    pub in_flight: Option<u64>,
}

/// 回执处理结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AckOutcome {
    /// 该回执对应的任务仍在途，状态已更新。
    Applied { saved_revision: Option<u64> },
    /// 回执属于已结束或被替换的任务：丢弃，不改状态。
    Ignored(&'static str),
}

type TargetKey = (SourceBinding, String);

/// 单个（绑定, 版本）目标下的保存账：待写、在途、失败与已保存头互不串扰。
#[derive(Debug, Clone, Default)]
struct TargetState {
    saved_revision: Option<u64>,
    saved_token: Option<String>,
    confirmed: Option<u64>,
    last_failure: Option<(u64, &'static str)>,
    /// 最近一次失败的完整任务：重试不依赖 UI 还留着那份编辑状态。
    failed_task: Option<SaveTask>,
    /// 本次失败任务的一次性凭据。重排成功后立即消费，迟到凭据不得复用。
    failure_token: Option<u64>,
    default_save_id: Option<i64>,
}

impl TargetState {
    fn clear_failure(&mut self) {
        self.last_failure = None;
        self.failed_task = None;
        self.failure_token = None;
    }
}

#[derive(Debug, Default)]
struct QueueInner {
    next_id: u64,
    pending: VecDeque<SaveTask>,
    in_flight: Option<SaveTask>,
    /// 按（照片绑定, 版本 ID）分账的权威保存头与失败证据。
    targets: HashMap<TargetKey, TargetState>,
    /// 当前挂接会话的目标（绑定, 版本）。换图/换版只切它，不清别的目标在途记录。
    current: Option<TargetKey>,
    sealed: bool,
    /// 用户明确放弃过未落盘编辑（新入队保存会清除此标记）。
    abandoned: bool,
}

impl QueueInner {
    fn current_target(&self) -> Option<&TargetKey> {
        self.current.as_ref()
    }

    fn current_state(&self) -> Option<&TargetState> {
        self.current.as_ref().and_then(|key| self.targets.get(key))
    }

    fn target(&self, key: &TargetKey) -> Option<&TargetState> {
        self.targets.get(key)
    }

    fn target_mut(&mut self, key: &TargetKey) -> &mut TargetState {
        self.targets.entry(key.clone()).or_default()
    }
}

/// 保存队列。可跨线程克隆（工作线程与 UI 共用同一个）。
#[derive(Debug, Default)]
pub struct SaveQueue {
    inner: Mutex<QueueInner>,
    changed: Condvar,
    stop: AtomicBool,
}

impl SaveQueue {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 绑定到一张照片与版本。`persisted` 是存档里已成功的修订号（无档传 `None`）。
    /// 不丢弃其他目标仍在途的任务，避免换图后维护排空误判为空闲。
    pub fn attach(&self, binding: SourceBinding, persisted: Option<u64>, variant_id: String) {
        let mut q = self.lock();
        q.pending.clear();
        let key = (binding, variant_id);
        let state = q.target_mut(&key);
        state.saved_revision = persisted;
        state.saved_token = None;
        state.confirmed = persisted;
        state.clear_failure();
        state.default_save_id = None;
        q.current = Some(key);
        q.sealed = false;
        self.changed.notify_all();
    }

    /// 会话解除（换图、关闭）：清空未开写的待办，保留在途记录由 `drain` 等待。
    pub fn detach(&self) {
        let mut q = self.lock();
        q.pending.clear();
        if let Some(key) = q.current.take() {
            let state = q.target_mut(&key);
            state.confirmed = None;
            state.default_save_id = None;
            state.clear_failure();
        }
        q.sealed = false;
        self.changed.notify_all();
    }

    /// 标记存档不可写（记录不可解释）：后续入队一律拒绝。
    pub fn seal(&self) {
        self.lock().sealed = true;
    }

    /// 确认修订变了 ⇒ 入队一次保存。同图未开写的旧待办被替换（合并）。
    ///
    /// 返回 `false` 表示被拒绝：封档、修订 0（基线不写库）或与已保存版本相同。
    pub fn enqueue(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> bool {
        self.enqueue_with_history(binding, variant_id, revision, document, versions, None)
    }

    /// V3-02：带历史入队；合并时新待办替换同目标旧待办，历史随之一起更新。
    pub fn enqueue_with_history(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        history: Option<TaskHistory>,
    ) -> bool {
        let mut q = self.lock();
        if Self::enqueue_locked(
            &mut q, binding, variant_id, revision, document, versions, history,
        )
        .is_none()
        {
            return false;
        }
        q.abandoned = false;
        self.changed.notify_all();
        true
    }

    /// 确认点签发保存票：成功排队返回带队列编号的票，拒绝返回 `None`。
    #[allow(
        clippy::too_many_arguments,
        reason = "入队字段与既有保存任务一一对应，签名保持调用方可读"
    )]
    pub fn enqueue_with_history_ticket(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        history: Option<TaskHistory>,
        mut ticket: Option<SaveTicket>,
    ) -> Option<SaveTicket> {
        let mut q = self.lock();
        let id = Self::enqueue_locked(
            &mut q, binding, variant_id, revision, document, versions, history,
        )?;
        self.changed.notify_all();
        let ticket = ticket.as_mut()?;
        ticket.id = id;
        ticket.queued = true;
        Some(ticket.clone())
    }

    fn enqueue_locked(
        q: &mut QueueInner,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
        history: Option<TaskHistory>,
    ) -> Option<u64> {
        if revision == 0 || q.sealed {
            return None;
        }
        let key = (binding.clone(), variant_id.to_string());
        // 已保存头不倒退；已落盘范围内迟到的旧票不得修改确认状态。
        if q.target(&key)
            .and_then(|state| state.saved_revision)
            .is_some_and(|saved| saved >= revision)
        {
            return None;
        }
        // 同目标已有更新的待办、在途或失败证据时，旧票整张拒绝：
        // 不删除待写新修订、不回退确认头、不清除失败凭据。
        let mut newest: Option<u64> = None;
        for task in q
            .pending
            .iter()
            .filter(|task| Self::task_on_target(task, &key))
        {
            newest = Some(newest.map_or(task.revision, |value| value.max(task.revision)));
        }
        if let Some(task) = q
            .in_flight
            .as_ref()
            .filter(|task| Self::task_on_target(task, &key))
        {
            newest = Some(newest.map_or(task.revision, |value| value.max(task.revision)));
        }
        if let Some(task) = q.target(&key).and_then(|state| state.failed_task.as_ref()) {
            newest = Some(newest.map_or(task.revision, |value| value.max(task.revision)));
        }
        if newest.is_some_and(|value| value >= revision) {
            return None;
        }
        q.pending.retain(|task| !Self::task_on_target(task, &key));
        q.next_id += 1;
        let id = q.next_id;
        q.pending.push_back(SaveTask {
            id,
            binding: binding.clone(),
            variant_id: variant_id.to_string(),
            revision,
            document: document.clone(),
            versions: versions.clone(),
            history,
        });
        let state = q.target_mut(&key);
        state.confirmed = Some(revision);
        // 更新的确认修订取代旧失败；更旧的票在上面已被拒绝，不会走到这里。
        state.clear_failure();
        Some(id)
    }

    fn task_on_target(task: &SaveTask, key: &TargetKey) -> bool {
        task.binding == key.0 && task.variant_id == key.1
    }

    fn max_revision(left: Option<u64>, right: Option<u64>) -> Option<u64> {
        match (left, right) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// 首存空键完成后归并到档库分配的真实方案 ID：当前会话、目标账与同图待办一致迁移。
    fn promote_default_target(
        q: &mut QueueInner,
        task: &SaveTask,
        resolved_variant: &str,
    ) -> TargetKey {
        let binding = task.binding.clone();
        let old_key = (binding.clone(), String::new());
        let new_key = (binding.clone(), resolved_variant.to_string());
        let old_state = q.targets.remove(&old_key).unwrap_or_default();
        {
            let state = q.target_mut(&new_key);
            state.default_save_id = old_state.default_save_id.or(state.default_save_id);
            state.confirmed = Self::max_revision(old_state.confirmed, state.confirmed);
            state.saved_revision =
                Self::max_revision(old_state.saved_revision, state.saved_revision);
            if state.saved_token.is_none() {
                state.saved_token = old_state.saved_token;
            }
        }
        for pending in &mut q.pending {
            if pending.binding == binding && pending.variant_id.is_empty() {
                pending.variant_id = resolved_variant.to_string();
            }
        }
        if q.current
            .as_ref()
            .is_some_and(|(current_binding, variant)| {
                current_binding == &binding && variant.is_empty()
            })
        {
            q.current = Some(new_key.clone());
        }
        new_key
    }

    /// 取下一个可执行任务：同一时刻只允许一个在途写。
    pub fn take_next(&self) -> Option<SaveTask> {
        let mut q = self.lock();
        if q.in_flight.is_some() || q.sealed {
            return None;
        }
        let task = q.pending.pop_front()?;
        q.in_flight = Some(task.clone());
        Some(task)
    }

    /// 回执：**只有与在途任务编号一致**的结果才允许改变状态。
    pub fn complete(
        &self,
        id: u64,
        revision: u64,
        result: Result<i64, ArchiveError>,
    ) -> AckOutcome {
        self.complete_inner(id, revision, result.map(|photo_id| (photo_id, None)))
    }

    /// 写入线程回执：成功后同时记录权威新修订令牌与落库方案 ID，供会话与出票读取。
    pub fn complete_saved(
        &self,
        id: u64,
        revision: u64,
        result: Result<VariantSave, ArchiveError>,
    ) -> AckOutcome {
        self.complete_inner(
            id,
            revision,
            result.map(|saved| {
                (
                    saved.photo_id,
                    Some((saved.revision_token, saved.variant_id)),
                )
            }),
        )
    }

    fn complete_inner(
        &self,
        id: u64,
        revision: u64,
        result: Result<(i64, Option<(String, String)>), ArchiveError>,
    ) -> AckOutcome {
        let mut q = self.lock();
        let matches = q
            .in_flight
            .as_ref()
            .is_some_and(|task| task.id == id && task.revision == revision);
        if !matches {
            // 迟到或被替换：丢弃，状态保持"待保存／在途"，绝不标已保存。
            let reason = if q.in_flight.is_none() {
                "no_in_flight"
            } else {
                "superseded"
            };
            self.changed.notify_all();
            return AckOutcome::Ignored(reason);
        }
        let failed = q.in_flight.take();
        let outcome = match result {
            Ok((photo_id, token)) => {
                let Some(task) = failed.as_ref() else {
                    self.changed.notify_all();
                    return AckOutcome::Ignored("no_in_flight");
                };
                let original_key = (task.binding.clone(), task.variant_id.clone());
                let token = token.map(|(token, resolved_variant)| {
                    // 首存空键完成后，档库才分配真实方案 ID：把当前会话、目标账与
                    // 已排队同图任务归并到真实 ID，避免回填后令牌与状态分属两个键。
                    if original_key.1.is_empty() && !resolved_variant.is_empty() {
                        let key = Self::promote_default_target(&mut q, task, &resolved_variant);
                        (token, key, true)
                    } else {
                        (token, original_key.clone(), false)
                    }
                });
                let key = token
                    .as_ref()
                    .map_or_else(|| original_key.clone(), |(_, key, _)| key.clone());
                let mark_default = original_key.1.is_empty()
                    && q.current_target().is_some_and(|current| current == &key);
                let state = q.target_mut(&key);
                if mark_default {
                    state.default_save_id = Some(photo_id);
                }
                let token = token.map(|(token, _, _)| token);
                match state.saved_revision {
                    Some(saved) if saved >= revision => {
                        if saved == revision && state.saved_token.is_none() {
                            state.saved_token = token;
                        }
                    }
                    _ => {
                        state.saved_revision = Some(revision);
                        state.saved_token = token;
                    }
                }
                // 落定的修订已覆盖更早的失败时，清除旧失败证据；更高修订的失败保留。
                let supersedes_failure = state
                    .last_failure
                    .is_none_or(|(failed_rev, _)| revision >= failed_rev)
                    && state
                        .failed_task
                        .as_ref()
                        .is_none_or(|task| revision >= task.revision);
                if supersedes_failure {
                    state.clear_failure();
                }
                let saved = state.saved_revision.unwrap_or(revision);
                AckOutcome::Applied {
                    saved_revision: Some(saved),
                }
            }
            Err(e) => {
                if let Some(task) = failed {
                    let key = (task.binding.clone(), task.variant_id.clone());
                    let state = q.target_mut(&key);
                    state.last_failure = Some((revision, e.stable_code()));
                    state.failure_token = Some(task.id);
                    state.failed_task = Some(task);
                }
                AckOutcome::Applied {
                    saved_revision: None,
                }
            }
        };
        self.changed.notify_all();
        outcome
    }

    /// 重试当前目标最近一次失败的修订。
    pub fn retry(&self) -> Option<SaveTask> {
        let mut q = self.lock();
        let key = q.current_target().cloned()?;
        let task = q.target(&key)?.failed_task.clone()?;
        let state = q.target_mut(&key);
        state.clear_failure();
        let mut task = task;
        q.next_id += 1;
        task.id = q.next_id;
        q.pending.push_front(task.clone());
        self.changed.notify_all();
        Some(task)
    }

    fn same_target(
        task: &SaveTask,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
    ) -> bool {
        &task.binding == binding && task.variant_id == variant_id && task.revision == revision
    }

    /// 本次挂接中默认任务实际提交的记录行；切换挂接时不继承。
    pub(crate) fn default_save_id(&self, binding: &SourceBinding) -> Option<i64> {
        let q = self.lock();
        let key = q.current_target()?;
        if &key.0 != binding {
            return None;
        }
        q.current_state().and_then(|state| state.default_save_id)
    }

    fn visible_failure(
        q: &QueueInner,
        binding: &SourceBinding,
        revision: u64,
    ) -> Option<FailedSave> {
        if q.sealed {
            return None;
        }
        let key = q.current_target()?;
        if &key.0 != binding {
            return None;
        }
        let state = q.target(key)?;
        let task = state.failed_task.as_ref()?;
        if &task.binding != binding || task.revision != revision {
            return None;
        }
        let (_, code) = state
            .last_failure
            .as_ref()
            .filter(|(rev, _)| *rev == revision)?;
        Some(FailedSave {
            token: state.failure_token?,
            revision,
            variant_id: task.variant_id.clone(),
            code,
        })
    }

    /// 保存状态与失败凭据从同一份队列读回。
    pub(crate) fn status_for(
        &self,
        binding: Option<&SourceBinding>,
        confirmed: Option<u64>,
    ) -> (SaveState, Option<FailedSave>, (bool, bool)) {
        let q = self.lock();
        let (Some(binding), Some(rev)) = (binding, confirmed) else {
            return (SaveState::Detached, None, (false, false));
        };
        let Some(key) = q.current_target().filter(|key| &key.0 == binding) else {
            return (SaveState::Detached, None, (false, false));
        };
        let same = |task: &SaveTask| {
            &task.binding == binding && task.variant_id == key.1 && task.revision == rev
        };
        let pending = q.pending.iter().any(same);
        let in_flight = q.in_flight.as_ref().is_some_and(same);
        let failure = (!pending && !in_flight && !self.should_stop())
            .then(|| Self::visible_failure(&q, binding, rev))
            .flatten();
        (
            Self::state_locked(&q, confirmed),
            failure,
            (pending, in_flight),
        )
    }

    /// 不带方案键的失败读取：方案别名由服务层在同一会话锁内判定。
    #[must_use]
    pub fn failed_for_binding(&self, binding: &SourceBinding, revision: u64) -> Option<FailedSave> {
        if self.should_stop() {
            return None;
        }
        Self::visible_failure(&self.lock(), binding, revision)
    }

    /// 凭一次性凭据严格重排原失败任务；不重读当前确认，不走兜底入队。
    ///
    /// # Errors
    ///
    /// 凭据或目标不匹配返回 `RetryReject::Stale`，同目标已有派单返回 `Duplicate`。
    pub fn retry_failed(
        &self,
        token: u64,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
    ) -> Result<SaveTask, RetryReject> {
        let mut q = self.lock();
        let key = (binding.clone(), variant_id.to_string());
        if q.sealed
            || self.should_stop()
            || q.current_target().is_none_or(|current| current != &key)
        {
            return Err(RetryReject::Stale);
        }
        let Some(state) = q.target(&key) else {
            return Err(RetryReject::Stale);
        };
        let Some(task) = state.failed_task.as_ref() else {
            return Err(RetryReject::Stale);
        };
        if state.failure_token != Some(token)
            || !Self::same_target(task, binding, variant_id, revision)
        {
            return Err(RetryReject::Stale);
        }
        if q.pending
            .iter()
            .chain(q.in_flight.iter())
            .any(|task| Self::task_on_target(task, &key) && task.revision == revision)
        {
            return Err(RetryReject::Duplicate);
        }
        let mut task = task.clone();
        q.next_id += 1;
        task.id = q.next_id;
        q.target_mut(&key).clear_failure();
        q.pending.push_front(task.clone());
        self.changed.notify_all();
        Ok(task)
    }

    /// 旧离页入口保留放弃后的当前确认回退，但检查、克隆和兜底派单共用一把锁。
    pub(crate) fn retry_or_wait(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
        document: &EditDocument,
        versions: &ImageVersions,
    ) -> bool {
        let mut q = self.lock();
        let key = (binding.clone(), variant_id.to_string());
        if q.sealed
            || self.should_stop()
            || q.current_target().is_none_or(|current| current != &key)
        {
            return false;
        }
        if q.pending
            .iter()
            .chain(q.in_flight.iter())
            .any(|task| Self::task_on_target(task, &key) && task.revision == revision)
        {
            return true;
        }
        if Self::visible_failure(&q, binding, revision).is_some() {
            let state = q.target_mut(&key);
            let Some(mut task) = state.failed_task.take() else {
                return false;
            };
            state.clear_failure();
            q.next_id += 1;
            task.id = q.next_id;
            q.pending.push_front(task);
        } else if Self::enqueue_locked(
            &mut q, binding, variant_id, revision, document, versions, None,
        )
        .is_none()
        {
            return false;
        }
        self.changed.notify_all();
        true
    }

    /// 当前状态。`confirmed` 是会话的最新确认修订。
    #[must_use]
    pub fn state(&self, confirmed: Option<u64>) -> SaveState {
        Self::state_locked(&self.lock(), confirmed)
    }

    fn state_locked(q: &QueueInner, confirmed: Option<u64>) -> SaveState {
        let Some(key) = q.current_target() else {
            return SaveState::Detached;
        };
        let Some(state) = q.target(key) else {
            return SaveState::Detached;
        };
        let current = confirmed.or(state.confirmed);
        let Some(current) = current else {
            return SaveState::Detached;
        };
        if current == 0 {
            // 修订 0 是会话基线：按设计不写库，因此它天然就是"已保存"。
            return SaveState::Saved { revision: 0 };
        }
        if q.in_flight
            .as_ref()
            .is_some_and(|task| Self::task_on_target(task, key) && task.revision == current)
        {
            return SaveState::Saving { revision: current };
        }
        if let Some((revision, code)) = state.last_failure.filter(|(failed, _)| *failed == current)
        {
            return SaveState::Failed { revision, code };
        }
        if state.saved_revision.is_some_and(|saved| saved >= current) {
            SaveState::Saved { revision: current }
        } else {
            SaveState::Unsaved { revision: current }
        }
    }

    /// 当前归属（照片＋方案）是否有待办或在途写入。
    #[must_use]
    pub fn dirty_for(&self, binding: &SourceBinding, variant_id: &str) -> bool {
        let key = (binding.clone(), variant_id.to_string());
        let q = self.lock();
        q.pending
            .iter()
            .chain(q.in_flight.iter())
            .any(|task| Self::task_on_target(task, &key))
    }

    #[must_use]
    pub fn attached(&self) -> bool {
        self.lock().current_target().is_some()
    }

    /// 是否还有未落定的编辑（离页判据）。
    /// 是否已接入存档。未接入时没有任何东西可等，离页不该被自己的队列卡住。
    #[must_use]
    pub fn is_dirty(&self, confirmed: Option<u64>) -> bool {
        let q = self.lock();
        let Some(key) = q.current_target() else {
            return false;
        };
        let Some(state) = q.target(key) else {
            return false;
        };
        // 未接入存档就没有"待保存"一说；基线（修订 0）天然不需要落库。
        q.in_flight
            .as_ref()
            .is_some_and(|task| Self::task_on_target(task, key))
            || (!q.sealed && q.pending.iter().any(|task| Self::task_on_target(task, key)))
            || state.last_failure.is_some()
            || {
                let current = confirmed.or(state.confirmed);
                current.is_some_and(|value| {
                    value > 0 && state.saved_revision.is_none_or(|s| s < value)
                })
            }
    }

    /// 等待某一修订落定（成功或失败都算落定）。
    #[must_use]
    pub fn wait_for_revision(&self, revision: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut q = self.lock();
        loop {
            // 封档后待办永远不会再写：视为已落定，否则等待方会被自己的队列卡住。
            let settled = q.sealed
                || q.current_state().is_none_or(|state| {
                    state.saved_revision.is_some_and(|s| s >= revision)
                        || state.last_failure.is_some_and(|(r, _)| r >= revision)
                });
            let quiet = q.in_flight.is_none() && (q.sealed || q.pending.is_empty());
            if settled && quiet {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let Ok(next) = self.changed.wait_timeout(q, left) else {
                return false;
            };
            q = next.0;
        }
    }

    /// 等待队列落定：在途任务回执到达且没有未开始的待办。
    ///
    /// 只表示"没有东西在写了"，**不**表示当前修订已保存——调用方还要比对
    /// [`SaveQueue::saved_revision`]，否则旧回执会被当成放行（W03）。
    #[must_use]
    pub fn settle(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut q = self.lock();
        loop {
            if q.in_flight.is_none() && (q.pending.is_empty() || q.sealed) {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let Ok(next) = self.changed.wait_timeout(q, left) else {
                return false;
            };
            q = next.0;
        }
    }

    /// 明确放弃：移除未开始写入的待办，保留在途（不回滚已提交事务）。
    pub fn abandon(&self) -> AbandonOutcome {
        let mut q = self.lock();
        let removed = q.pending.len();
        q.pending.clear();
        if let Some(key) = q.current_target().cloned() {
            q.target_mut(&key).clear_failure();
        }
        let in_flight = q.in_flight.as_ref().map(|t| t.revision);
        q.abandoned = true;
        self.changed.notify_all();
        AbandonOutcome { removed, in_flight }
    }

    /// 用户明确放弃未落盘编辑后、尚无新的待办时，维护门不得因确认头未落盘永久阻塞。
    #[must_use]
    pub fn abandoned_pending(&self) -> bool {
        let q = self.lock();
        q.abandoned && q.pending.is_empty()
    }

    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.lock().pending.len()
    }

    /// 任一目标仍有未解决的保存失败证据。
    #[must_use]
    pub fn has_unresolved_failure(&self) -> bool {
        self.lock().targets.values().any(|state| {
            state.last_failure.is_some()
                || state.failed_task.is_some()
                || state.failure_token.is_some()
        })
    }

    #[must_use]
    pub fn saved_revision(&self) -> Option<u64> {
        self.lock()
            .current_state()
            .and_then(|state| state.saved_revision)
    }

    /// 某绑定／版本／修订成功落盘后的权威修订令牌。
    #[must_use]
    pub fn saved_token_for(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
    ) -> Option<String> {
        let q = self.lock();
        let state = q.target(&(binding.clone(), variant_id.to_string()))?;
        (state.saved_revision == Some(revision))
            .then(|| state.saved_token.clone())
            .flatten()
    }

    /// 当前挂接目标在给定绑定下的版本 ID（含首存空键已归并后的真实 ID）。
    #[must_use]
    pub fn current_variant_for(&self, binding: &SourceBinding) -> Option<String> {
        let q = self.lock();
        let key = q.current_target()?;
        (key.0 == *binding).then(|| key.1.clone())
    }

    #[must_use]
    pub fn in_flight_revision(&self) -> Option<u64> {
        self.lock().in_flight.as_ref().map(|t| t.revision)
    }

    /// 让工作线程停下并退出。
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.changed.notify_all();
    }

    /// V4-02：确认失败重新接回旧库时，允许新写入线程继续取件。
    pub fn resume(&self) {
        self.stop.store(false, Ordering::SeqCst);
        self.changed.notify_all();
    }

    #[must_use]
    pub fn should_stop(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// 等待下一次唤醒（工作线程用）。
    pub fn wait_for_work(&self, timeout: Duration) {
        let q = self.lock();
        let _ = self.changed.wait_timeout(q, timeout);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, QueueInner> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// 失败重试直接用队列里保留的 `failed_task`：不依赖 UI 还留着那份编辑状态，也不重读原片。
/// 保存线程的可控闸门：测试用来固定「已取任务、尚未写库」与「已在途 + 新待办」时序。
#[derive(Debug, Default)]
pub struct SaveGate {
    inner: Mutex<SaveGateInner>,
    changed: Condvar,
}

#[derive(Debug, Default)]
struct SaveGateInner {
    hold_next: usize,
    waiting: usize,
    permits: usize,
}

impl SaveGate {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 让接下来的 `count` 次保存在线程取到任务后暂停，直到 [`Self::release`] 放行。
    pub fn hold_next(&self, count: usize) {
        let mut inner = self.lock();
        inner.hold_next = inner.hold_next.saturating_add(count);
        self.changed.notify_all();
    }

    /// 工作线程在真正写库前调用；未设置暂停时只过一把短锁。
    pub fn before_write(&self) {
        let mut inner = self.lock();
        if inner.hold_next == 0 {
            return;
        }
        inner.hold_next -= 1;
        inner.waiting += 1;
        self.changed.notify_all();
        while inner.permits == 0 {
            inner = match self.changed.wait(inner) {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        inner.permits -= 1;
        inner.waiting -= 1;
        self.changed.notify_all();
    }

    /// 等待至少一次保存停在写库前。
    #[must_use]
    pub fn wait_paused(&self, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut inner = self.lock();
        loop {
            if inner.waiting > 0 {
                return true;
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let Ok(next) = self.changed.wait_timeout(inner, left) else {
                return false;
            };
            inner = next.0;
        }
    }

    /// 放行指定数量的暂停保存。
    pub fn release(&self, count: usize) {
        let mut inner = self.lock();
        inner.permits = inner.permits.saturating_add(count);
        self.changed.notify_all();
    }

    /// 清除暂停并放行所有等待者（夹具退出或测试收尾用）。
    pub fn clear(&self) {
        let mut inner = self.lock();
        inner.hold_next = 0;
        inner.permits = inner.permits.saturating_add(inner.waiting.max(1));
        self.changed.notify_all();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SaveGateInner> {
        match self.inner.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }
}

/// 后台写入线程的句柄：`Drop` 即停线程。
#[derive(Debug)]
pub struct SaveWorker {
    thread: Option<std::thread::JoinHandle<()>>,
    queue: Arc<SaveQueue>,
    gate: Arc<SaveGate>,
}

impl Drop for SaveWorker {
    fn drop(&mut self) {
        self.gate.clear();
        self.queue.request_stop();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl SaveWorker {
    /// 启动一个写入线程。轮询而非纯事件驱动：`take_next` 依赖队列状态，
    /// 100 ms 的自旋上限保证即使通知丢失也不会永远搁置待办。
    /// # Errors
    ///
    /// 后台写入线程创建失败时返回错误，调用方不得假装保存仍会落盘。
    pub fn start(archive: Arc<Archive>, queue: Arc<SaveQueue>) -> std::io::Result<Self> {
        Self::start_with_gate(archive, queue, Arc::new(SaveGate::new()))
    }

    /// 带可控闸门启动；产品默认无暂停，闸门只被测试或诊断使用。
    ///
    /// # Errors
    ///
    /// 后台写入线程创建失败时返回错误。
    pub fn start_with_gate(
        archive: Arc<Archive>,
        queue: Arc<SaveQueue>,
        gate: Arc<SaveGate>,
    ) -> std::io::Result<Self> {
        let worker_queue = Arc::clone(&queue);
        let worker_gate = Arc::clone(&gate);
        let thread = std::thread::Builder::new()
            .name("lumicraft-archive-writer".to_string())
            .spawn(move || {
                while !worker_queue.should_stop() {
                    match worker_queue.take_next() {
                        Some(task) => {
                            worker_gate.before_write();
                            let variant =
                                (!task.variant_id.is_empty()).then_some(task.variant_id.as_str());
                            let history = task.history.as_ref().map(|h| {
                                (task.variant_id.as_str(), h.steps.as_slice(), &h.position)
                            });
                            let result = archive.save_variant_history(
                                &task.binding,
                                variant,
                                task.revision,
                                &task.document,
                                &task.versions,
                                history,
                            );
                            if let Err(error) = &result {
                                // 写失败不能静默：step 详情只进 stderr，不进状态码。
                                eprintln!(
                                    "lumicraft-archive: save r{} 失败: {error:?}",
                                    task.revision
                                );
                            }
                            worker_queue.complete_saved(task.id, task.revision, result);
                        }
                        None => worker_queue.wait_for_work(Duration::from_millis(100)),
                    }
                }
                // 停机前把已排队且能写的最后一版写完（安全退出，不静默丢编辑）
                while let Some(task) = worker_queue.take_next() {
                    worker_gate.before_write();
                    let variant = (!task.variant_id.is_empty()).then_some(task.variant_id.as_str());
                    let history = task
                        .history
                        .as_ref()
                        .map(|h| (task.variant_id.as_str(), h.steps.as_slice(), &h.position));
                    let result = archive.save_variant_history(
                        &task.binding,
                        variant,
                        task.revision,
                        &task.document,
                        &task.versions,
                        history,
                    );
                    worker_queue.complete_saved(task.id, task.revision, result);
                }
            });
        Ok(Self {
            thread: Some(thread?),
            queue,
            gate,
        })
    }

    pub fn join(mut self) {
        self.queue.request_stop();
        self.gate.clear();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{AbandonOutcome, AckOutcome, SaveQueue, SaveState};
    use crate::archive::SourceBinding;
    use lumicraft_core::{Domain, EditDocument, ImageVersions, ParamKey, ParamValue, SourceKind};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    fn binding(tag: &str) -> SourceBinding {
        SourceBinding::new(PathBuf::from(format!("/tmp/{tag}.NEF")), tag.repeat(64))
    }

    fn versions() -> ImageVersions {
        ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: Some("1".into()),
            codec_policy: "2".into(),
        }
    }

    fn doc(ev: f32) -> EditDocument {
        let mut d = EditDocument::baseline();
        d.global
            .insert(
                &ParamKey::new(Domain::Exposure, "ev"),
                ParamValue::F32(ev),
                SourceKind::Raw,
            )
            .unwrap();
        d
    }

    #[test]
    fn baseline_revision_is_never_enqueued() {
        let q = SaveQueue::new();
        q.attach(binding("base"), None, String::new());
        assert!(!q.enqueue(
            &binding("base"),
            "",
            0,
            &EditDocument::baseline(),
            &versions()
        ));
        assert_eq!(q.pending_count(), 0);
        assert_eq!(q.state(Some(0)), SaveState::Saved { revision: 0 });
    }

    #[test]
    fn attach_resets_previous_photos_confirmed_revision() {
        let q = SaveQueue::new();
        q.attach(binding("old"), None, String::new());
        assert!(q.enqueue(&binding("old"), "", 4, &doc(0.4), &versions()));
        assert_eq!(q.state(None), SaveState::Unsaved { revision: 4 });
        // 换图时新会话的确认修订就是新档的修订；上一张图的编号不得带过来。
        q.attach(binding("new"), None, String::new());
        assert_eq!(q.state(Some(0)), SaveState::Saved { revision: 0 });
        assert!(!q.is_dirty(None));
    }

    #[test]
    fn unattached_queue_reports_detached() {
        let q = SaveQueue::new();
        assert_eq!(q.state(Some(3)), SaveState::Detached);
        assert!(!q.is_dirty(Some(3)));
    }

    #[test]
    #[allow(clippy::cast_precision_loss, reason = "修订号远小于 2^24")]
    fn same_photo_pending_tasks_are_coalesced_to_the_newest() {
        let b = binding("coalesce");
        let q = SaveQueue::new();
        q.attach(b.clone(), None, String::new());
        for rev in 1..=4 {
            assert!(q.enqueue(&b, "", rev, &doc(rev as f32), &versions()));
        }
        assert_eq!(q.pending_count(), 1, "未开写的旧待办必须被合并掉");
        let task = q.take_next().unwrap();
        assert_eq!(task.revision, 4, "合并后写的是最新一版");
        assert_eq!(q.take_next(), None, "同一时刻只允许一个在途写");
        assert_eq!(q.state(Some(4)), SaveState::Saving { revision: 4 });
    }

    #[test]
    fn different_photos_do_not_merge() {
        let a = binding("a");
        let b = binding("b");
        let q = SaveQueue::new();
        q.attach(a.clone(), None, String::new());
        q.enqueue(&a, "", 1, &doc(1.0), &versions());
        q.enqueue(&b, "", 7, &doc(2.0), &versions());
        assert_eq!(q.pending_count(), 2, "切图后的编辑属于另一条记录");
    }

    #[test]
    fn late_ack_cannot_mark_a_newer_revision_saved() {
        let b = binding("late");
        let q = SaveQueue::new();
        q.attach(b.clone(), None, String::new());
        q.enqueue(&b, "", 1, &doc(1.0), &versions());
        let task = q.take_next().unwrap();
        // 在途期间用户又提交了第 2 版
        q.enqueue(&b, "", 2, &doc(2.0), &versions());
        assert_eq!(
            q.state(Some(2)),
            SaveState::Unsaved { revision: 2 },
            "在途写的是第 1 版，第 2 版只能算未保存"
        );
        let ack = q.complete(task.id, 1, Ok(11));
        assert_eq!(
            ack,
            AckOutcome::Applied {
                saved_revision: Some(1)
            }
        );
        assert_eq!(
            q.state(Some(2)),
            SaveState::Unsaved { revision: 2 },
            "第 1 版的成功回执不能把第 2 版标成已保存"
        );
        assert!(q.is_dirty(Some(2)));
        // 第 2 版落定
        let second = q.take_next().unwrap();
        assert_eq!(second.revision, 2);
        q.complete(second.id, 2, Ok(12));
        assert_eq!(q.state(Some(2)), SaveState::Saved { revision: 2 });
        assert!(!q.is_dirty(Some(2)));
        assert!(q.wait_for_revision(2, Duration::from_secs(1)));
        // 重复回执（同任务重放）被丢弃
        assert_eq!(
            q.complete(second.id, 2, Ok(12)),
            AckOutcome::Ignored("no_in_flight")
        );
    }

    #[test]
    fn saved_revision_never_regresses() {
        let b = binding("regress");
        let q = SaveQueue::new();
        q.attach(b.clone(), Some(9), String::new());
        assert_eq!(q.state(Some(9)), SaveState::Saved { revision: 9 });
        // 打开后修订从持久化值继续，第 9 版不需要重写
        assert!(!q.enqueue(&b, "", 9, &doc(1.0), &versions()));
        assert!(q.enqueue(&b, "", 10, &doc(1.0), &versions()));
        let task = q.take_next().unwrap();
        q.complete(task.id, 10, Ok(1));
        assert_eq!(q.saved_revision(), Some(10));
        // 迟到的第 5 版回执：既不改已保存版本，也不倒退
        assert!(matches!(
            q.complete(task.id + 500, 5, Ok(1)),
            AckOutcome::Ignored(_)
        ));
        assert_eq!(q.saved_revision(), Some(10));
    }

    #[test]
    fn failure_keeps_dirty_state_and_retry_requeues_the_same_revision() {
        let b = binding("fail");
        let q = SaveQueue::new();
        q.attach(b.clone(), None, String::new());
        q.enqueue(&b, "", 3, &doc(3.0), &versions());
        let task = q.take_next().unwrap();
        q.complete(task.id, 3, Err(ArchiveErrorLike::write()));
        assert_eq!(
            q.state(Some(3)),
            SaveState::Failed {
                revision: 3,
                code: "service.archive.write_failed"
            }
        );
        assert!(q.is_dirty(Some(3)), "失败仍算未落定的编辑");
        let retry = q.retry().expect("失败可重试");
        assert_eq!(retry.revision, 3);
        let again = q.take_next().unwrap();
        assert_eq!(again.id, retry.id);
        q.complete(again.id, 3, Ok(2));
        assert_eq!(q.state(Some(3)), SaveState::Saved { revision: 3 });
        assert_eq!(q.saved_revision(), Some(3));
    }

    #[test]
    fn leave_waits_for_the_exact_retry_in_queue_and_after_worker_take() {
        let b = binding("ui04-exact");
        let q = SaveQueue::new();
        q.attach(b.clone(), Some(2), String::new());
        let original = doc(3.0);
        let versions = versions();
        assert!(q.enqueue(&b, "", 3, &original, &versions));
        let first = q.take_next().unwrap();
        q.complete(first.id, 3, Err(ArchiveErrorLike::write()));
        let failed = q.failed_for_binding(&b, 3).unwrap();
        let retry = q.retry_failed(failed.token, &b, "", 3).unwrap();
        let (state, credential, work) = q.status_for(Some(&b), Some(3));
        assert_eq!(
            (state, credential, work),
            (SaveState::Unsaved { revision: 3 }, None, (true, false))
        );
        assert!(q.retry_or_wait(&b, "", 3, &doc(4.0), &versions));
        assert_eq!(q.pending_count(), 1);
        let running = q.take_next().unwrap();
        assert_eq!(running, retry, "离页兜底不能替换就地重试的原任务");
        assert_eq!(running.document, original);
        assert!(q.retry_or_wait(&b, "", 3, &doc(4.0), &versions));
        assert_eq!(q.pending_count(), 0, "在途不得追加第二条写入");
        q.complete(running.id, 3, Err(ArchiveErrorLike::write()));
        let next = q.failed_for_binding(&b, 3).unwrap();
        assert_ne!(next.token, failed.token);
        assert!(q.retry_failed(failed.token, &b, "", 3).is_err());
        q.seal();
        assert!(q.failed_for_binding(&b, 3).is_none());
        assert!(q.retry_failed(next.token, &b, "", 3).is_err());
    }

    #[test]
    fn abandon_removes_unstarted_tasks_but_keeps_in_flight() {
        let b = binding("abandon");
        let q = SaveQueue::new();
        q.attach(b.clone(), None, String::new());
        q.enqueue(&b, "", 1, &doc(1.0), &versions());
        let running = q.take_next().unwrap();
        q.enqueue(&b, "", 2, &doc(2.0), &versions());
        q.enqueue(&b, "", 3, &doc(3.0), &versions());
        let outcome = q.abandon();
        assert_eq!(
            outcome,
            AbandonOutcome {
                removed: 1,
                in_flight: Some(1)
            }
        );
        assert_eq!(q.pending_count(), 0, "未开始写入的待办被移除");
        assert_eq!(q.in_flight_revision(), Some(1), "在途事务不回滚");
        q.complete(running.id, running.revision, Ok(1));
        assert_eq!(q.saved_revision(), Some(1));
    }

    #[test]
    fn sealed_archive_refuses_enqueue_and_settles_waiting() {
        let b = binding("sealed");
        let q = SaveQueue::new();
        q.attach(b.clone(), None, String::new());
        q.enqueue(&b, "", 1, &doc(1.0), &versions());
        q.seal();
        assert!(!q.enqueue(&b, "", 2, &doc(2.0), &versions()));
        assert_eq!(q.take_next(), None, "封档后不再写盘");
        assert!(q.wait_for_revision(2, Duration::from_millis(50)));
    }

    #[test]
    fn waiting_for_a_revision_times_out_instead_of_hanging() {
        let q = SaveQueue::new();
        let b = binding("timeout");
        q.attach(b.clone(), None, String::new());
        q.enqueue(&b, "", 4, &doc(4.0), &versions());
        let start = std::time::Instant::now();
        assert!(!q.wait_for_revision(4, Duration::from_millis(60)));
        assert!(start.elapsed() < Duration::from_secs(2));
        let task = q.take_next().unwrap();
        q.complete(task.id, 4, Ok(1));
        assert!(q.wait_for_revision(4, Duration::from_millis(20)));
    }

    #[test]
    fn path_binding_is_by_content_not_by_display_string() {
        // 非 UTF-8 路径也参与身份：绑定用原生字节而不是显示字符串
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let raw = OsString::from_vec(b"/tmp/weird-\xff.NEF".to_vec());
        let b = SourceBinding::new(Path::new(&raw).to_path_buf(), "9".repeat(64));
        assert_eq!(
            std::path::Path::new(&b.canonical_path)
                .as_os_str()
                .as_bytes()
                .to_vec(),
            b"/tmp/weird-\xff.NEF".to_vec()
        );
    }

    #[test]
    fn stale_enqueue_cannot_remove_newer_pending_or_rollback_confirmed() {
        let b = binding("stale-order");
        let q = SaveQueue::new();
        q.attach(b.clone(), None, String::new());
        // 先写 r11 待办，再让迟到的 r10 抵达：r10 必须整张拒绝。
        assert!(q.enqueue(&b, "", 11, &doc(1.1), &versions()));
        assert!(!q.enqueue(&b, "", 10, &doc(1.0), &versions()));
        assert_eq!(q.pending_count(), 1, "待写的新修订不得被旧票删掉");
        assert_eq!(q.state(None), SaveState::Unsaved { revision: 11 });
        let task = q.take_next().unwrap();
        assert_eq!(task.revision, 11, "真正写盘的必须是最新修订");
        let ack = q.complete_saved(task.id, 11, Ok(VariantSaveLike::saved(11, 1, "t11")));
        assert_eq!(
            ack,
            AckOutcome::Applied {
                saved_revision: Some(11)
            }
        );
        // 已落盘后旧票仍不得把确认头改回 10。
        assert!(!q.enqueue(&b, "", 10, &doc(1.0), &versions()));
        assert_eq!(q.state(None), SaveState::Saved { revision: 11 });
        assert_eq!(q.saved_token_for(&b, "", 11).as_deref(), Some("t11"));
    }

    #[test]
    fn stale_enqueue_preserves_failure_evidence_and_token() {
        let b = binding("stale-failure");
        let q = SaveQueue::new();
        q.attach(b.clone(), None, String::new());
        assert!(q.enqueue(&b, "", 5, &doc(1.0), &versions()));
        let task = q.take_next().unwrap();
        q.complete(task.id, 5, Err(ArchiveErrorLike::write()));
        let failed = q.failed_for_binding(&b, 5).expect("失败凭据应保持");
        // 旧票 r4 晚到：不能清掉失败凭据或删掉失败任务。
        assert!(!q.enqueue(&b, "", 4, &doc(0.8), &versions()));
        let still = q.failed_for_binding(&b, 5).expect("旧票不得清除失败证据");
        assert_eq!(still, failed);
        assert_eq!(
            q.state(Some(5)),
            SaveState::Failed {
                revision: 5,
                code: "service.archive.write_failed"
            }
        );
        let retry = q
            .retry_failed(failed.token, &b, "", 5)
            .expect("失败仍可重试");
        let again = q.take_next().unwrap();
        assert_eq!(again.id, retry.id);
        q.complete_saved(again.id, 5, Ok(VariantSaveLike::saved(5, 2, "t5")));
        assert_eq!(q.state(Some(5)), SaveState::Saved { revision: 5 });
        assert!(q.failed_for_binding(&b, 5).is_none());
    }

    #[test]
    fn attach_preserves_in_flight_and_isolates_old_binding_completion() {
        let a = binding("attach-a");
        let b = binding("attach-b");
        let q = SaveQueue::new();
        q.attach(a.clone(), None, String::new());
        assert!(q.enqueue(&a, "", 1, &doc(1.0), &versions()));
        let running = q.take_next().unwrap();
        // 换到另一张照片：旧目标在途不能被遗忘，维护排空仍须等它结束。
        q.attach(b.clone(), Some(2), String::new());
        assert_eq!(q.state(None), SaveState::Saved { revision: 2 });
        assert_eq!(q.in_flight_revision(), Some(1));
        assert!(
            !q.settle(Duration::from_millis(30)),
            "在途未结束时不得报告空闲"
        );
        assert!(q.enqueue(&b, "", 3, &doc(0.3), &versions()));
        assert!(!q.settle(Duration::from_millis(30)));
        assert_eq!(
            q.complete_saved(
                running.id,
                running.revision,
                Ok(VariantSaveLike::saved(1, 9, "t-old")),
            ),
            AckOutcome::Applied {
                saved_revision: Some(1)
            }
        );
        // 旧目标回执不得把新会话当前版本标成已保存。
        assert_eq!(q.state(Some(3)), SaveState::Unsaved { revision: 3 });
        assert_eq!(q.saved_revision(), Some(2));
        let task = q.take_next().expect("旧在途结束后可继续新目标");
        assert_eq!(task.revision, 3);
        q.complete_saved(task.id, 3, Ok(VariantSaveLike::saved(3, 10, "t-new")));
        assert_eq!(q.state(Some(3)), SaveState::Saved { revision: 3 });
        assert!(q.settle(Duration::from_millis(30)));
        assert_eq!(q.saved_token_for(&a, "", 1).as_deref(), Some("t-old"));
        assert_eq!(q.saved_token_for(&b, "", 3).as_deref(), Some("t-new"));
    }

    #[test]
    fn cross_variant_same_binding_keeps_independent_heads_and_failures() {
        let b = binding("cross-variant");
        let q = SaveQueue::new();
        q.attach(b.clone(), Some(4), "v1".into());
        assert!(q.enqueue(&b, "v1", 5, &doc(1.0), &versions()));
        let v1 = q.take_next().unwrap();
        q.complete(v1.id, 5, Err(ArchiveErrorLike::write()));
        let v1_token = q.failed_for_binding(&b, 5).unwrap().token;

        // 切到同照片另一版本：旧版本失败不冒充新版本状态。
        q.attach(b.clone(), Some(1), "v2".into());
        assert_eq!(q.state(Some(1)), SaveState::Saved { revision: 1 });
        assert!(q.failed_for_binding(&b, 1).is_none());
        assert!(q.enqueue(&b, "v2", 2, &doc(0.7), &versions()));
        // v2 确认头推进后，同绑定旧版本 v1 的迟到票不得清掉 v1 失败证据。
        assert!(!q.enqueue(&b, "v1", 4, &doc(0.4), &versions()));
        let failed_v1 = q.retry_failed(v1_token, &b, "v1", 5);
        assert!(failed_v1.is_err(), "当前挂接是 v2 时不得重排 v1");
        let v2 = q.take_next().unwrap();
        assert_eq!((v2.variant_id.as_str(), v2.revision), ("v2", 2));
        q.complete_saved(v2.id, 2, Ok(VariantSaveLike::saved(2, 6, "t-v2")));
        assert_eq!(q.state(Some(2)), SaveState::Saved { revision: 2 });
        assert_eq!(q.saved_token_for(&b, "v2", 2).as_deref(), Some("t-v2"));
    }

    /// 只用来造错误：队列不关心具体失败原因，只按稳定码记账。
    struct ArchiveErrorLike;

    impl ArchiveErrorLike {
        fn write() -> crate::archive::ArchiveError {
            crate::archive::ArchiveError::Write("injected")
        }
    }

    struct VariantSaveLike;

    impl VariantSaveLike {
        fn saved(revision: u64, photo_id: i64, token: &str) -> crate::archive::VariantSave {
            crate::archive::VariantSave {
                photo_id,
                variant_id: String::new(),
                revision,
                revision_token: token.to_string(),
            }
        }
    }
}
