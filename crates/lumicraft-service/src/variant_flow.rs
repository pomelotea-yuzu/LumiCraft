//! C26 · 方案选取与确认快照接缝（D1/D3）。
//!
//! 这里只改**归属**：原片会话、工作区条目与成像语义都不变。目标方案的候选读档与账本在
//! 变更指针之前备好；指针提交后才安装新代次，迟到回执无法借相同方案 ID 复活。

#![allow(clippy::missing_errors_doc, clippy::needless_pass_by_value)]

use super::{
    ArchiveNote, EditLedger, EditorService, ExportSpec, ExportStart, Lookup, Ordering, RenderPlan,
    RenderTarget, RevisionRecord, ServiceError, VariantEntry, VariantIdentity, lock, same_file,
};

/// 方案操作请求。身份由调用方在首次 `await` 前固定，服务在变更临界区再次核对。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantRequest {
    pub workspace_id: String,
    pub photo_id: String,
    pub activation_id: u64,
    /// 发起方看到的当前方案；空表示尚未建档的默认基线。
    #[serde(default)]
    pub variant_id: Option<String>,
    /// 另存名称；切换时忽略。
    #[serde(default)]
    pub name: Option<String>,
    /// 仅供本次离开未落库确认；不能跳过在途写入，也不授权另存。
    #[serde(default)]
    pub abandon: bool,
    /// 要切换到的方案；另存时忽略。
    #[serde(default)]
    pub target_variant_id: Option<String>,
}

/// 方案操作后的回执：只有指针提交成功才换代次。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantSwitch {
    pub variant: VariantEntry,
    pub activation_id: u64,
    pub edit_context: u64,
    pub revision: u64,
}

impl EditorService {
    #[must_use]
    pub fn hdr_source_renditions(&self) -> Option<(bool, bool)> {
        let state = self.state.lock().ok()?;
        let input = state.session.as_ref()?.source.hdr.as_ref()?;
        Some((
            input.expandable,
            input.sdr_base == lumicraft_core::SdrBase::Verified,
        ))
    }
    /// 当前方案身份；未建档时返回 `None`。
    #[must_use]
    pub fn variant_info(&self) -> Option<VariantEntry> {
        let (identity, binding, activation, revision) = {
            let state = lock(&self.state).ok()?;
            (
                state.variant.as_ref()?.clone(),
                state.binding.clone(),
                state.activation_id,
                state.ledger.as_ref().map_or(0, EditLedger::revision),
            )
        };
        let saved_token = (revision > 0)
            .then(|| {
                binding.as_ref().and_then(|b| {
                    self.queue
                        .saved_token_for(b, &identity.variant_id, revision)
                })
            })
            .flatten();
        // 首次写入由后台线程生成方案 ID；会话身份尚未回填时按存档当前指针补齐。
        if identity.variant_id.is_empty()
            && let (Some(binding), Some(archive)) = (binding.as_ref(), self.archive_handle())
            && let Ok(entries) = archive.list_variants(binding)
        {
            // 首图/旧档可能没有 photo_source 指针；只有唯一方案时才按存档行补齐，
            // 多方案无指针不猜，维持空身份让接纳边界明确拒绝。
            let entry = entries
                .iter()
                .find(|entry| entry.current)
                .or_else(|| (entries.len() == 1).then(|| &entries[0]));
            if let Some(entry) = entry {
                let proven = self
                    .queue
                    .default_save_id(binding)
                    .and_then(|row| {
                        archive
                            .variant_id_for_saved_row(binding, row)
                            .ok()
                            .flatten()
                    })
                    .is_some_and(|id| id == entry.variant_id);
                let mut state = lock(&self.state).ok()?;
                if state.activation_id != activation || state.binding.as_ref() != Some(binding) {
                    return None;
                }
                if let Some(identity) = state.variant.as_mut() {
                    identity.variant_id.clone_from(&entry.variant_id);
                    identity.revision_token.clone_from(&entry.revision_token);
                }
                // 档库行落后于当前确认修订时，回填到的是上一已落盘修订的令牌；它已作为
                // 本修订保存前的会话令牌返回给调用方，须记入别名直到落盘另签令牌。
                if entry.revision < revision {
                    state.remember_variant_token_alias(revision, &entry.revision_token);
                }
                // 保留原方案回填契约；就地重试的别名则必须由同次普通写入回执证明。
                if proven {
                    state.default_alias = Some((
                        activation,
                        VariantIdentity {
                            variant_id: entry.variant_id.clone(),
                            name: entry.name.clone(),
                            revision_token: entry.revision_token.clone(),
                        },
                    ));
                }
                return Some(VariantEntry {
                    revision,
                    ..entry.clone()
                });
            }
        }
        let revision_token = saved_token.unwrap_or_else(|| identity.revision_token.clone());
        if revision_token != identity.revision_token
            && let (Some(binding), Ok(mut state)) = (binding.as_ref(), lock(&self.state))
            && state.activation_id == activation
            && state.binding.as_ref() == Some(binding)
            && let Some(slot) = state.variant.as_mut()
            && slot.variant_id == identity.variant_id
        {
            slot.revision_token.clone_from(&revision_token);
        }
        Some(VariantEntry {
            variant_id: identity.variant_id,
            name: identity.name,
            revision,
            revision_token,
            current: true,
        })
    }

    /// 一张原片下的方案目录；无档返回空，不写库。
    pub fn variant_list(&self) -> Result<Vec<VariantEntry>, ServiceError> {
        let (archive, binding) = {
            let state = lock(&self.state)?;
            (
                self.archive_handle()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
            )
        };
        archive.list_variants(&binding).map_err(Into::into)
    }

    /// 最近一次完整保存列表（异常退出后辨认从哪一步继续）。只报告实际写入过的修订。
    ///
    /// # Errors
    ///
    /// 无档或档库查询失败时返回错误。
    pub fn recent_saved(&self) -> Result<Vec<super::archive::RecentSaved>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        archive.recent_saved(200).map_err(Into::into)
    }

    /// 指定工作区目录的冷启动恢复列表（桌面壳尚未接档时传入应用数据目录）。
    ///
    /// # Errors
    ///
    /// 档库存在但不可读时返回错误。
    pub fn recent_saved_at(
        &self,
        workspace_dir: &std::path::Path,
    ) -> Result<Vec<super::archive::RecentSaved>, ServiceError> {
        super::archive::recent_saved_from_db(workspace_dir).map_err(Into::into)
    }

    /// 以当前确认文档为起点另存命名方案并切过去。
    pub fn variant_save_as(&self, req: VariantRequest) -> Result<VariantSwitch, ServiceError> {
        self.begin_switch()?;
        let result = self.variant_save_as_inner(&req, None);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    /// 以外部冻结的文档为起点另存命名版本（`.lcedit` 导入用）。文档已由调用方校验。
    ///
    /// # Errors
    ///
    /// 身份过期、原片不可读或写入失败时返回错误；失败时留在原版本。
    pub fn variant_from_document(
        &self,
        req: VariantRequest,
        document: super::EditDocument,
    ) -> Result<VariantSwitch, ServiceError> {
        self.begin_switch()?;
        let result = self.variant_save_as_inner(&req, Some(document));
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    /// Create a separate version starting from the source's HDR rendition or verified SDR base.
    ///
    /// # Errors
    /// The requested rendition is unavailable, or the normal version transaction fails.
    pub fn variant_from_hdr_source(
        &self,
        req: VariantRequest,
        hdr: bool,
    ) -> Result<VariantSwitch, ServiceError> {
        let document = {
            let state = lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let input = session
                .source
                .hdr
                .as_ref()
                .ok_or(ServiceError::Fault("hdr.source_unavailable"))?;
            if hdr && input.expandable {
                super::EditDocument::baseline_for_hdr(input.branch, input.sdr_base)
            } else if !hdr && input.sdr_base == lumicraft_core::SdrBase::Verified {
                super::EditDocument::baseline()
            } else {
                return Err(ServiceError::Fault("hdr.source_unavailable"));
            }
        };
        self.variant_from_document(req, document)
    }

    /// 以某个历史步骤的画面为起点另存命名版本。目标必须先按归属解析为完整文档，
    /// 再走与「另存为」相同的身份核对、原片准备与事务提交。
    ///
    /// # Errors
    ///
    /// 目标步骤不可达、身份过期或写入失败时返回错误；失败时留在原版本。
    pub fn variant_from_step(
        &self,
        req: VariantRequest,
        step_id: &str,
    ) -> Result<VariantSwitch, ServiceError> {
        // 先解析并冻结目标文档，再进入切换临界区。
        let document = self.history_step_document(step_id)?;
        self.begin_switch()?;
        let result = self.variant_save_as_inner(&req, Some(document));
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    #[allow(
        clippy::too_many_lines,
        reason = "validate the selected origin before the variant transaction and activation"
    )]
    fn variant_save_as_inner(
        &self,
        req: &VariantRequest,
        origin: Option<super::EditDocument>,
    ) -> Result<VariantSwitch, ServiceError> {
        let name = req
            .name
            .clone()
            .ok_or(ServiceError::Fault("variant.name"))?;
        let (binding, activation, variant_id, group) = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if group.id != req.workspace_id
                || group.current.as_deref() != Some(req.photo_id.as_str())
            {
                return Err(ServiceError::Stale("workspace"));
            }
            if state.activation_id != req.activation_id {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            let variant = state
                .variant
                .as_ref()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            if !self.expected_variant_matches(
                &variant.variant_id,
                state
                    .binding
                    .as_ref()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                req.variant_id.as_deref(),
            ) {
                return Err(ServiceError::Stale("variant"));
            }
            (
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state.activation_id,
                variant.variant_id.clone(),
                group.clone(),
            )
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        self.gate_variant_write(&binding, &variant_id, req.abandon)?;
        // 原片可读、文档可解释、快照可编译都在指针变更前完成。
        let check_hdr_origin = origin.as_ref().is_some_and(|doc| doc.hdr.is_some())
            || (origin.is_some() && self.hdr_source_renditions().is_some());
        let mut prepared =
            self.prepare_variant(&binding.canonical_path, !check_hdr_origin, None)?;
        let document = origin.unwrap_or_else(|| prepared.ledger.confirmed().clone());
        let extent = prepared.info.effective_size;
        let kind = prepared.info.source_kind;
        if check_hdr_origin {
            let snapshot =
                lumicraft_io::snapshot_with_document(&prepared.session.source, &document, 1)
                    .without_person_regions();
            let plan = RenderPlan::compile(&snapshot, RenderTarget::Full)?;
            self.working_for_variant_switch(
                &prepared.session.source,
                &prepared.session.verified()?,
                &plan,
            )?;
        }
        // V3-04/2.6（R2）：把所选起点的文档/版本组在同一次创建事务里落盘，
        // 避免"内存是 A、存档行是 B"导致另建后立即重开跳回 B。
        let origin_json = document
            .to_json()
            .map_err(|_| ServiceError::Fault("variant.origin_document"))?;
        let origin_versions = if check_hdr_origin {
            lumicraft_io::snapshot_with_document(&prepared.session.source, &document, 1).versions
        } else {
            prepared.ledger.versions().clone().for_document(&document)
        };
        let origin_versions_json = serde_json::to_string(&origin_versions)
            .map_err(|_| ServiceError::Fault("variant.origin_versions"))?;
        let stored_origin = super::archive::StoredOrigin {
            document: origin_json,
            document_schema: i64::from(document.schema),
            image_versions: origin_versions_json,
        };
        let entry = archive
            .create_variant(&binding, &name, kind, extent, Some(&stored_origin))
            .map_err(ServiceError::from)?;
        // 新版从修订 1 起，先建好起始历史，保证「另存后立即建保存点/回到某步」可用。
        archive
            .init_history_if_missing(&binding, &entry.variant_id)
            .map_err(ServiceError::from)?;
        prepared.ledger = EditLedger::new(document, 1, kind, extent, activation);
        prepared
            .ledger
            .set_placement_source(prepared.session.source.identity.as_hex());
        prepared.note = ArchiveNote::Restored { revision: 1 };
        prepared.identity = VariantIdentity {
            variant_id: entry.variant_id.clone(),
            name: entry.name.clone(),
            revision_token: entry.revision_token.clone(),
        };
        let edit_context = prepared.ledger.edit_context();
        // Saving a variant re-activates this photo, not a new single-photo
        // workspace. Keep the list, ordered selection identity, and project bindings.
        self.accept(prepared, Some(group))?;
        Ok(VariantSwitch {
            variant: entry,
            activation_id: self.activation_id(),
            edit_context,
            revision: 1,
        })
    }

    /// 切换到该原片下已有方案；所有可失败读档都发生在指针提交之前。
    pub fn variant_switch(&self, req: VariantRequest) -> Result<VariantSwitch, ServiceError> {
        self.variant_switch_checked(req, None)
    }

    /// V4-08/4.4：带所见修订 token 的切版；核对与接纳在同一临界区完成。
    pub fn variant_switch_checked(
        &self,
        req: VariantRequest,
        expected_revision_token: Option<&str>,
    ) -> Result<VariantSwitch, ServiceError> {
        self.begin_switch()?;
        let result = self.variant_switch_inner(&req, expected_revision_token);
        self.switching.store(false, Ordering::SeqCst);
        result
    }

    fn variant_switch_inner(
        &self,
        req: &VariantRequest,
        expected_revision_token: Option<&str>,
    ) -> Result<VariantSwitch, ServiceError> {
        let target = req
            .target_variant_id
            .clone()
            .ok_or(ServiceError::Fault("variant.target"))?;
        let (group, binding, current_variant) = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if group.id != req.workspace_id
                || group.current.as_deref() != Some(req.photo_id.as_str())
            {
                return Err(ServiceError::Stale("workspace"));
            }
            if state.activation_id != req.activation_id {
                return Err(ServiceError::Stale("activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            let variant = state
                .variant
                .as_ref()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            if !self.expected_variant_matches(
                &variant.variant_id,
                state
                    .binding
                    .as_ref()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                req.variant_id.as_deref(),
            ) {
                return Err(ServiceError::Stale("variant"));
            }
            (
                group,
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                variant.variant_id.clone(),
            )
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        self.gate_variant_write(&binding, &current_variant, req.abandon)?;
        // 先按目标方案准备账本、原片解码与快照；失败时指针与当前会话都不变。
        let mut prepared = self.prepare_variant(&binding.canonical_path, true, Some(&target))?;
        // V4-08/4.4：对照时所见修订必须在接纳前仍一致；变化或不匹配则保留原编辑与比较会话。
        if let Some(expected) = expected_revision_token {
            match archive
                .lookup_variant(
                    &binding,
                    Some(&target),
                    prepared.info.source_kind,
                    prepared.info.effective_size,
                    true,
                )
                .map_err(ServiceError::from)?
            {
                Lookup::Matched(record) if record.revision_token == expected => {}
                _ => return Err(ServiceError::Stale("variant_revision")),
            }
        }
        let record = archive
            .switch_variant(
                &binding,
                &target,
                prepared.info.source_kind,
                prepared.info.effective_size,
            )
            .map_err(ServiceError::from)?;
        prepared.identity = VariantIdentity {
            variant_id: record.variant_id.clone(),
            name: record.variant_name.clone(),
            revision_token: record.revision_token.clone(),
        };
        let info = VariantEntry {
            variant_id: record.variant_id.clone(),
            name: record.variant_name.clone(),
            revision: record.revision,
            revision_token: record.revision_token.clone(),
            current: true,
        };
        self.accept(prepared, Some(group.clone_with_current(&req.photo_id)))?;
        Ok(VariantSwitch {
            variant: info,
            activation_id: self.activation_id(),
            edit_context: self.edit_context().unwrap_or(0),
            revision: record.revision,
        })
    }

    /// 离页排空：普通切换必须等落定；仅本次放弃可移除尚未开写的待办。
    fn gate_variant_write(
        &self,
        binding: &super::SourceBinding,
        variant_id: &str,
        abandon: bool,
    ) -> Result<(), ServiceError> {
        if !self.queue.dirty_for(binding, variant_id) {
            return Ok(());
        }
        if abandon {
            let _ = self.queue.abandon();
        }
        if !self.queue.settle(super::REOPEN_DRAIN_TIMEOUT)
            || self.queue.dirty_for(binding, variant_id)
        {
            return Err(ServiceError::Busy("variant.save_pending"));
        }
        Ok(())
    }

    /// 兼容单张出票：只用调用方此前确认的归属，缺凭据或过期请求不回读实时值补齐。
    #[allow(
        clippy::too_many_lines,
        reason = "接纳按冻结依赖逐项解析并一次装配，集中便于审计"
    )]
    pub fn submit_export_checked(
        &self,
        mut spec: ExportSpec,
        binding: &super::SourceBinding,
        activation: u64,
        variant_id: &str,
        revision: u64,
        revision_token: &str,
    ) -> Result<ExportStart, ServiceError> {
        let (session, mut snapshot, skin_slot, warp_slot, confirmed_document) = {
            let state = lock(&self.state)?;
            let current = state
                .binding
                .as_ref()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            if current != binding {
                return Err(ServiceError::Stale("binding"));
            }
            Self::require_variant_locked(&state, activation, variant_id)?;
            let identity = state
                .variant
                .as_ref()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            if identity.revision_token != revision_token {
                return Err(ServiceError::Stale("revision_token"));
            }
            let source = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            // C30 D5：确认值是唯一事实来源。在同一把锁内从刚核对的账本确认文档派生快照，
            // 不用另行发布的 `committed` 镜像，也不回读实时值补齐。镜像与账本不一致时
            // 明确拒绝，避免 R+1 凭据配上仍为 R 的镜像过门。
            if ledger.revision() != revision {
                return Err(ServiceError::Stale("revision"));
            }
            let snapshot = lumicraft_io::snapshot_with_document(
                &source.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            let mirror = state.committed.as_ref().ok_or(ServiceError::NotCommitted)?;
            if mirror != &snapshot {
                return Err(ServiceError::Stale("export_mirror"));
            }
            if spec.snapshot != snapshot {
                return Err(ServiceError::Stale("export_snapshot"));
            }
            (
                super::Arc::clone(source),
                snapshot,
                ledger.confirmed().skin.clone(),
                ledger.confirmed().warp.clone(),
                ledger.confirmed().clone(),
            )
        };
        // V4-15/11：新票据按所见解释出片（旧冻结票保留原引擎标签）。
        crate::stamp_blur_interpretation(&mut spec.snapshot);
        crate::stamp_blur_interpretation(&mut snapshot);
        if same_file(&spec.target, &session.path) {
            return Err(ServiceError::Fault("target_is_source"));
        }
        let local_lut = self.prepare_local_lut(&snapshot)?;
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        let skin = crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            skin_slot.as_ref(),
            person.as_ref(),
        )?;
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            warp_slot.as_ref(),
            person.as_ref(),
        )?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同身份。
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &snapshot,
            session.source.effective_size,
        )?;
        let plan = crate::person::compile_plan_with_deps(
            &snapshot,
            RenderTarget::Full,
            &[],
            Some(local_lut.as_slice()),
            person.as_ref(),
            skin.as_ref().map(|attachment| &attachment.binding),
            warp.as_ref().map(|attachment| &attachment.binding),
            None,
            auto.as_ref(),
            None,
            None,
            &ranges,
            Some(&confirmed_document),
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
                gate.bind_warp(task.id, warp.clone());
                gate.bind_auto(task.id, auto.clone());
                gate.bind_ranges(task.id, ranges.clone());
                task.person = person;
                task.skin = skin;
                task.warp = warp;
                task.makeup = None;
                task.auto = auto;
                task.ranges = ranges;
                Ok(ExportStart::Accepted(task))
            }
            ExportStart::Busy => Ok(ExportStart::Busy),
        }
    }

    /// 撤销：与归属核对共用同一状态锁，迟到的旧方案撤销不能改动 B。
    pub fn undo_variant(
        &self,
        activation: u64,
        variant_id: &str,
    ) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
        let record = {
            let mut state = lock(&self.state)?;
            Self::require_variant_locked(&state, activation, variant_id)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let record = ledger.undo()?;
            let revision = ledger.revision();
            let draft = ledger.confirmed().global.clone();
            state.revision = revision;
            state.draft = draft;
            self.analysis_invalidate_locked(&mut state);
            record
        };
        self.sync_preview_generations();
        self.publish_committed()?;
        Ok(record)
    }

    /// 重做：与撤销走同一道归属门。
    pub fn redo_variant(
        &self,
        activation: u64,
        variant_id: &str,
    ) -> Result<RevisionRecord, ServiceError> {
        self.invalidate_trial();
        let record = {
            let mut state = lock(&self.state)?;
            Self::require_variant_locked(&state, activation, variant_id)?;
            let ledger = state.ledger.as_mut().ok_or(ServiceError::NoSession)?;
            let record = ledger.redo()?;
            let revision = ledger.revision();
            let draft = ledger.confirmed().global.clone();
            state.revision = revision;
            state.draft = draft;
            self.analysis_invalidate_locked(&mut state);
            record
        };
        self.sync_preview_generations();
        self.publish_committed()?;
        Ok(record)
    }

    /// 后台首次保存生成方案 ID 后，会话身份可能尚未回填；用存档当前指针补齐核对。
    pub(crate) fn expected_variant_matches(
        &self,
        state_variant: &str,
        binding: &super::SourceBinding,
        expected: Option<&str>,
    ) -> bool {
        let Some(expected) = expected else {
            return true;
        };
        if state_variant == expected {
            return true;
        }
        if !state_variant.is_empty() {
            return false;
        }
        let (Some(archive), Some(binding)) = (self.archive_handle(), Some(binding)) else {
            return false;
        };
        archive.list_variants(binding).is_ok_and(|entries| {
            entries
                .iter()
                .any(|entry| entry.current && entry.variant_id == expected)
        })
    }

    /// 在状态锁内核对发令代次与方案。相同方案 ID 的 A→B→A 也不能让旧回执复活。
    pub(crate) fn require_variant_locked(
        state: &super::ServiceState,
        activation: u64,
        variant_id: &str,
    ) -> Result<(), ServiceError> {
        if state.activation_id != activation {
            return Err(ServiceError::Stale("activation"));
        }
        if state
            .variant
            .as_ref()
            .is_none_or(|v| v.variant_id != variant_id)
        {
            return Err(ServiceError::Stale("variant"));
        }
        Ok(())
    }
}
