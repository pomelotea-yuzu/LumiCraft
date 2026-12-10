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

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use lumicraft_core::{EditDocument, ImageVersions};

use crate::archive::{Archive, ArchiveError, SourceBinding};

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

#[derive(Debug, Default)]
struct QueueInner {
    next_id: u64,
    pending: VecDeque<SaveTask>,
    in_flight: Option<SaveTask>,
    /// 已成功落库的最新修订（"已保存版本不倒退"的参照）。
    saved_revision: Option<u64>,
    last_failure: Option<(u64, &'static str)>,
    /// 最近一次失败的完整任务：重试不依赖 UI 还留着那份编辑状态。
    failed_task: Option<SaveTask>,
    /// 本次失败任务的一次性凭据。重排成功后立即消费，迟到凭据不得复用。
    failure_token: Option<u64>,
    /// 当前会话归属的照片。换图时随之切换。
    binding: Option<SourceBinding>,
    /// 当前会话归属的方案。同图换方案时随之切换。
    variant_id: String,
    /// 会话的当前确认修订，仅用于状态展示。
    confirmed: Option<u64>,
    sealed: bool,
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

    /// 绑定到一张照片。`persisted` 是存档里已成功的修订号（无档传 `None`）。
    pub fn attach(&self, binding: SourceBinding, persisted: Option<u64>, variant_id: String) {
        let mut q = self.lock();
        q.pending.clear();
        q.in_flight = None;
        q.variant_id = variant_id;
        q.saved_revision = persisted;
        // 会话的当前确认修订必须随绑定一起换：否则上一张图留下的 confirmed
        // 会让新图被误判成"有未落定写入"，切图被自己的队列挡住（C10 接纳门暴露）。
        q.confirmed = persisted;
        q.last_failure = None;
        q.failed_task = None;
        q.failure_token = None;
        q.sealed = false;
        q.binding = Some(binding);
        self.changed.notify_all();
    }

    /// 会话解除（换图、关闭）：清空未开写的待办，保留在途记录由 `drain` 等待。
    pub fn detach(&self) {
        let mut q = self.lock();
        q.pending.clear();
        q.binding = None;
        q.confirmed = None;
        q.failed_task = None;
        q.failure_token = None;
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
        if revision == 0 {
            return false;
        }
        let mut q = self.lock();
        if q.sealed {
            return false;
        }
        if q.saved_revision.is_some_and(|saved| saved >= revision) {
            // 已保存版本不倒退：这一版没必要再写。
            q.confirmed = Some(revision);
            return false;
        }
        q.pending
            .retain(|task| &task.binding != binding || task.variant_id != variant_id);
        q.next_id += 1;
        let id = q.next_id;
        q.pending.push_back(SaveTask {
            id,
            binding: binding.clone(),
            variant_id: variant_id.to_string(),
            revision,
            document: document.clone(),
            versions: versions.clone(),
        });
        q.confirmed = Some(revision);
        q.last_failure = None;
        self.changed.notify_all();
        true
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
            Ok(_) => {
                let advanced = match q.saved_revision {
                    Some(saved) if saved >= revision => saved,
                    _ => {
                        q.saved_revision = Some(revision);
                        q.last_failure = None;
                        q.failure_token = None;
                        revision
                    }
                };
                AckOutcome::Applied {
                    saved_revision: Some(advanced),
                }
            }
            Err(e) => {
                q.last_failure = Some((revision, e.stable_code()));
                if let Some(task) = failed {
                    q.failure_token = Some(task.id);
                    q.failed_task = Some(task);
                }
                // 失败可重试：保留这一版的内容，等用户或调度再排一次。
                AckOutcome::Applied {
                    saved_revision: None,
                }
            }
        };
        self.changed.notify_all();
        outcome
    }

    /// 重试最近一次失败的修订。
    pub fn retry(&self) -> Option<SaveTask> {
        let mut q = self.lock();
        let mut task = q.failed_task.clone()?;
        q.next_id += 1;
        task.id = q.next_id;
        q.last_failure = None;
        q.failure_token = None;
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

    /// 当前可见的失败凭据：只给与指定归属／确认一致、尚未被消费的失败任务。
    #[must_use]
    pub fn failed_for(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
    ) -> Option<FailedSave> {
        let q = self.lock();
        let task = q.failed_task.as_ref()?;
        if !Self::same_target(task, binding, variant_id, revision) {
            return None;
        }
        let code = q
            .last_failure
            .as_ref()
            .filter(|(failed, _)| *failed == revision)?
            .1;
        Some(FailedSave {
            token: q.failure_token?,
            revision,
            variant_id: task.variant_id.clone(),
            code,
        })
    }

    /// 不带方案键的失败读取：方案别名由服务层在同一会话锁内判定。
    #[must_use]
    pub fn failed_for_binding(&self, binding: &SourceBinding, revision: u64) -> Option<FailedSave> {
        let q = self.lock();
        let task = q.failed_task.as_ref()?;
        if &task.binding != binding || task.revision != revision {
            return None;
        }
        let (_, code) = q
            .last_failure
            .as_ref()
            .filter(|(rev, _)| *rev == revision)?;
        Some(FailedSave {
            token: q.failure_token?,
            revision,
            variant_id: task.variant_id.clone(),
            code,
        })
    }

    /// 同一目标是否已有待办或在途写入（两个重试入口共用的派单去重）。
    #[must_use]
    pub fn has_work_for(&self, binding: &SourceBinding, variant_id: &str, revision: u64) -> bool {
        let q = self.lock();
        q.pending
            .iter()
            .chain(q.in_flight.iter())
            .any(|task| Self::same_target(task, binding, variant_id, revision))
    }

    /// 同一原片与修订是否已有写入（不区分默认方案空键与已回填方案键）。
    #[must_use]
    pub fn has_any_work_for(&self, binding: &SourceBinding, revision: u64) -> bool {
        let q = self.lock();
        q.pending
            .iter()
            .chain(q.in_flight.iter())
            .any(|task| &task.binding == binding && task.revision == revision)
    }

    /// 同一原片与修订未开始的待办数（不区分默认方案键）。
    #[must_use]
    pub fn pending_count_any_for(&self, binding: &SourceBinding, revision: u64) -> usize {
        let q = self.lock();
        q.pending
            .iter()
            .filter(|task| &task.binding == binding && task.revision == revision)
            .count()
    }

    /// 同一原片与修订是否正在写（不区分默认方案键）。
    #[must_use]
    pub fn in_flight_any_for(&self, binding: &SourceBinding, revision: u64) -> bool {
        let q = self.lock();
        q.in_flight
            .as_ref()
            .is_some_and(|task| &task.binding == binding && task.revision == revision)
    }

    /// 同目标的未开始待办数（在途不计）。
    #[must_use]
    pub fn pending_count_for(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        revision: u64,
    ) -> usize {
        let q = self.lock();
        q.pending
            .iter()
            .filter(|task| Self::same_target(task, binding, variant_id, revision))
            .count()
    }

    /// 同目标是否正在写。
    #[must_use]
    pub fn in_flight_for(&self, binding: &SourceBinding, variant_id: &str, revision: u64) -> bool {
        let q = self.lock();
        q.in_flight
            .as_ref()
            .is_some_and(|task| Self::same_target(task, binding, variant_id, revision))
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
        let Some(task) = q.failed_task.as_ref() else {
            return Err(RetryReject::Stale);
        };
        if q.failure_token != Some(token) || !Self::same_target(task, binding, variant_id, revision)
        {
            return Err(RetryReject::Stale);
        }
        if q.pending
            .iter()
            .chain(q.in_flight.iter())
            .any(|pending| Self::same_target(pending, binding, variant_id, revision))
        {
            return Err(RetryReject::Duplicate);
        }
        let mut task = task.clone();
        q.next_id += 1;
        task.id = q.next_id;
        q.failed_task = None;
        q.failure_token = None;
        q.last_failure = None;
        q.pending.push_front(task.clone());
        self.changed.notify_all();
        Ok(task)
    }

    /// 旧离页入口：仅在同目标尚无写入时重排最近失败任务。
    #[must_use]
    pub fn retry_last_failed(&self, binding: &SourceBinding, revision: u64) -> Option<SaveTask> {
        let mut q = self.lock();
        let task = q.failed_task.clone()?;
        if task.revision != revision || &task.binding != binding {
            return None;
        }
        if q.pending.iter().chain(q.in_flight.iter()).any(|t| {
            t.revision == revision && t.binding == task.binding && t.variant_id == task.variant_id
        }) {
            return None;
        }
        q.next_id += 1;
        let mut retry = task;
        retry.id = q.next_id;
        q.failed_task = None;
        q.failure_token = None;
        q.last_failure = None;
        q.pending.push_front(retry.clone());
        self.changed.notify_all();
        Some(retry)
    }

    /// 当前状态。`confirmed` 是会话的最新确认修订。
    #[must_use]
    pub fn state(&self, confirmed: Option<u64>) -> SaveState {
        let q = self.lock();
        if q.binding.is_none() {
            return SaveState::Detached;
        }
        let current = confirmed.or(q.confirmed);
        let Some(current) = current else {
            return SaveState::Detached;
        };
        if current == 0 {
            // 修订 0 是会话基线：按设计不写库，因此它天然就是"已保存"。
            return SaveState::Saved { revision: 0 };
        }
        if q.in_flight.as_ref().is_some_and(|t| t.revision == current) {
            return SaveState::Saving { revision: current };
        }
        if let Some((revision, code)) = q.last_failure.filter(|(failed, _)| *failed == current) {
            return SaveState::Failed { revision, code };
        }
        if q.saved_revision.is_some_and(|saved| saved >= current) {
            SaveState::Saved { revision: current }
        } else {
            SaveState::Unsaved { revision: current }
        }
    }

    /// 当前归属（照片＋方案）是否有待办或在途写入。
    #[must_use]
    pub fn dirty_for(&self, binding: &SourceBinding, variant_id: &str) -> bool {
        let q = self.lock();
        q.pending
            .iter()
            .chain(q.in_flight.iter())
            .any(|task| &task.binding == binding && task.variant_id == variant_id)
    }

    #[must_use]
    pub fn attached(&self) -> bool {
        self.lock().binding.is_some()
    }

    /// 是否还有未落定的编辑（离页判据）。
    /// 是否已接入存档。未接入时没有任何东西可等，离页不该被自己的队列卡住。
    #[must_use]
    pub fn is_dirty(&self, confirmed: Option<u64>) -> bool {
        let q = self.lock();
        // 未接入存档就没有"待保存"一说；基线（修订 0）天然不需要落库。
        q.binding.is_some()
            && (q.in_flight.is_some()
                || (!q.sealed && !q.pending.is_empty())
                || q.last_failure.is_some()
                || {
                    let current = confirmed.or(q.confirmed);
                    current.is_some_and(|c| c > 0 && q.saved_revision.is_none_or(|s| s < c))
                })
    }

    /// 等待某一修订落定（成功或失败都算落定）。
    #[must_use]
    pub fn wait_for_revision(&self, revision: u64, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        let mut q = self.lock();
        loop {
            // 封档后待办永远不会再写：视为已落定，否则等待方会被自己的队列卡住。
            let settled = q.sealed
                || q.saved_revision.is_some_and(|s| s >= revision)
                || q.last_failure.is_some_and(|(r, _)| r >= revision);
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
        q.failed_task = None;
        q.failure_token = None;
        q.last_failure = None;
        let in_flight = q.in_flight.as_ref().map(|t| t.revision);
        self.changed.notify_all();
        AbandonOutcome { removed, in_flight }
    }

    #[must_use]
    pub fn pending_count(&self) -> usize {
        self.lock().pending.len()
    }

    #[must_use]
    pub fn saved_revision(&self) -> Option<u64> {
        self.lock().saved_revision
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
/// 后台写入线程的句柄：`Drop` 即停线程。
#[derive(Debug)]
pub struct SaveWorker {
    thread: Option<std::thread::JoinHandle<()>>,
    queue: Arc<SaveQueue>,
}

impl SaveWorker {
    /// 启动一个写入线程。轮询而非纯事件驱动：`take_next` 依赖队列状态，
    /// 100 ms 的自旋上限保证即使通知丢失也不会永远搁置待办。
    #[must_use]
    pub fn start(archive: Arc<Archive>, queue: Arc<SaveQueue>) -> Self {
        let worker_queue = Arc::clone(&queue);
        let thread = std::thread::Builder::new()
            .name("lumicraft-archive-writer".to_string())
            .spawn(move || {
                while !worker_queue.should_stop() {
                    match worker_queue.take_next() {
                        Some(task) => {
                            let variant =
                                (!task.variant_id.is_empty()).then_some(task.variant_id.as_str());
                            let result = archive.save_variant(
                                &task.binding,
                                variant,
                                task.revision,
                                &task.document,
                                &task.versions,
                            );
                            if let Err(error) = &result {
                                // 写失败不能静默：step 详情只进 stderr，不进状态码。
                                eprintln!(
                                    "lumicraft-archive: save r{} 失败: {error:?}",
                                    task.revision
                                );
                            }
                            worker_queue.complete(
                                task.id,
                                task.revision,
                                result.map(|saved| saved.photo_id),
                            );
                        }
                        None => worker_queue.wait_for_work(Duration::from_millis(100)),
                    }
                }
                // 停机前把已排队且能写的最后一版写完（安全退出，不静默丢编辑）
                while let Some(task) = worker_queue.take_next() {
                    let variant = (!task.variant_id.is_empty()).then_some(task.variant_id.as_str());
                    let result = archive.save_variant(
                        &task.binding,
                        variant,
                        task.revision,
                        &task.document,
                        &task.versions,
                    );
                    worker_queue.complete(
                        task.id,
                        task.revision,
                        result.map(|saved| saved.photo_id),
                    );
                }
            });
        Self {
            thread: thread.ok(),
            queue,
        }
    }

    pub fn join(self) {
        self.queue.request_stop();
        if let Some(handle) = self.thread {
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

    /// 只用来造错误：队列不关心具体失败原因，只按稳定码记账。
    struct ArchiveErrorLike;

    impl ArchiveErrorLike {
        fn write() -> crate::archive::ArchiveError {
            crate::archive::ArchiveError::Write("injected")
        }
    }
}
