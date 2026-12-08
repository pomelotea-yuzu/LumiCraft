//! C10 组图按项同步（D3/D4）。
//!
//! 三道门不可交换：**先接纳并占用目标，再只读准备与源复核，最后在事务内核对精确旧修订提交**。
//! 全程不激活目标、不分配活跃代次、不挂到当前 `SaveQueue`；批次只占用目标，其它照片照常编辑。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lumicraft_core::{EditDocument, RenderPlan, RenderTarget, SourceKind};
use lumicraft_io::{SourceRef, VerifiedBytes, reopen_and_verify};

use crate::archive::{Lookup, SourceBinding};
use crate::error::ServiceError;
use crate::patch::{self, AdjustmentPatch};
use crate::workspace::MAX_GROUP_ITEMS;
use crate::{EditorService, OpenInfo, Session};

/// 一次同步接纳的不可变请求。
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRequest {
    pub workspace_id: String,
    pub source_photo_id: String,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    pub target_ids: Vec<String>,
    pub keys: Vec<String>,
    /// 展示给用户的来源方案；缺省只兼容旧的内部夹具，正式面板必须给出。
    #[serde(default)]
    pub source_variant_id: Option<String>,
    /// 展示过的逐项目标方案与原预期修订；准备阶段不得刷新这里的值。
    #[serde(default)]
    pub target_variants: Vec<SyncTargetChoice>,
    /// C13：显式 LUT 选择。未选不写分支，只有选中非零引用才验资源。
    #[serde(default)]
    pub lut: crate::patch::LutPatchSelection,
}

/// 确认清单中的一项。没有存档时用 `expected_revision: None` 表示"未建档"。
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncTargetChoice {
    pub photo_id: String,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub expected_revision: Option<u64>,
}

/// 接纳后冻结的目标：清单顺序去重、排除源。
#[derive(Debug, Clone, PartialEq)]
pub struct SyncTarget {
    pub photo_id: String,
    pub path: PathBuf,
    pub variant_id: Option<String>,
    pub expected_revision: Option<u64>,
}

/// 接纳后冻结的作业。构造完成即不再读实时勾选或会话状态。
#[derive(Debug, Clone)]
pub struct SyncJob {
    pub id: u64,
    pub workspace_id: String,
    pub source_photo_id: String,
    pub source: SourceBinding,
    pub activation_id: u64,
    pub edit_context: u64,
    pub base_revision: u64,
    pub source_variant_id: Option<String>,
    pub patch: AdjustmentPatch,
    pub targets: Vec<SyncTarget>,
}

/// 单项结果。四种成功／跳过状态互不冒充。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncOutcome {
    Saved { revision: u64 },
    Unchanged,
    Skipped { reason: &'static str },
    Failed { reason: String },
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncItem {
    pub photo_id: String,
    pub outcome: SyncOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncBatch {
    pub id: u64,
    pub items: Vec<SyncItem>,
    pub done: bool,
    pub stopped: bool,
}

#[derive(Debug)]
pub struct ActiveSync {
    pub job: SyncJob,
    pub batch: SyncBatch,
    pub stop: Arc<AtomicBool>,
}

/// 单目标只读准备的三种结果：可提交、等价值无需写、必须跳过。
#[derive(Debug)]
pub enum SyncPrepareOutcome {
    Ready(Box<PreparedSyncTarget>),
    Unchanged,
    Skipped { reason: &'static str },
}

/// 单目标只读准备结果：未碰会话、账本或保存队列。
#[derive(Debug)]
pub struct PreparedSyncTarget {
    pub target: SyncTarget,
    pub session: Arc<Session>,
    pub info: OpenInfo,
    pub binding: SourceBinding,
    pub document: EditDocument,
    pub expected: Option<u64>,
    pub variant_id: Option<String>,
    pub revision: u64,
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, ServiceError> {
    mutex.lock().map_err(|_| ServiceError::Fault("sync.lock"))
}

impl EditorService {
    /// 是否还有未落定的同步批次；与激活门共用判定。
    #[must_use]
    pub fn sync_busy(&self) -> bool {
        self.sync.lock().is_ok_and(|slot| slot.is_some())
    }

    /// 目标是否被同步占用；占用只报可重试的忙，不标坏文件。
    #[must_use]
    pub fn sync_occupies(&self, photo_id: &str) -> bool {
        self.sync.lock().is_ok_and(|slot| {
            slot.as_ref().is_some_and(|active| {
                active
                    .job
                    .targets
                    .iter()
                    .any(|target| target.photo_id == photo_id)
            })
        })
    }

    /// 接纳一次按项同步：核对组、当前源、令牌与修订，冻结补丁和目标清单。
    ///
    /// 旧普通写必须真实排空后才允许接纳；空目标、空项、冻结态、无存档都不启动。
    ///
    /// # Errors
    ///
    /// 没有组／会话、令牌过期、目标不在组内、保存未落定、范围为空或已有批次在跑。
    pub fn sync_begin(&self, req: SyncRequest) -> Result<SyncJob, ServiceError> {
        // 与 open/open_group/activate 共用接纳门：批未落定时禁止换组。
        self.begin_switch()?;
        let result = self.sync_begin_inner(req);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    #[allow(
        clippy::too_many_lines,
        reason = "同步接纳的归属与清单核对集中在同一临界区"
    )]
    fn sync_begin_inner(&self, req: SyncRequest) -> Result<SyncJob, ServiceError> {
        if self.sync_busy() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        if req.target_ids.is_empty()
            || (req.keys.is_empty() && req.lut == crate::patch::LutPatchSelection::Unselected)
        {
            return Err(ServiceError::Fault("sync.empty"));
        }
        let state = lock(&self.state)?;
        let group = state
            .workspace
            .clone()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if group.id != req.workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
        if state.activation_id != req.activation_id {
            return Err(ServiceError::Stale("activation"));
        }
        let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
        if !self.expected_variant_matches(
            state.variant.as_ref().map_or("", |v| v.variant_id.as_str()),
            &state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("archive.detached"))?,
            req.source_variant_id.as_deref(),
        ) {
            return Err(ServiceError::Stale("variant"));
        }
        if ledger.is_frozen() || ledger.edit_context() != req.edit_context {
            return Err(ServiceError::Stale("edit_context"));
        }
        if ledger.revision() != req.base_revision {
            return Err(ServiceError::Stale("revision"));
        }
        let source_session = Arc::clone(state.session.as_ref().ok_or(ServiceError::NoSession)?);
        let source_binding = state
            .binding
            .clone()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let selected = patch::select_keys(&req.keys).unwrap_or_default();
        let mut patch = patch::capture(ledger.confirmed(), &selected);
        let local_lut = patch::capture_lut(ledger.confirmed(), req.lut);
        if local_lut.is_some() {
            patch.format_version = crate::patch::PATCH_FORMAT_VERSION_V2;
            patch.local_lut = local_lut;
        }
        drop(state);
        // 选中非零引用时先验资源；失败不占用任何目标，也不部分应用。
        self.verify_patch_resources(&patch)?;

        if !self.archive_attached() {
            return Err(ServiceError::Fault("archive.detached"));
        }
        // 普通保存必须真实排空：不能用 `attach` 清掉在途元数据当作完成。
        self.drain_ordinary_writes()?;

        let mut targets = Vec::new();
        for entry in &group.entries {
            if req.target_ids.contains(&entry.photo_id) && entry.photo_id != req.source_photo_id {
                if targets.len() >= MAX_GROUP_ITEMS {
                    return Err(ServiceError::Fault("workspace.limit"));
                }
                let choice = req
                    .target_variants
                    .iter()
                    .find(|choice| choice.photo_id == entry.photo_id);
                targets.push(SyncTarget {
                    photo_id: entry.photo_id.clone(),
                    path: entry.path.clone(),
                    variant_id: choice.and_then(|choice| choice.variant_id.clone()),
                    expected_revision: choice.and_then(|choice| choice.expected_revision),
                });
            }
        }
        if targets.is_empty() {
            return Err(ServiceError::Fault("sync.empty"));
        }
        let id = self.sync_seq.fetch_add(1, Ordering::SeqCst);
        let job = SyncJob {
            id,
            workspace_id: req.workspace_id,
            source_photo_id: req.source_photo_id,
            source: source_binding,
            activation_id: req.activation_id,
            edit_context: req.edit_context,
            base_revision: req.base_revision,
            source_variant_id: req.source_variant_id,
            patch,
            targets,
        };
        let batch = SyncBatch {
            id,
            items: job
                .targets
                .iter()
                .map(|target| SyncItem {
                    photo_id: target.photo_id.clone(),
                    outcome: SyncOutcome::NotRun,
                })
                .collect(),
            done: false,
            stopped: false,
        };
        let mut slot = lock(&self.sync)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("sync.batch"));
        }
        if let Ok(mut last) = self.last_sync.lock() {
            *last = None;
        }
        let _ = source_session;
        *slot = Some(ActiveSync {
            job: job.clone(),
            batch,
            stop: Arc::new(AtomicBool::new(false)),
        });
        Ok(job)
    }

    /// 在后台工作位串行跑完一批；同一时刻只有一批。
    ///
    /// # Errors
    ///
    /// 作业编号不存在。
    pub fn sync_start(self: &Arc<Self>, id: u64) -> Result<(), ServiceError> {
        let service = Arc::clone(self);
        std::thread::Builder::new()
            .name(format!("lumicraft-sync-{id}"))
            .spawn(move || {
                let _ = service.sync_drive(id);
            })
            .map_err(|_| ServiceError::Busy("sync.thread"))?;
        Ok(())
    }

    /// 同步跑完一批；测试可直接驱动，桌面走 [`Self::sync_start`]。
    ///
    /// # Errors
    ///
    /// 作业编号不存在。
    pub fn sync_drive(&self, id: u64) -> Result<SyncBatch, ServiceError> {
        let targets = {
            let slot = lock(&self.sync)?;
            let Some(active) = slot.as_ref() else {
                return Err(ServiceError::Stale("sync_job"));
            };
            if active.job.id != id {
                return Err(ServiceError::Stale("sync_job"));
            }
            active.job.targets.clone()
        };
        for target in targets {
            let stop = {
                let slot = lock(&self.sync)?;
                slot.as_ref()
                    .and_then(|active| (active.job.id == id).then(|| Arc::clone(&active.stop)))
            };
            let Some(stop) = stop else {
                return Err(ServiceError::Stale("sync_job"));
            };
            if stop.load(Ordering::SeqCst) {
                self.sync_mark(id, &target.photo_id, SyncOutcome::NotRun, true)?;
                continue;
            }
            let outcome = match self.sync_prepare_target(id, &target) {
                Ok(SyncPrepareOutcome::Ready(prepared)) => match self.sync_commit_target(&prepared)
                {
                    Ok(outcome) => outcome,
                    Err(error) => SyncOutcome::Failed {
                        reason: error.stable_code(),
                    },
                },
                Ok(SyncPrepareOutcome::Unchanged) => SyncOutcome::Unchanged,
                Ok(SyncPrepareOutcome::Skipped { reason }) => SyncOutcome::Skipped { reason },
                Err(error) => SyncOutcome::Failed {
                    reason: error.stable_code(),
                },
            };
            self.sync_mark(id, &target.photo_id, outcome, false)?;
        }
        self.sync_finish(id)
    }

    /// 请求停止剩余目标；已提交项不回滚。
    ///
    /// # Errors
    ///
    /// 作业编号不存在或批次已结算。
    pub fn sync_stop(&self, id: u64) -> Result<(), ServiceError> {
        let slot = lock(&self.sync)?;
        let Some(active) = slot.as_ref() else {
            return Err(ServiceError::Stale("sync_job"));
        };
        if active.job.id != id {
            return Err(ServiceError::Stale("sync_job"));
        }
        active.stop.store(true, Ordering::SeqCst);
        Ok(())
    }

    /// 批次当前回执。`None` 表示作业已结算或编号不匹配。
    #[must_use]
    pub fn sync_status(&self, id: u64) -> Option<SyncBatch> {
        if let Some(batch) = lock(&self.sync).ok().and_then(|slot| {
            slot.as_ref()
                .filter(|a| a.job.id == id)
                .map(|a| a.batch.clone())
        }) {
            return Some(batch);
        }
        lock(&self.last_sync)
            .ok()
            .and_then(|slot| slot.as_ref().filter(|batch| batch.id == id).cloned())
    }

    /// 单目标只读准备：源读取／正式解码／只读查档／补丁合并，不碰会话与保存队列。
    ///
    /// `Skipped` 表示原片已替换或坏档：跳过，不套默认基线；`Unchanged` 是
    /// 归一化后等价值，不能报成跳过或已保存。
    ///
    /// # Errors
    ///
    /// 作业不存在、目标不在作业内、预算不足、补丁不可应用。
    pub fn sync_prepare_target(
        &self,
        id: u64,
        target: &SyncTarget,
    ) -> Result<SyncPrepareOutcome, ServiceError> {
        let (job, archive) = {
            let slot = lock(&self.sync)?;
            let active = slot
                .as_ref()
                .filter(|a| a.job.id == id)
                .ok_or(ServiceError::Stale("sync_job"))?;
            if !active.job.targets.contains(target) {
                return Err(ServiceError::Stale("sync_target"));
            }
            (
                active.job.clone(),
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
            )
        };
        let prepared = self.prepare_source(&target.path)?;
        let session = prepared.session;
        let binding = prepared.binding;
        let kind: SourceKind = session.source.source_kind();
        let extent = session.source.effective_size;
        // 展示过的预期就是写入时的预期：准备阶段不查当前头、不刷新这个值。
        let (document, expected) = if let Some(expected) = target.expected_revision {
            match archive.lookup_variant(
                &binding,
                target.variant_id.as_deref(),
                kind,
                extent,
                true,
            )? {
                Lookup::Matched(record) if record.revision == expected => {
                    (record.document, Some(record.revision))
                }
                _ => {
                    return Ok(SyncPrepareOutcome::Skipped {
                        reason: "sync.target_stale",
                    });
                }
            }
        } else {
            match archive.lookup_variant(
                &binding,
                target.variant_id.as_deref(),
                kind,
                extent,
                true,
            )? {
                Lookup::Matched(record) => (record.document, Some(record.revision)),
                // Clean 才建默认基线；SourceChanged / Incompatible 一律跳过。
                Lookup::Clean => (EditDocument::baseline(), None),
                Lookup::SourceChanged { .. } | Lookup::Incompatible(_) => {
                    return Ok(SyncPrepareOutcome::Skipped {
                        reason: "sync.source_changed",
                    });
                }
            }
        };
        // C13 D3：先结构校验，再按每个目标核对显式选中的非零 LUT；失联只跳过本目标，
        // 不部分覆盖同一目标的其它字段，也不影响其它目标。
        if self.verify_patch_resources(&job.patch).is_err() {
            return Ok(SyncPrepareOutcome::Skipped {
                reason: "sync.lut_unavailable",
            });
        }
        let outcome = patch::apply(&document, &job.patch, kind, extent)?;
        if !outcome.changed {
            return Ok(SyncPrepareOutcome::Unchanged);
        }
        let revision = expected.map_or(1, |value| value.saturating_add(1));
        let snapshot =
            lumicraft_io::snapshot_with_document(&session.source, &outcome.document, revision);
        snapshot.validate_params()?;
        let plan = RenderPlan::compile(&snapshot, RenderTarget::Full)?;
        let verified: VerifiedBytes = session.verified()?;
        let _decoded = self.working_for(&session.source, &verified, &plan)?;
        Ok(SyncPrepareOutcome::Ready(Box::new(PreparedSyncTarget {
            target: target.clone(),
            session,
            info: prepared.info,
            binding,
            document: outcome.document,
            expected,
            variant_id: target.variant_id.clone(),
            revision,
        })))
    }

    /// 提交前复核原片，再按精确旧修订落档；不激活目标、不进当前保存队列。
    ///
    /// # Errors
    ///
    /// 原片被替换、事务冲突、存档不可写。
    pub fn sync_commit_target(
        &self,
        prepared: &PreparedSyncTarget,
    ) -> Result<SyncOutcome, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let identity = prepared.session.source.identity;
        let _verified = reopen_and_verify(
            &prepared.session.path,
            identity,
            self.budget.config().max_source_bytes,
        )?;
        let snapshot = lumicraft_io::snapshot_with_document(
            &prepared.session.source,
            &prepared.document,
            prepared.revision,
        );
        let _ = archive.save_exact_variant(
            &prepared.binding,
            prepared.variant_id.as_deref(),
            prepared.expected,
            prepared.revision,
            &prepared.document,
            &snapshot.versions,
        )?;
        Ok(SyncOutcome::Saved {
            revision: prepared.revision,
        })
    }

    fn sync_mark(
        &self,
        id: u64,
        photo_id: &str,
        outcome: SyncOutcome,
        stopped: bool,
    ) -> Result<(), ServiceError> {
        let mut slot = lock(&self.sync)?;
        let Some(active) = slot.as_mut().filter(|a| a.job.id == id) else {
            return Err(ServiceError::Stale("sync_job"));
        };
        if let Some(item) = active
            .batch
            .items
            .iter_mut()
            .find(|i| i.photo_id == photo_id)
        {
            item.outcome = outcome;
        }
        if stopped {
            active.batch.stopped = true;
        }
        Ok(())
    }

    fn sync_finish(&self, id: u64) -> Result<SyncBatch, ServiceError> {
        let mut slot = lock(&self.sync)?;
        if slot.as_ref().is_none_or(|a| a.job.id != id) {
            return Err(ServiceError::Stale("sync_job"));
        }
        let mut active = slot.take().ok_or(ServiceError::Stale("sync_job"))?;
        active.batch.done = true;
        if let Ok(mut last) = self.last_sync.lock() {
            *last = Some(active.batch.clone());
        }
        Ok(active.batch)
    }

    /// 关闭前先停批并等待落定；批工作位先收尾再关库。
    #[must_use]
    pub fn sync_quiesce(&self, timeout: Duration) -> bool {
        if let Ok(slot) = self.sync.lock()
            && let Some(active) = slot.as_ref()
        {
            active.stop.store(true, Ordering::SeqCst);
        }
        let deadline = std::time::Instant::now() + timeout;
        while self.sync_busy() {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }
}

/// 让 `PreparedSyncTarget` 的会话身份可被诊断读取（不含像素）。
impl PreparedSyncTarget {
    #[must_use]
    pub fn source(&self) -> &SourceRef {
        &self.session.source
    }

    #[must_use]
    pub const fn info(&self) -> &OpenInfo {
        &self.info
    }
}
