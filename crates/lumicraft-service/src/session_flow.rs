// FIX04 D4 · 会话准备与激活编排。状态所有权仍在 ServiceState，
// 共享的准备入口/账本/保存接续保持原作用域与顺序。
use super::{
    Arc, ArchiveNote, BudgetKind, BudgetLease, Discovery, EditDocument, EditLedger, EditorService,
    EntryWire, Lookup, OpenInfo, Ordering, Path, PathBuf, PreparedSource, REOPEN_DRAIN_TIMEOUT,
    RawDevelopInfo, ReadOnlyInput, RenderPlan, RenderTarget, ServiceError, Session, SourceBinding,
    TraceContext, VariantIdentity, VerifiedBytes, Workspace, WorkspaceEntry, inspect, is_retryable,
    limits_from, lock, verify, workspace,
};
use crate::thumbnail_cache;

/// V4-07/2.6：从比较格续修时所见的保存版本与实际内容身份。
#[derive(Debug, Clone, Default)]
pub struct ExpectedBrowseVariant {
    pub variant_id: String,
    pub revision_token: Option<String>,
    pub sha256: Option<String>,
}

/// 已验证、尚未接纳的一张候选。只存在于一次激活事务内。
pub(crate) struct PreparedOpen {
    pub(crate) session: Arc<Session>,
    pub(crate) binding: SourceBinding,
    pub(crate) ledger: EditLedger,
    pub(crate) note: ArchiveNote,
    pub(crate) seal_queue: bool,
    pub(crate) activation_id: u64,
    pub(crate) info: OpenInfo,
    pub(crate) identity: VariantIdentity,
    /// V3-09：原确认文档引用的 LUT 失联，本次以无 LUT 临时配方打开。
    pub(crate) lut_recovery: bool,
}

impl EditorService {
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
        let mut prepared = self.prepare(path, false)?;
        // V3-09（审阅意见 3）：普通打开不预解码，但也要在接纳前判定 LUT 失联，
        // 让编辑恢复状态可进入、画布能明确标注未应用 LUT；正式导出仍核验原引用。
        let lut_recovery =
            prepared
                .ledger
                .confirmed()
                .local_lut
                .as_ref()
                .is_some_and(|reference| {
                    reference.is_effective()
                        && self
                            .lut_library()
                            .is_some_and(|library| library.verify(reference).is_err())
                });
        prepared.lut_recovery = lut_recovery;
        self.accept(prepared, None)
    }

    /// V4-06/2.1：从最近工作续接指定已保存版本。
    /// 指定版本使用隔离只读查档（不封档、不降级到基线）；接纳前核对实际绑定、
    /// 版本 ID 与适用的修订 token。任一不符都作为候选错误保留当前会话与保存能力。
    ///
    /// # Errors
    ///
    /// 原片打不开、档库不可用、目标版本缺失/不兼容/保存头变化或预算不足时返回稳定码。
    pub fn open_recent_variant(
        &self,
        path: &Path,
        variant_id: &str,
        expected_revision_token: Option<&str>,
        expected_sha256: Option<&str>,
    ) -> Result<OpenInfo, ServiceError> {
        if variant_id.is_empty() {
            return Err(ServiceError::External("recent.variant_missing".into()));
        }
        let expected = expected_sha256
            .filter(|s| !s.is_empty())
            .map(|sha| SourceBinding {
                canonical_path: path.to_path_buf(),
                sha256: sha.to_ascii_lowercase(),
            });
        let source = self.prepare_source_expected(path, expected.as_ref())?;
        let archive = self
            .archive_handle()
            .ok_or_else(|| ServiceError::External("recent.archive_unavailable".into()))?;
        match archive.lookup_variant(
            &source.binding,
            Some(variant_id),
            source.info.source_kind,
            source.info.effective_size,
            true,
        ) {
            Ok(Lookup::Matched(record)) => {
                if record.variant_id != variant_id {
                    return Err(ServiceError::External("recent.variant_missing".into()));
                }
                if let Some(token) = expected_revision_token.filter(|t| !t.is_empty())
                    && record.revision_token != token
                {
                    return Err(ServiceError::External("recent.variant_updated".into()));
                }
            }
            Ok(Lookup::Incompatible(_)) => {
                return Err(ServiceError::External("recent.variant_incompatible".into()));
            }
            _ => return Err(ServiceError::External("recent.variant_missing".into())),
        }
        let prepared =
            self.prepare_variant_with_expected(path, true, Some(variant_id), expected.as_ref())?;
        if prepared.identity.variant_id != variant_id {
            return Err(ServiceError::External("recent.variant_missing".into()));
        }
        if let Some(token) = expected_revision_token.filter(|t| !t.is_empty())
            && prepared.identity.revision_token != token
        {
            return Err(ServiceError::External("recent.variant_updated".into()));
        }
        self.accept(prepared, None)
    }

    /// 只读准备一段源：规范路径、身份、预算与会话对象。
    /// 不查档、不分配激活代次、不改会话，供 C10 同步的非活动目标复用。
    ///
    /// # Errors
    ///
    /// 打开、身份、格式、方向或预算错误沿用 io 的分类。
    pub(crate) fn prepare_source(&self, path: &Path) -> Result<PreparedSource, ServiceError> {
        self.prepare_source_expected(path, None)
    }

    /// C27 D2/R13：带预期身份的正式读取。规范路径与实际读取的同一份字节在解码、查档、
    /// 首存分类**之前**核对；不符直接 fail closed，不产生新绑定、不降为普通无档。
    pub(crate) fn prepare_source_expected(
        &self,
        path: &Path,
        expected: Option<&SourceBinding>,
    ) -> Result<PreparedSource, ServiceError> {
        let mut span = self.trace.timed("open", TraceContext::source("session"));
        let canonical = path.canonicalize().map_err(|_| {
            ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Open,
                lumicraft_io::IoErrorCode::NotFound,
            ))
        })?;
        // C31/T07：单一打开句柄内取长度上界 → 先租额度 → 同句柄限读核验。
        // 不再按 metadata 预占后另开路径读取（那会在两个句柄之间留下替换／增长窗口）。
        let file = std::fs::File::open(&canonical).map_err(|_| {
            ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Open,
                lumicraft_io::IoErrorCode::NotFound,
            ))
        })?;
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
        let source_lease = self.budget.try_acquire(BudgetKind::Source, declared)?;
        let input = ReadOnlyInput::read_from(file, declared)?;
        // 读入被 io 层限长：实际字节不会超过已租额度，租约无需调整。
        debug_assert!(u64::try_from(input.len()).unwrap_or(u64::MAX) <= declared);
        let bytes = VerifiedBytes::establish(input.clone());
        // C27 D2：同一份读入字节的身份先核对预期；错件在这里 fail closed。
        if let Some(want) = expected
            && !want.sha256.is_empty()
            && !want.sha256.eq_ignore_ascii_case(&bytes.identity().as_hex())
        {
            return Err(ServiceError::Fault("source.identity_mismatch"));
        }
        let limits = limits_from(self.budget.config());
        let source = inspect(&bytes, &limits)?;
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
            color_info: session.source.color_info(),
            develop_info: RawDevelopInfo::from_source(&session.source),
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
    pub(crate) fn prepare(
        &self,
        path: &Path,
        verify_decode: bool,
    ) -> Result<PreparedOpen, ServiceError> {
        self.prepare_variant(path, verify_decode, None)
    }

    pub(crate) fn prepare_variant(
        &self,
        path: &Path,
        verify_decode: bool,
        variant_id: Option<&str>,
    ) -> Result<PreparedOpen, ServiceError> {
        self.prepare_variant_with_expected(path, verify_decode, variant_id, None)
    }

    pub(crate) fn prepare_variant_with_expected(
        &self,
        path: &Path,
        verify_decode: bool,
        variant_id: Option<&str>,
        expected: Option<&SourceBinding>,
    ) -> Result<PreparedOpen, ServiceError> {
        let PreparedSource {
            mut session,
            binding,
            info,
        } = self.prepare_source_expected(path, expected)?;
        let activation_id = self.activation_seq.fetch_add(1, Ordering::SeqCst);
        let (ledger, note, seal_queue, identity) =
            self.restore_ledger(&session, &binding, activation_id, variant_id);
        // V3-03/3.2：把恢复出的当前版本输入配置写进会话源，之后所有走该会话的
        // snapshot/decode/缓存键都按这个解释。此时 session 尚未共享，get_mut 必成。
        if let Some(open) = Arc::get_mut(&mut session) {
            open.set_input_profile(ledger.confirmed().input_profile);
        }
        if verify_decode {
            let snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            )
            .without_person_regions();
            // C13：带 LUT 槽的方案在接纳前核验并绑定资源。V3-09（审阅意见 3）：
            // 资源失联不再让冷开／切版本提前返回——保留原确认文档与其引用，画布用
            // 明确标注的"无 LUT 临时配方"预览，正式导出仍核验原引用并报缺失。
            // 预算不足等其它错误沿原路径返回，可重试。
            // 冷开无最近有效帧时也要能进入编辑：临时配方只影响这一次预览工作图。
            let (view_snapshot, local_lut, lut_recovery) = self.prepare_lut_for_view(&snapshot)?;
            let plan = RenderPlan::compile_with_local_lut(
                &view_snapshot,
                RenderTarget::Full,
                &[],
                Some(local_lut.as_slice()),
            )?;
            // 冷解码结果留在工作缓存里，首帧直接复用；租约由 working_for 自行归还。
            let bytes = session.verified()?;
            if variant_id.is_some() {
                self.working_for_variant_switch(&session.source, &bytes, &plan)?;
            } else {
                self.working_for(&session.source, &bytes, &plan)?;
            }
            Ok(PreparedOpen {
                session,
                binding,
                ledger,
                note,
                seal_queue,
                activation_id,
                info,
                identity,
                lut_recovery,
            })
        } else {
            Ok(PreparedOpen {
                session,
                binding,
                ledger,
                note,
                seal_queue,
                activation_id,
                info,
                identity,
                lut_recovery: false,
            })
        }
    }

    /// 接纳已准备的候选：只有这里改会话、存档绑定与激活代次。
    #[allow(
        clippy::too_many_lines,
        reason = "接纳流程须在同一短提交区内完成会话、绑定与选片代次切换"
    )]
    pub(crate) fn accept(
        &self,
        prepared: PreparedOpen,
        workspace: Option<Workspace>,
    ) -> Result<OpenInfo, ServiceError> {
        self.accept_guarded(prepared, workspace, |_| Ok(()))
    }

    /// V4-09：在短接纳边界内先执行调用方复核（组修订、成员绑定、目标版本、最新意图），
    /// 通过后才把准备好的会话安装为当前编辑会话。
    pub(crate) fn accept_guarded(
        &self,
        mut prepared: PreparedOpen,
        workspace: Option<Workspace>,
        guard: impl FnOnce(&mut PreparedOpen) -> Result<(), ServiceError>,
    ) -> Result<OpenInfo, ServiceError> {
        let curation_gate = lock(&self.curation_commit)?;
        guard(&mut prepared)?;
        self.accept_under_gate(prepared, workspace, curation_gate)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "接纳流程须在同一短提交区内完成会话、绑定与选片代次切换"
    )]
    fn accept_under_gate(
        &self,
        prepared: PreparedOpen,
        workspace: Option<Workspace>,
        curation_gate: std::sync::MutexGuard<'_, ()>,
    ) -> Result<OpenInfo, ServiceError> {
        let PreparedOpen {
            session,
            binding,
            ledger,
            note,
            seal_queue,
            activation_id,
            info,
            identity,
            lut_recovery,
        } = prepared;
        let save_initial_hdr =
            matches!(note, ArchiveNote::Fresh) && ledger.confirmed().hdr.is_some();
        // 单图不显示照片栏，但仍需一份一项组供导出冻结确认快照；组图沿用传入的清单。
        let workspace = workspace.unwrap_or_else(|| {
            let group_no = self.workspace_seq.fetch_add(1, Ordering::SeqCst);
            let photo_id = info.source_id.clone();
            Workspace {
                id: format!("w{group_no}"),
                entries: vec![WorkspaceEntry {
                    photo_id: photo_id.clone(),
                    path: session.path.clone(),
                    name: session
                        .path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned(),
                    failure: None,
                    verified_binding: None,
                    expected_binding: None,
                    member_id: None,
                    rel_path: None,
                }],
                current: Some(photo_id),
                stars: Vec::new(),
                star_generation: 0,
                root_path: None,
                project_id: None,
                binding_generation: 0,
                state_generation: 0,
            }
        });
        // 同图重开前排空尚未落定的写入；这是接纳动作，不发生在准备阶段。
        if self.queue.is_dirty(None) {
            let _settled = self.queue.settle(REOPEN_DRAIN_TIMEOUT);
        }
        // 与选片标记提交互斥：换源/换图落地前等短提交区结束（gate 由调用方持有）。
        let mut state = lock(&self.state)?;
        // V3-13/R1：激活前就判断来源是否变化。同一来源进修图不丢检查，只收起展示；
        // 换组/重连（身份或绑定代次变化）才整体失效旧轮。必须在 move workspace 之前算。
        let same_source = state.workspace.as_ref().is_some_and(|w| {
            w.id == workspace.id
                && w.binding_generation == workspace.binding_generation
                && w.root_path == workspace.root_path
        });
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
        state.variant = Some(identity.clone());
        state.variant_token_aliases.clear();
        state.default_alias = None;
        state.archive_note = Some(note.clone());
        state.activation_id = activation_id;
        state.workspace = Some(workspace);
        state.lut_recovery = lut_recovery;
        self.analysis_invalidate_locked(&mut state);
        let persisted = state_persisted(&note);
        drop(state);
        drop(curation_gate);
        // V3-13/R1：同一来源进修图再返回仍可查看原检查；换组/重连才整体失效旧轮。
        // 同来源仅关闭投影门，等待返回时重新复验。
        if let Ok(mut runtime) = self.culling.lock() {
            if same_source {
                runtime.suspend_for_display();
            } else {
                runtime.reset_workspace();
            }
        }
        self.reset_trial_on_activation();
        self.leave_granted.store(false, Ordering::SeqCst);
        lock(&self.preview)?.reset();
        if self.archive_attached() {
            self.queue
                .attach(binding, persisted, identity.variant_id.clone());
            if seal_queue {
                self.queue.seal();
            }
        } else {
            state = lock(&self.state)?;
            state.binding = None;
            state.variant = None;
            state.variant_token_aliases.clear();
            state.default_alias = None;
            drop(state);
            self.queue.detach();
        }
        let snapshot = self.snapshot_of_confirmed()?;
        lock(&self.state)?.committed = Some(snapshot);
        if save_initial_hdr {
            self.enqueue_save();
        }
        Ok(info)
    }

    /// 打开一个临时组：按稳定顺序试到第一张能正式解码的照片。
    /// 全组不可用或超限时返回错误，旧组与当前照片保持不变。
    ///
    /// # Errors
    ///
    /// 清单不可建、全组无法激活或激活事务正忙。
    pub fn open_group(&self, paths: &[PathBuf]) -> Result<serde_json::Value, ServiceError> {
        // 兼容未带来源的调用：目录按 Directory、多文件按 Files、单文件按 Single 推断。
        // 正式桌面入口走 open_group_with_source，显式来源不由清单总数推断。
        let inferred = if paths.iter().any(|p| p.is_dir()) {
            workspace::OpenSource::Directory
        } else if paths.len() > 1 {
            workspace::OpenSource::Files
        } else {
            workspace::OpenSource::Single
        };
        self.open_group_with_source(paths, inferred)
    }

    /// 带明确来源的组图打开：只有 `Files`（手选多张）按去重入组条目初始化星标。
    ///
    /// # Errors
    ///
    /// 清单不可建、全组无法激活或激活事务正忙。
    pub fn open_group_with_source(
        &self,
        paths: &[PathBuf],
        source: workspace::OpenSource,
    ) -> Result<serde_json::Value, ServiceError> {
        self.begin_switch()?;
        let result = self.open_group_inner(paths, source);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn open_group_inner(
        &self,
        paths: &[PathBuf],
        source: workspace::OpenSource,
    ) -> Result<serde_json::Value, ServiceError> {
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
            stars: Vec::new(),
            star_generation: 0,
            root_path: None,
            project_id: None,
            binding_generation: 0,
            state_generation: 0,
        };
        // 只有手选多张成功入组才打本次星标；从多选器只选一张（Single）与目录都不打。
        if source == workspace::OpenSource::Files {
            let ids = entries
                .iter()
                .map(|e| e.photo_id.clone())
                .collect::<Vec<_>>();
            group = group.with_initial_stars(ids);
        }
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

    /// V3-05/2.1：接纳一份浏览清单，**不激活任何照片、不创建编辑记录、不做 RAW 显影**。
    /// 浏览清单与修图会话各自独立：写入 `state.workspace` 但不动 session/ledger/binding。
    /// 用户随后以 `activate_photo` 从清单正式进修图。大目录不设旧 1000 项上限，以分页承载。
    ///
    /// # Errors
    ///
    /// 清单不可建、激活事务正忙或在途写入未落定时返回稳定错误码。
    pub fn accept_browse(
        &self,
        paths: &[PathBuf],
        source: workspace::OpenSource,
    ) -> Result<serde_json::Value, ServiceError> {
        self.begin_switch()?;
        let result = self.accept_browse_inner(paths, source);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn accept_browse_inner(
        &self,
        paths: &[PathBuf],
        source: workspace::OpenSource,
    ) -> Result<serde_json::Value, ServiceError> {
        self.drain_ordinary_writes()?;
        let group_no = self.workspace_seq.fetch_add(1, Ordering::SeqCst);
        let prefix = format!("w{group_no}-");
        let Discovery { entries, rejected } = workspace::discover_with_limit(paths, &prefix, None)?;
        let file_count = entries.len();
        // 目录来源记住根，供「浏览所在文件夹」与后续重连；新选片页勾选初始为空。
        let root_path = if source == workspace::OpenSource::Directory {
            paths
                .iter()
                .find(|p| p.is_dir())
                .map(|p| p.canonicalize().unwrap_or_else(|_| p.clone()))
        } else {
            None
        };
        let mut group = Workspace::temporary(format!("w{group_no}"), entries, None);
        group.root_path = root_path;
        // 坏项（路径无法规范化的显式项）按失败状态保留在清单，位置不丢。
        for (name, reason) in &rejected {
            group.entries.push(WorkspaceEntry {
                photo_id: format!("{prefix}r{}", group.entries.len() + 1),
                path: PathBuf::from(name),
                name: name.clone(),
                failure: Some(reason.clone()),
                verified_binding: None,
                expected_binding: None,
                member_id: None,
                rel_path: None,
            });
        }
        let wire = group.wire();
        let scan_generation = group.binding_generation;
        let photo_count = group.entries.iter().filter(|e| e.failure.is_none()).count();
        {
            let _curation_gate = lock(&self.curation_commit)?;
            let mut state = lock(&self.state)?;
            state.workspace = Some(group);
        }
        // 换清单使旧检查失效（原工作区的视图与结果不跨组）。
        if let Ok(mut runtime) = self.culling.lock() {
            runtime.reset_workspace();
        }
        Ok(serde_json::json!({
            "workspace": wire,
            "photoCount": photo_count,
            "fileCount": file_count,
            "scanGeneration": scan_generation,
        }))
    }

    /// V3-05/2.1：按页取浏览清单成员。浏览项只含定位与显示名，路径不出现在协议里。
    /// 代次不符返回 `stale`，避免旧扫描的页覆盖新清单。
    ///
    /// # Errors
    ///
    /// 没有清单、清单 ID 或代次不符时返回稳定错误码。
    pub fn browse_page(
        &self,
        workspace_id: &str,
        scan_generation: u64,
        offset: usize,
        limit: usize,
    ) -> Result<serde_json::Value, ServiceError> {
        let state = lock(&self.state)?;
        let group = state
            .workspace
            .as_ref()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if group.id != workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
        if group.binding_generation != scan_generation {
            return Err(ServiceError::Stale("workspace.scan"));
        }
        let total = group.entries.len();
        let end = offset.saturating_add(limit.min(64)).min(total);
        let page: Vec<EntryWire> = if offset >= total {
            Vec::new()
        } else {
            group.entries[offset..end]
                .iter()
                .map(WorkspaceEntry::wire)
                .collect()
        };
        Ok(serde_json::json!({
            "entries": page,
            "offset": offset,
            "total": total,
            "hasMore": end < total,
        }))
    }

    /// V3-05/3.1：按当前浏览清单计算自动配对建议（只读、不改会话、不写存档）。
    /// 每个候选只按内容 probe 头部（EXIF 在前部），有界读取且不触发全图解码。
    /// 返回的配对是**建议**，尚未持久生效；前端据此合并卡片，手配/确认仍走存档条件写。
    ///
    /// # Errors
    ///
    /// 没有清单、清单 ID 不符时返回稳定错误码；单项读失败只跳过该项，不影响其余。
    pub fn browse_pair_suggestions(
        &self,
        workspace_id: &str,
    ) -> Result<serde_json::Value, ServiceError> {
        use std::io::Read as _;
        const PAIR_PROBE_BYTES: usize = 256 * 1024;
        let group = lock(&self.state)?
            .workspace
            .clone()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if group.id != workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
        let root = group.root_path.as_deref();
        let mut candidates: Vec<crate::pairing::PairCandidate> = Vec::new();
        for entry in &group.entries {
            if entry.failure.is_some() {
                continue;
            }
            // 只读前部字节：EXIF APP1/IFD0 都在头部，不做全图解码。
            let Ok(mut file) = std::fs::File::open(&entry.path) else {
                continue;
            };
            let mut head = vec![0u8; PAIR_PROBE_BYTES];
            let n = file.read(&mut head).unwrap_or(0);
            head.truncate(n);
            let p = lumicraft_io::probe(&head);
            let kind = if p.container.is_raw() {
                crate::pairing::PairKind::Raw
            } else if p.container == lumicraft_io::Container::Jpeg {
                crate::pairing::PairKind::Jpeg
            } else {
                continue;
            };
            let rel_dir = entry
                .rel_path
                .as_ref()
                .and_then(|r| r.parent())
                .or_else(|| {
                    root.and_then(|r| entry.path.parent().and_then(|p| p.strip_prefix(r).ok()))
                })
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let meta = p.meta;
            let camera = meta.as_ref().and_then(|m| {
                m.body_serial
                    .clone()
                    .or_else(|| match (m.make.as_deref(), m.model.as_deref()) {
                        (Some(make), Some(model)) => Some(format!("{make} {model}")),
                        _ => None,
                    })
            });
            candidates.push(crate::pairing::PairCandidate {
                photo_id: entry.photo_id.clone(),
                stem: crate::pairing::normalize_stem(&entry.name),
                rel_dir,
                kind,
                date_time: meta.as_ref().and_then(|m| m.date_time_original.clone()),
                camera,
            });
        }
        let suggestions = crate::pairing::suggest_pairs(&candidates);
        let pairs: Vec<serde_json::Value> = self
            .filter_browse_pair_suggestions(&group, suggestions)
            .into_iter()
            .map(|s| {
                serde_json::json!({
                    "rawId": s.raw_id,
                    "jpegId": s.jpeg_id,
                })
            })
            .collect();
        Ok(serde_json::json!({ "pairs": pairs }))
    }

    /// V4-04：候选建议让位给已确认关系与解除排除。任一侧已是既有配对成员时不再建议
    ///（即使另一端不在当前清单），有解除记录时按核验摘要排除。
    fn filter_browse_pair_suggestions(
        &self,
        group: &Workspace,
        suggestions: Vec<crate::pairing::PairSuggestion>,
    ) -> Vec<crate::pairing::PairSuggestion> {
        let Some(archive) = self.archive_handle() else {
            return suggestions;
        };
        let has_exclusions = archive.has_pair_exclusions().unwrap_or(false);
        let max_bytes = self.budget.config().max_source_bytes;
        let mut kept = Vec::new();
        for suggestion in suggestions {
            let (Some(raw_entry), Some(jpeg_entry)) = (
                group
                    .entries
                    .iter()
                    .find(|e| e.photo_id == suggestion.raw_id),
                group
                    .entries
                    .iter()
                    .find(|e| e.photo_id == suggestion.jpeg_id),
            ) else {
                continue;
            };
            if matches!(
                archive.pair_confirmed_for_paths(&raw_entry.path, &jpeg_entry.path),
                Ok(true)
            ) {
                continue;
            }
            if has_exclusions {
                let still_current = || true;
                let sha = |path: &Path| match verify::verify_source(
                    path,
                    group.root_path.as_deref(),
                    None,
                    max_bytes,
                    &still_current,
                ) {
                    verify::Verification::Verified(b) | verify::Verification::Unverified(b) => {
                        Some(b.sha256)
                    }
                    _ => None,
                };
                if let (Some(raw_sha), Some(jpeg_sha)) =
                    (sha(&raw_entry.path), sha(&jpeg_entry.path))
                    && matches!(archive.is_pair_excluded(&raw_sha, &jpeg_sha), Ok(true))
                {
                    continue;
                }
            }
            kept.push(suggestion);
        }
        kept
    }

    /// 切到同组另一张：失败不改变当前照片，可重试错误不标成坏文件。
    ///
    /// # Errors
    ///
    /// 没有组、条目不存在、激活事务正忙或候选打不开时返回稳定错误码。
    pub fn activate_photo(&self, photo_id: &str) -> Result<serde_json::Value, ServiceError> {
        self.activate_photo_verified(photo_id, None)
    }

    /// V4-07/2.6：比较格「用这张续修」的组内接纳核对。
    /// 在离页结算之后复核实际绑定、显示的保存版本与修订；即使目标已是当前照片也执行核对。
    /// 任一不符返回稳定错误，原会话与返回锚点保持不变。
    ///
    /// # Errors
    ///
    /// 没有组、条目不存在、激活事务忙、实际绑定/版本/修订不符或候选打不开时返回稳定码。
    pub fn activate_photo_verified(
        &self,
        photo_id: &str,
        expected: Option<&ExpectedBrowseVariant>,
    ) -> Result<serde_json::Value, ServiceError> {
        // 占用目标先报可重试的「正在同步」，不标坏、不改当前 ID。
        if self.sync_occupies(photo_id) {
            return Err(ServiceError::Busy("sync.target"));
        }
        self.begin_switch()?;
        let result = self.activate_photo_inner(photo_id, expected);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn activate_photo_inner(
        &self,
        photo_id: &str,
        expected: Option<&ExpectedBrowseVariant>,
    ) -> Result<serde_json::Value, ServiceError> {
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
        // C27 D2：项目成员按预期绑定正式读取；错件 fail closed，不降为普通无档。
        let expected_binding = entry.expected_binding.as_ref();
        let prepared =
            match self.prepare_variant_with_expected(&entry.path, true, None, expected_binding) {
                Ok(p) => p,
                Err(error) => {
                    if !is_retryable(&error)
                        && expected.is_none()
                        && let Ok(mut state) = self.state.lock()
                        && let Some(ws) = state.workspace.as_mut()
                    {
                        ws.mark_failed(photo_id, &error.stable_code());
                    }
                    return Err(error);
                }
            };
        if let Some(want) = expected {
            if let Some(sha) = want.sha256.as_deref().filter(|s| !s.is_empty())
                && !prepared.binding.sha256.eq_ignore_ascii_case(sha)
            {
                return Err(ServiceError::Stale("source.mismatch"));
            }
            if !want.variant_id.is_empty() && prepared.identity.variant_id != want.variant_id {
                return Err(ServiceError::Stale("compare.variant"));
            }
            if let Some(token) = want.revision_token.as_deref().filter(|s| !s.is_empty())
                && prepared.identity.revision_token != token
            {
                return Err(ServiceError::Stale("compare.revision"));
            }
        }
        group.clear_failure(photo_id);
        let mut next = group.clone_with_current(photo_id);
        // 一次成功验源后把可信绑定记到成员，切图与保存项目复用。
        let fresh = prepared.binding.clone();
        next.record_verified_binding(photo_id, fresh);
        let _info = self.accept(prepared, Some(next))?;
        self.group_wire()
    }

    pub(super) fn begin_switch(&self) -> Result<(), ServiceError> {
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
    pub(crate) fn group_wire(&self) -> Result<serde_json::Value, ServiceError> {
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

    /// C22 D1：给同组一张照片打星／取消星标。按 `(workspaceId, starGeneration)` 乐观核验，
    /// 过期的星标回执不得覆盖新状态。只改星标，不换当前图、不碰勾选、不写存档。
    ///
    /// # Errors
    ///
    /// 组不符、条目不存在或代次过期时返回稳定错误码。
    pub fn set_workspace_star(
        &self,
        workspace_id: &str,
        photo_id: &str,
        starred: bool,
        expected_generation: u64,
    ) -> Result<serde_json::Value, ServiceError> {
        let mut state = lock(&self.state)?;
        let group = state
            .workspace
            .as_mut()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if group.id != workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
        if group.find(photo_id).is_none() {
            return Err(ServiceError::Fault("workspace.photo"));
        }
        if group.star_generation != expected_generation {
            return Err(ServiceError::Stale("star.generation"));
        }
        // 幂等点击（已星再星）不改代次，但回执仍带回当前权威星标快照。
        group.set_star(photo_id, starred);
        Ok(group.wire())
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
        let (path, expected) = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if group.id != workspace_id {
                return Err(ServiceError::Stale("workspace"));
            }
            let entry = group
                .find(photo_id)
                .ok_or(ServiceError::Fault("workspace.photo"))?;
            (entry.path.clone(), entry.expected_binding.clone())
        };
        // C27 D2/R13：项目成员缩略图按预期身份核对实际源，失败项不展示替代图。
        // FIX10：核验与缩略图共享同一次读取的字节。
        let had_expected = expected.is_some();
        let (verified, binding, _source_lease) =
            match self.read_thumbnail_source(&path, expected.as_ref()) {
                Ok(read) => read,
                Err(ServiceError::Io(error))
                    if had_expected && error.code() == lumicraft_io::IoErrorCode::NotFound =>
                {
                    return Err(ServiceError::Fault("source.identity_mismatch"));
                }
                Err(error) => return Err(error),
            };
        // V3-05/1.3：缩略图消费本轮已核对字节；WebP/AVIF 由 IO 层分流到 Apple 适配层。
        // V4-21/任务8：先以核验过的内容身份读磁盘缓存（命中省解码与编码），
        // 未命中生成后回写；同路径换文件自然落到新键，损坏条目当场重建。
        let digest = binding.sha256.clone();
        let cache = self.thumb_disk_cache();
        let cache_key = thumbnail_cache::ThumbDiskCache::key_for(&digest);
        if let Some(cached) = cache.as_ref().and_then(|cache| cache.get(&cache_key)) {
            let lease = self.budget.try_acquire(
                BudgetKind::IpcCopy,
                u64::try_from(cached.len()).unwrap_or(u64::MAX),
            )?;
            return Ok((cached, lease));
        }
        let bytes = lumicraft_io::thumbnail_png_from_verified(&verified, &binding.canonical_path)?;
        if let Some(cache) = cache.as_ref() {
            cache.put(&cache_key, &bytes);
        }
        let lease = self.budget.try_acquire(
            BudgetKind::IpcCopy,
            u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        )?;
        Ok((bytes, lease))
    }

    /// V4-06/1.4：冷启动最近工作小图。按记录核验原片并用同一份输入字节生成小图，
    /// 与活动工作区无关：不接纳会话、不写档、不改当前画布。
    /// FIX11：最长边 512 的 JPEG 封面，macOS 走 `ImageIO` 降采样。
    ///
    /// # Errors
    ///
    /// 原片缺失、核验不符、格式不可生成小图或预算不足时返回稳定错误码。
    pub fn recent_thumbnail(
        &self,
        path: &Path,
        expected_sha256: Option<&str>,
    ) -> Result<(Vec<u8>, BudgetLease), ServiceError> {
        let expected = expected_sha256
            .filter(|s| !s.is_empty())
            .map(|sha| SourceBinding {
                canonical_path: path.to_path_buf(),
                sha256: sha.to_ascii_lowercase(),
            });
        // FIX10：一次读取同时完成身份核对与缩略图解码，不再按路径重开。
        let (verified, binding, _source_lease) =
            self.read_thumbnail_source(path, expected.as_ref())?;
        let bytes =
            lumicraft_io::recent_thumbnail_jpeg_from_verified(&verified, &binding.canonical_path)?;
        let lease = self.budget.try_acquire(
            BudgetKind::IpcCopy,
            u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        )?;
        Ok((bytes, lease))
    }

    /// FIX10：缩略图读取与核验共用一次有界读取。先按源字节额度租下声明长度再读，
    /// 同一句柄一次读完、一次算摘要；不再把已核验字节交给 `from_digest` 重算第二遍。
    fn read_thumbnail_source(
        &self,
        path: &Path,
        expected: Option<&SourceBinding>,
    ) -> Result<(VerifiedBytes, SourceBinding, BudgetLease), ServiceError> {
        let not_found = || {
            ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Open,
                lumicraft_io::IoErrorCode::NotFound,
            ))
        };
        let canonical = path.canonicalize().map_err(|_| not_found())?;
        let file = std::fs::File::open(&canonical).map_err(|error| {
            let code = if error.kind() == std::io::ErrorKind::PermissionDenied {
                lumicraft_io::IoErrorCode::Permission
            } else {
                lumicraft_io::IoErrorCode::NotFound
            };
            ServiceError::Io(lumicraft_io::IoError::new(lumicraft_io::Stage::Open, code))
        })?;
        let meta = file.metadata().map_err(|_| not_found())?;
        if !meta.is_file() {
            return Err(not_found());
        }
        let declared = meta.len();
        let config_limit = self.budget.config().max_source_bytes;
        if declared > config_limit {
            return Err(ServiceError::Budget("verify.source.limit"));
        }
        if declared == 0 {
            return Err(ServiceError::Io(lumicraft_io::IoError::new(
                lumicraft_io::Stage::Open,
                lumicraft_io::IoErrorCode::Corrupt,
            )));
        }
        let source_lease = self
            .budget
            .try_acquire(BudgetKind::Source, declared.max(1))?;
        let input =
            lumicraft_io::ReadOnlyInput::read_from(file, declared).map_err(ServiceError::Io)?;
        let sha256 = input.identity().as_hex();
        if let Some(expected) = expected
            && !sha256.eq_ignore_ascii_case(&expected.sha256)
        {
            return Err(ServiceError::Fault("source.identity_mismatch"));
        }
        let binding = SourceBinding {
            canonical_path: canonical,
            sha256,
        };
        Ok((
            lumicraft_io::VerifiedBytes::establish(input),
            binding,
            source_lease,
        ))
    }

    /// 查档并建立账本：四种结果都必须可区分，且任何一种都不写库（W04）。
    /// 第三个返回值表示本会话是否必须持续封档（不兼容或存档不可用）。
    fn restore_ledger(
        &self,
        session: &Arc<Session>,
        binding: &SourceBinding,
        activation: u64,
        variant_id: Option<&str>,
    ) -> (EditLedger, ArchiveNote, bool, VariantIdentity) {
        let extent = session.source.effective_size;
        let kind = session.source.source_kind();
        let placement_source = session.source.identity.as_hex();
        // V3-19：无档首次打开时，把实际 HDR 输入解释绑定到初始版本；
        // 首次未编辑即出片也取该分支。既有存档版本走原解释，不受这里影响。
        let initial_doc = match &session.source.hdr {
            Some(info) if info.expandable => {
                EditDocument::baseline_for_hdr(info.branch, info.sdr_base)
            }
            _ => EditDocument::baseline(),
        };
        let baseline = |revision| {
            let mut ledger =
                EditLedger::new(initial_doc.clone(), revision, kind, extent, activation);
            ledger.set_placement_source(placement_source.clone());
            (
                ledger,
                ArchiveNote::Detached,
                false,
                VariantIdentity {
                    variant_id: String::new(),
                    name: String::new(),
                    revision_token: String::new(),
                },
            )
        };
        let Some(archive) = self.archive_handle() else {
            let (ledger, _, _, identity) = baseline(0);
            return (ledger, ArchiveNote::Detached, false, identity);
        };
        match archive.lookup_variant(binding, variant_id, kind, extent, false) {
            Ok(Lookup::Matched(record)) => {
                let doc = record.document.clone();
                let identity = VariantIdentity {
                    variant_id: record.variant_id.clone(),
                    name: record.variant_name.clone(),
                    revision_token: record.revision_token.clone(),
                };
                // V3-02：历史可完整读回时沿两栈恢复，否则只恢复到当前文档（不伪造）。
                let snapshot = archive
                    .load_history(binding, &record.variant_id)
                    .ok()
                    .flatten();
                let mut ledger = match snapshot {
                    Some(history) => {
                        let to_restored = |step: crate::archive::HistoryStepRecord| {
                            crate::gesture::RestoredStep {
                                step_id: step.step_id,
                                revision: step.revision,
                                document: step.document,
                                versions: step.versions,
                            }
                        };
                        EditLedger::restore(
                            doc,
                            record.revision,
                            kind,
                            extent,
                            activation,
                            history.position.current_step_id,
                            record.image_versions.clone(),
                            history.undo.into_iter().map(to_restored).collect(),
                            history.redo.into_iter().map(to_restored).collect(),
                            history.position.next_step,
                        )
                    }
                    None => EditLedger::new(doc, record.revision, kind, extent, activation),
                };
                ledger.set_placement_source(placement_source);
                (
                    ledger,
                    ArchiveNote::Restored {
                        revision: record.revision,
                    },
                    false,
                    identity,
                )
            }
            Ok(Lookup::Clean) => {
                let (ledger, _, _, identity) = baseline(u64::from(initial_doc.hdr.is_some()));
                (ledger, ArchiveNote::Fresh, false, identity)
            }
            Ok(Lookup::SourceChanged { other_revisions }) => {
                let (ledger, _, _, identity) = baseline(0);
                (
                    ledger,
                    ArchiveNote::SourceChanged {
                        records: other_revisions,
                    },
                    false,
                    identity,
                )
            }
            Ok(Lookup::Incompatible(reason)) => {
                let (ledger, _, _, identity) = baseline(0);
                // 只返回封档决定：准备阶段不得改队列，接纳时再落实。
                (ledger, ArchiveNote::Incompatible(reason), true, identity)
            }
            Err(_) => {
                let (ledger, _, _, identity) = baseline(0);
                (ledger, ArchiveNote::Detached, true, identity)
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
            color_info: session.source.color_info(),
            develop_info: RawDevelopInfo::from_source(&session.source),
        })
    }
}

/// 存档查档结论对应的已保存修订（用于队列初始状态）。
fn state_persisted(note: &ArchiveNote) -> Option<u64> {
    match note {
        ArchiveNote::Restored { revision } => Some(*revision),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::{NewPairGroup, PairWrite};
    use crate::pairing::PairSuggestion;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "lumicraft-v404-pairs-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn binding_of(path: &Path) -> SourceBinding {
        match verify::verify_source(path, None, None, 1 << 20, &|| true) {
            verify::Verification::Verified(b) | verify::Verification::Unverified(b) => b,
            other => panic!("fixture should verify: {other:?}"),
        }
    }

    #[test]
    fn suggestions_yield_to_confirmed_pairs_and_exclusions() {
        let root = temp_dir("precedence");
        std::fs::write(root.join("shot.NEF"), b"raw-bytes").unwrap();
        std::fs::write(root.join("shot.JPG"), b"jpeg-bytes").unwrap();
        let found = workspace::discover(std::slice::from_ref(&root), "w1-").unwrap();
        let group = Workspace::temporary("w1".into(), found.entries, None);
        let raw_id = group
            .entries
            .iter()
            .find(|e| e.name == "shot.NEF")
            .unwrap()
            .photo_id
            .clone();
        let jpeg_id = group
            .entries
            .iter()
            .find(|e| e.name == "shot.JPG")
            .unwrap()
            .photo_id
            .clone();
        let suggestion = || {
            vec![PairSuggestion {
                raw_id: raw_id.clone(),
                jpeg_id: jpeg_id.clone(),
            }]
        };

        let service = EditorService::new();
        service.attach_archive(&root.join("data")).unwrap();
        assert_eq!(
            service
                .filter_browse_pair_suggestions(&group, suggestion())
                .len(),
            1,
            "无记录时保留建议"
        );

        // 已确认关系：建议让位（路径匹配任一既有配对成员即排除）。
        let archive = service.archive_handle().unwrap();
        let raw_b = binding_of(&root.join("shot.NEF"));
        let jpeg_b = binding_of(&root.join("shot.JPG"));
        assert_eq!(
            archive
                .create_pair(
                    &NewPairGroup {
                        pair_id: "pair-1".into(),
                        raw: raw_b,
                        jpeg: jpeg_b,
                        shared_flag: crate::archive::SharedFlag::default(),
                    },
                    1,
                )
                .unwrap(),
            PairWrite::Ok { revision: 1 }
        );
        assert!(
            service
                .filter_browse_pair_suggestions(&group, suggestion())
                .is_empty(),
            "已确认配对优先于候选建议"
        );

        // 解除后写入排除：同样按摘要排除。
        assert_eq!(
            archive
                .update_pair("pair-1", 1, None, None, true, 2)
                .unwrap(),
            PairWrite::Ok { revision: 2 }
        );
        assert!(
            service
                .filter_browse_pair_suggestions(&group, suggestion())
                .is_empty(),
            "解除排除优先于候选建议"
        );
        drop(archive);
        service.close_archive().unwrap();
        std::fs::remove_dir_all(root).unwrap();
    }
}
