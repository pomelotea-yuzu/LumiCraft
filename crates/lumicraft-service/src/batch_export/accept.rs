// 源码模块边界整理 · 服务批：批导接纳与冻结。
use super::{
    ActiveBatch, Arc, AtomicBool, BatchExportRequest, BatchItem, BatchItemState, BatchStart,
    EditDocument, EditorService, ExportBatch, ExportScope, ExportTicket, FrozenArchive,
    ImagingSnapshot, Lookup, MAX_TICKET_METADATA_BYTES, Ordering, OutputSize, PathBuf,
    PreparedItem, PreparedSource, ServiceError, SourceBinding, StrictFrozenRow, StrictHeader,
    StrictRequest, WorkspaceEntry, allocate_named, digest_bounded, failed_ticket, lock,
    resolve_scope, snapshot_json_len, strict_scope_ids, verify_current_identity, warp_metadata_len,
};
#[cfg(test)]
use crate::export_probe::ExportProbePoint;

impl EditorService {
    /// 接纳一批导出：核对组／激活／当前确认修订，按清单顺序展开范围，冻结每图编辑。
    ///
    /// # Errors
    ///
    /// 无会话、无存档、令牌过期、范围为空或越组、目录非法、已有批次在跑。
    #[allow(clippy::too_many_lines)]
    pub fn export_begin(&self, req: &BatchExportRequest) -> Result<BatchStart, ServiceError> {
        self.export_begin_inner(req, None, None, &[])
    }

    #[allow(clippy::too_many_lines)]
    pub(crate) fn export_begin_inner(
        &self,
        req: &BatchExportRequest,
        output: Option<&Arc<crate::export_finish::FrozenOutput>>,
        reviewed: Option<&[crate::export_preflight::ExportReviewRow]>,
        excluded: &[String],
    ) -> Result<BatchStart, ServiceError> {
        // V3-10：非法长边在提交前说明，不用回落到别的规格冒充成功。
        if let OutputSize::MaxLongEdge(edge) = req.size
            && !(OutputSize::MIN_LONG_EDGE..=OutputSize::MAX_LONG_EDGE).contains(&edge)
        {
            return Err(ServiceError::Fault("export.size.invalid"));
        }
        // V3-18/2.3：格式不支持写回拍摄参数而用户要求保留时，明确拒绝，
        // 不静默丢弃已勾选的隐私字段（审阅 R1「预检区分格式无法写入」）。
        if req.privacy.as_ref().is_some_and(|p| !p.keep.is_empty())
            && !lumicraft_io::capability(req.format.encode_format()).exif_write
        {
            return Err(ServiceError::Fault("export.privacy.unsupported"));
        }
        // C22 D4/R18：退出意图先赢则拒绝新票；与装批短仲裁共用同一状态。
        self.require_exit_admission()?;
        if req.format.is_hdr() {
            if !matches!(req.scope, ExportScope::Current) {
                return Err(ServiceError::Fault("export.hdr.single_only"));
            }
            if !lumicraft_io::encoder_available(req.format.encode_format()) {
                return Err(ServiceError::Fault("export.hdr.unavailable"));
            }
        }
        if !matches!(req.scope, ExportScope::Current) {
            if req.manifest_id.is_none() {
                // 保留旧范围的结构错误，但合法范围也不能靠裸请求放行。
                if let Ok(state) = lock(&self.state)
                    && let Some(group) = &state.workspace
                    && let Some(current) = &group.current
                    && let Err(error) = strict_scope_ids(group, current, &req.scope)
                {
                    return Err(error);
                }
                return Err(ServiceError::Stale("manifest.none"));
            }
            if !req.target_dir.is_dir() {
                return Err(ServiceError::Fault("target_directory"));
            }
            self.begin_manifest_verify()?;
            let result = self.export_begin_with_manifest(req, output, reviewed, excluded);
            self.end_manifest_verify();
            return result;
        }
        if self.batch_busy() {
            return Ok(BatchStart::Busy);
        }
        if !req.target_dir.is_dir() {
            return Err(ServiceError::Fault("target_directory"));
        }
        // 接纳锁内一次取会话、账本与组：范围与当前确认在同一边界固定。
        let (
            group,
            current_source,
            current_binding,
            current_variant,
            current_token,
            current_snapshot,
            current_skin_slot,
            current_warp_slot,
            current_makeup_slot,
            current_hdr_document,
        ) = {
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
            if ledger.is_frozen() || ledger.revision() != req.base_revision {
                return Err(ServiceError::Stale("revision"));
            }
            // UI03 R05：Current 正式接纳核对展示时固定的来源确认；兼容路径如旧。
            verify_current_identity(req, &group, &state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let mut snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            snapshot.validate_params()?;
            crate::stamp_blur_interpretation(&mut snapshot);
            (
                group,
                session.source.clone(),
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state.variant.as_ref().map(|v| v.variant_id.clone()),
                state.variant.as_ref().map(|v| v.revision_token.clone()),
                snapshot,
                ledger.confirmed().skin.clone(),
                ledger.confirmed().warp.clone(),
                ledger.confirmed().makeup.clone(),
                Some(ledger.confirmed().clone()),
            )
        };
        let ids = resolve_scope(&group, &req.current_photo_id, &req.scope)?;
        let entries: Vec<WorkspaceEntry> = ids
            .iter()
            .map(|id| {
                group
                    .find(id)
                    .cloned()
                    .ok_or(ServiceError::Fault("workspace.photo"))
            })
            .collect::<Result<_, _>>()?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // 同一次只读事务截下所有路径的原始行；其后的保存不进入这批票。
        let paths: Vec<PathBuf> = entries.iter().map(|e| e.path.clone()).collect();
        let frozen: FrozenArchive = archive.frozen_rows(&paths)?;

        let names = allocate_named(&entries, req.format.extension(), req.naming.as_ref());
        let mut metadata = 0usize;
        let mut tickets = Vec::with_capacity(entries.len());
        for (entry, file_name) in entries.iter().zip(names) {
            let is_current = entry.photo_id == req.current_photo_id;
            // 当前项在同一状态锁内已取到确认快照与源结论，不再读存档视图。
            let (
                snapshot,
                source,
                binding,
                variant_id,
                revision_token,
                skin_slot,
                warp_slot,
                makeup_slot,
                frozen_document,
            ) = if is_current {
                (
                    current_snapshot.clone(),
                    current_source.clone(),
                    current_binding.clone(),
                    current_variant.clone(),
                    current_token.clone(),
                    current_skin_slot.clone(),
                    current_warp_slot.clone(),
                    current_makeup_slot.clone(),
                    current_hdr_document.clone(),
                )
            } else if entry.failure.is_some() {
                tickets.push(failed_ticket(
                    entry,
                    req,
                    file_name,
                    "source.unavailable".to_string(),
                ));
                continue;
            } else {
                let choice = req
                    .target_variants
                    .iter()
                    .find(|choice| choice.photo_id == entry.photo_id);
                match self.prepare_noncurrent(
                    entry,
                    &frozen,
                    choice.and_then(|choice| choice.variant_id.as_deref()),
                    choice.and_then(|choice| choice.revision_token.as_deref()),
                ) {
                    Ok(item) => {
                        let Ok(snapshot) = Self::snapshot_for(&item) else {
                            tickets.push(failed_ticket(
                                entry,
                                req,
                                file_name,
                                "document.invalid".to_string(),
                            ));
                            continue;
                        };
                        (
                            snapshot,
                            item.source,
                            item.binding,
                            item.variant_id,
                            item.revision_token,
                            item.document.skin.clone(),
                            item.document.warp.clone(),
                            item.document.makeup.clone(),
                            Some(item.document),
                        )
                    }
                    Err(reason) => {
                        tickets.push(failed_ticket(entry, req, file_name, reason.to_string()));
                        continue;
                    }
                }
            };
            let hdr_problem = match snapshot.hdr.as_ref() {
                Some(_) if !matches!(req.scope, ExportScope::Current) => {
                    Some("export.hdr.single_only")
                }
                Some(hdr) if hdr.is_blocked() => Some("export.hdr.blocked"),
                None if req.format.is_hdr() => Some("export.hdr.not_hdr"),
                _ => None,
            };
            if let Some(reason) = hdr_problem {
                tickets.push(failed_ticket(entry, req, file_name, reason.into()));
                continue;
            }
            // 引用从这份已确认快照取；绑定在接纳边界逐项完成，失败只留回执。
            let snapshot = self.capture_external(&snapshot);
            let inputs = match self.prepare_external(&snapshot.external_refs) {
                Ok(inputs) => inputs,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            metadata = metadata
                .saturating_add(snapshot_json_len(&snapshot))
                .saturating_add(warp_metadata_len(warp_slot.as_ref()));
            if metadata > MAX_TICKET_METADATA_BYTES {
                return Err(ServiceError::Budget("batch_metadata"));
            }
            let local_lut = match self.prepare_local_lut(&snapshot) {
                Ok(lut) => lut,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let (target, dimensions) = match req
                .size
                .resolve(&snapshot, &source, req.format)
                .and_then(|(target, dimensions)| {
                    if let Some(output) = output {
                        output.validate_extent(dimensions)?;
                    }
                    Ok((target, dimensions))
                }) {
                Ok(resolved) => resolved,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let person = match crate::person::resolve_person_attachment(self, &snapshot) {
                Ok(person) => person,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let skin = match crate::skin::resolve_skin_attachment(
                self,
                &snapshot,
                skin_slot.as_ref(),
                person.as_ref(),
            ) {
                Ok(skin) => skin,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let warp = match crate::warp::resolve_warp_attachment(
                self,
                &snapshot,
                warp_slot.as_ref(),
                person.as_ref(),
            ) {
                Ok(warp) => warp,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let makeup = match crate::makeup::resolve_makeup_attachment(
                self,
                &snapshot,
                makeup_slot.as_ref(),
                person.as_ref(),
            ) {
                Ok(makeup) => makeup,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            let auto = match crate::auto_mask::resolve_auto_attachments(self, &snapshot) {
                Ok(auto) => auto,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            // C19：接纳点核对并冻结合成附件；缺必需依赖的项按具体原因失败，不派工。
            let auto_bindings = auto
                .as_ref()
                .map_or(&[][..], |attachment| attachment.bindings.as_slice());
            let composition = match self.resolve_composition_binding(
                &snapshot,
                auto_bindings,
                source.effective_size,
            ) {
                Ok(composition) => composition,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            // C21：接纳点核对并冻结确认深度附件；坏档按具体原因失败，不派工。
            let lens = match self.resolve_lens_attachment(&snapshot) {
                Ok(lens) => lens,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            // V3-22/FIX10：图层树随票冻结；缺件或坏对象按行受阻，其余行照常出片。
            let layer_tree = match self.resolve_export_layer_tree(&snapshot, source.effective_size)
            {
                Ok(tree) => tree,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            // V3-21：自动景深 v2 深度随票冻结；坏档 fail closed，不派工。
            let photo_blur_depth = match self.resolve_photo_blur_depth(&snapshot) {
                Ok(depth) => depth,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同身份。
            let ranges = match crate::manual_mask_range::resolve_range_bindings(
                self,
                &snapshot,
                source.effective_size,
            ) {
                Ok(ranges) => ranges,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    continue;
                }
            };
            if let Err(error) = self.resolve_generative_binding(&snapshot) {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                continue;
            }
            let plan = match crate::person::compile_plan_with_deps(
                &snapshot,
                target,
                &inputs,
                Some(local_lut.as_slice()),
                person.as_ref(),
                skin.as_ref().map(|attachment| &attachment.binding),
                warp.as_ref().map(|attachment| &attachment.binding),
                makeup.as_ref().map(|attachment| &attachment.binding),
                auto.as_ref(),
                composition.as_ref().map(|attachment| &attachment.binding),
                lens.as_ref().map(|attachment| &attachment.ops),
                &ranges,
                frozen_document.as_ref(),
            ) {
                Ok(plan) => plan,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.to_string()));
                    continue;
                }
            };
            let target_path = match req.target_file.as_deref() {
                Some(file) if entries.len() == 1 => file.to_path_buf(),
                Some(_) => return Err(ServiceError::Fault("target_file_scope")),
                None => req.target_dir.join(&file_name),
            };
            tickets.push(ExportTicket {
                photo_id: entry.photo_id.clone(),
                row_id: None,
                path: entry.path.clone(),
                source,
                binding,
                variant_id,
                revision_token,
                snapshot,
                frozen_document,
                inputs,
                local_lut,
                person,
                skin,
                warp_slot: warp.as_ref().and(warp_slot),
                warp,
                makeup,
                auto,
                composition,
                lens,
                photo_blur_depth,
                layer_tree,
                makeup_slot: makeup_slot.clone(),
                format: req.format,
                size: req.size,
                plan_id: plan.plan_id,
                file_name,
                target: target_path,
                preflight_skip: false,
                prepare_failure: None,
                privacy: req.privacy.clone().unwrap_or_default(),
                output: output.cloned(),
                dimensions: Some(dimensions),
                journal_key: None,
                migration_guard: None,
            });
        }
        let filtered = Self::reviewed_without_excluded(reviewed, excluded);
        Self::verify_reviewed_tickets(filtered.as_deref(), &mut tickets)?;
        let id = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let batch = ExportBatch {
            id,
            items: tickets
                .iter()
                .map(|ticket| BatchItem {
                    photo_id: ticket.photo_id.clone(),
                    row_id: ticket.row_id.clone(),
                    state: match &ticket.prepare_failure {
                        Some(reason) if ticket.preflight_skip => BatchItemState::Skipped {
                            reason: reason.clone(),
                        },
                        Some(reason) => BatchItemState::Failed {
                            reason: reason.clone(),
                            retryable: false,
                            attempt: 0,
                        },
                        None => BatchItemState::Pending,
                    },
                })
                .collect(),
            done: false,
            stopped: false,
            format: req.format,
            size: req.size,
        };
        // Match the state → batch lock order used by manifest acceptance.
        let state = lock(&self.state)?;
        if req.current_confirmation.is_some() {
            verify_current_identity(req, &group, &state)?;
        }
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Ok(BatchStart::Busy);
        }
        let mut active = ActiveBatch {
            id,
            queue_id: None,
            batch: batch.clone(),
            tickets,
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
            retry: None,
            retained_tickets: Vec::new(),
            migration_generation: None,
        };
        self.persist_new_export(&mut active)?;
        *slot = Some(active);
        drop(slot);
        drop(state);
        if let Ok(mut last) = self.last_batch.lock() {
            *last = None;
        }
        Ok(BatchStart::Accepted(batch))
    }

    /// FIX05 D3 · 所选／整组接纳：清单表头 → 逐项重验 → 同事务严格冻结 → 原子装批位。
    /// 与当前范围的两条路径不共用宽松入口；`Busy` 不消费仍有效的清单。
    #[allow(clippy::too_many_lines)]
    fn export_begin_with_manifest(
        &self,
        req: &BatchExportRequest,
        output: Option<&Arc<crate::export_finish::FrozenOutput>>,
        reviewed: Option<&[crate::export_preflight::ExportReviewRow]>,
        excluded: &[String],
    ) -> Result<BatchStart, ServiceError> {
        let wanted_id = req
            .manifest_id
            .ok_or(ServiceError::Stale("manifest.none"))?;
        let (manifest, stored_bindings) = {
            let state = lock(&self.manifest)?;
            let found = state
                .current
                .as_ref()
                .ok_or(ServiceError::Stale("manifest.none"))?;
            if found.manifest_id != wanted_id {
                return Err(ServiceError::Stale("manifest.id"));
            }
            (found.clone(), state.bindings.clone())
        };
        // C27 D4/T07：迁移若先于装批赢得接纳序点，未入槽的旧准备一律过期；
        // 任一冻结绑定已失效就不成立，不回填清单、不立旧票。
        if stored_bindings
            .iter()
            .flatten()
            .any(|b| self.binding_invalidated(b))
        {
            return Err(ServiceError::Stale("binding.generation"));
        }
        // V4-11：选片纯浏览与命名组图来源没有活动修图会话，按清单来源核对后冻结。
        if manifest.source != "editor" {
            return self.export_begin_plan_manifest(
                req,
                &manifest,
                &stored_bindings,
                output,
                reviewed,
                excluded,
            );
        }
        let (
            group,
            current_source,
            current_binding,
            current_variant,
            current_token,
            _current_snapshot,
            current_document,
            current_revision,
            group_star_generation,
        ) = {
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
            if ledger.is_frozen() || ledger.revision() != req.base_revision {
                return Err(ServiceError::Stale("revision"));
            }
            // UI03 R05：Current 正式接纳核对展示时固定的来源确认；兼容路径如旧。
            verify_current_identity(req, &group, &state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let mut snapshot = lumicraft_io::snapshot_with_document(
                &session.source,
                ledger.confirmed(),
                ledger.revision(),
            );
            snapshot.validate_params()?;
            crate::stamp_blur_interpretation(&mut snapshot);
            let star_generation = group.star_generation;
            (
                group,
                session.source.clone(),
                state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?,
                state.variant.as_ref().map(|v| v.variant_id.clone()),
                state.variant.as_ref().map(|v| v.revision_token.clone()),
                snapshot,
                ledger.confirmed().clone(),
                ledger.revision(),
                star_generation,
            )
        };
        if manifest.workspace_id != req.workspace_id
            || manifest.current_photo_id != req.current_photo_id
            || manifest.activation_id != req.activation_id
            || manifest.base_revision != req.base_revision
            || manifest.variant_id.as_deref() != req.variant_id.as_deref()
            || manifest.revision_token.as_deref() != req.base_revision_token.as_deref()
        {
            return Err(ServiceError::Stale("manifest.header"));
        }
        // C27 D4：当前绑定同样在最终入槽点核对，旧票不借新定位出片。
        if self.binding_invalidated(&current_binding) {
            return Err(ServiceError::Stale("binding.generation"));
        }
        // C22 D3/R15：范围种类必须一致；Stars 还须钉住准备时的星标代次。
        // 即使有序列表相同（改回又改回、或不同范围同序），也不得混用旧票。
        let manifest_scope_kind = manifest.scope.get("scope").and_then(|v| v.as_str());
        let req_scope_kind = match req.scope {
            ExportScope::Current => "current",
            ExportScope::Selected { .. } => "selected",
            ExportScope::All => "all",
            ExportScope::Stars => "stars",
            ExportScope::Culling { .. } => "culling",
            ExportScope::PhotoSet { .. } => "photoSet",
        };
        if manifest_scope_kind != Some(req_scope_kind) {
            return Err(ServiceError::Stale("manifest.scope_kind"));
        }
        if matches!(req.scope, ExportScope::Stars)
            && manifest.star_generation != Some(group_star_generation)
        {
            return Err(ServiceError::Stale("manifest.star_generation"));
        }
        let ids = strict_scope_ids(&group, &req.current_photo_id, &req.scope)?;
        if ids != manifest.photo_ids() {
            return Err(ServiceError::Stale("manifest.scope"));
        }
        let entries = ids
            .iter()
            .map(|id| {
                group
                    .find(id)
                    .cloned()
                    .ok_or(ServiceError::Fault("workspace.photo"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let still_live = || {
            lock(&self.manifest).is_ok_and(|state| {
                state
                    .current
                    .as_ref()
                    .is_some_and(|m| m.manifest_id == wanted_id)
            })
        };
        let max_bytes = self.budget.config().max_source_bytes;
        let mut verified: Vec<Option<PreparedSource>> = Vec::with_capacity(entries.len());
        let mut source_failures: Vec<Option<String>> = vec![None; entries.len()];
        for (index, entry) in entries.iter().enumerate() {
            if excluded.contains(&entry.photo_id) {
                verified.push(None);
                continue;
            }
            // C22 D3/R16：准备时已展示为不可用的行保留原原因，绝不重新解释为可出项。
            if manifest
                .row(&entry.photo_id)
                .is_some_and(|row| row.kind == "unavailable")
            {
                let reason = manifest
                    .row(&entry.photo_id)
                    .and_then(|row| row.reason)
                    .unwrap_or("archive.unavailable");
                source_failures[index] = Some(reason.to_string());
                verified.push(None);
                continue;
            }
            // C22 D3/R16：Stars 里原展示为可用的行若在冻结时失效，整单作废重确认，
            // 不悄悄降级成失败行、也不补成实时票。
            let stars_scope = matches!(req.scope, ExportScope::Stars);
            let invalidate_on_change = || {
                if stars_scope {
                    Err(ServiceError::Stale("manifest.stars_changed"))
                } else {
                    Ok(())
                }
            };
            let (canonical, sha) = match digest_bounded(&entry.path, max_bytes, &still_live) {
                Ok(pair) => pair,
                Err(error) => {
                    if stars_scope {
                        return Err(ServiceError::Stale("manifest.stars_changed"));
                    }
                    source_failures[index] = Some(error.stable_code());
                    verified.push(None);
                    continue;
                }
            };
            let stored = stored_bindings
                .get(index)
                .and_then(Option::as_ref)
                .ok_or(ServiceError::Stale("manifest.bindings"))?;
            if stored.canonical_path != canonical || stored.sha256 != sha {
                invalidate_on_change()?;
                source_failures[index] = Some("source.changed".to_string());
                verified.push(None);
                continue;
            }
            if let Ok(prepared) = self.prepare_source(&entry.path) {
                if entry.photo_id == req.current_photo_id
                    && (prepared.binding != current_binding || sha != current_binding.sha256)
                {
                    source_failures[index] = Some("source.changed".to_string());
                    verified.push(None);
                } else {
                    verified.push(Some(prepared));
                }
            } else {
                source_failures[index] = Some("source.unavailable".to_string());
                verified.push(None);
            }
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        if current_token.as_deref().is_none_or(str::is_empty) {
            let headers = archive.strict_headers(std::slice::from_ref(&current_binding))?;
            match headers.first() {
                // 档库无该绑定记录：全新未保存方案，正常基线。
                Some(StrictHeader::NoRecord) | None => {}
                // token 空说明会话按"首次保存"打开；若档库记录的修订恰为本次接纳钉住的
                // 会话修订，则是后台保存线程刚落盘的同一方案，而非外部陈旧记录，放行。
                // 这消除「内存已 commit、档库写入与出片接纳竞态」导致的偶发误判。
                Some(StrictHeader::Confirmed { revision, .. })
                    if *revision == req.base_revision => {}
                // 其余（含不可用）按陈旧清单拒绝，不回退、不猜。
                _ => return Err(ServiceError::Stale("manifest.current")),
            }
        }
        // 这次只读事务就是非当前项的冻结截止点；安装批位之前的指针变化不再回读。
        let mut requests = Vec::new();
        for (index, entry) in entries.iter().enumerate() {
            if entry.photo_id == req.current_photo_id
                || excluded.contains(&entry.photo_id)
                || source_failures[index].is_some()
                || manifest
                    .row(&entry.photo_id)
                    .is_some_and(|row| row.kind == "unavailable")
            {
                continue;
            }
            let row = manifest
                .row(&entry.photo_id)
                .ok_or(ServiceError::Stale("manifest.row"))?;
            let prepared = verified[index]
                .as_ref()
                .ok_or(ServiceError::Fault("source.unavailable"))?;
            requests.push(StrictRequest {
                binding: prepared.binding.clone(),
                variant_id: row.variant_id.clone().unwrap_or_default(),
                revision_token: row.revision_token.clone().unwrap_or_default(),
                kind: prepared.info.source_kind,
                extent: prepared.info.effective_size,
            });
        }
        let frozen = if requests.is_empty() {
            Vec::new()
        } else {
            archive.strict_frozen_rows(&requests, MAX_TICKET_METADATA_BYTES)?
        };
        // 测试专用相位握手：截止点已过、批位未装；不新增生产等待点。
        #[cfg(test)]
        self.probe_wait(ExportProbePoint::ManifestFrozenBeforeInstall);
        let mut frozen_iter = frozen.into_iter();
        let names = allocate_named(&entries, req.format.extension(), req.naming.as_ref());
        let mut metadata = 0usize;
        let mut tickets = Vec::with_capacity(entries.len());
        for (index, (entry, file_name)) in entries.iter().zip(names).enumerate() {
            if excluded.contains(&entry.photo_id) {
                continue;
            }
            if let Some(reason) = &source_failures[index] {
                tickets.push(failed_ticket(entry, req, file_name, reason.clone()));
                continue;
            }
            let row = manifest
                .row(&entry.photo_id)
                .ok_or(ServiceError::Stale("manifest.row"))?;
            let prepared = if entry.photo_id == req.current_photo_id {
                PreparedItem {
                    source: current_source.clone(),
                    binding: current_binding.clone(),
                    variant_id: current_variant.clone(),
                    revision_token: current_token.clone(),
                    document: current_document.clone(),
                    revision: current_revision,
                }
            } else if row.kind == "unavailable" {
                tickets.push(failed_ticket(
                    entry,
                    req,
                    file_name,
                    row.reason.unwrap_or("archive.unavailable").to_string(),
                ));
                continue;
            } else {
                let source = verified[index]
                    .as_ref()
                    .ok_or(ServiceError::Fault("source.unavailable"))?;
                match frozen_iter.next() {
                    Some(StrictFrozenRow::Matched(record)) => PreparedItem {
                        source: source.session.source.clone(),
                        binding: source.binding.clone(),
                        variant_id: row.variant_id.clone(),
                        revision_token: Some(record.revision_token.clone()),
                        document: record.document,
                        revision: record.revision,
                    },
                    Some(StrictFrozenRow::NoRecord) if row.kind == "noRecord" => PreparedItem {
                        source: source.session.source.clone(),
                        binding: source.binding.clone(),
                        variant_id: None,
                        revision_token: None,
                        document: EditDocument::baseline(),
                        revision: 0,
                    },
                    other => {
                        // C22 D3/R16：Stars 原可用行的确认身份在冻结时变化（含无档变有档）
                        // 必须整单重确认，不改成失败行也不补实时票。
                        if matches!(req.scope, ExportScope::Stars) {
                            return Err(ServiceError::Stale("manifest.stars_changed"));
                        }
                        let reason = match other {
                            Some(StrictFrozenRow::Unavailable(code)) => code,
                            _ => "variant.stale",
                        };
                        tickets.push(failed_ticket(entry, req, file_name, reason.to_string()));
                        continue;
                    }
                }
            };
            self.push_manifest_ticket(
                req,
                output,
                entry,
                file_name,
                prepared,
                &mut metadata,
                &mut tickets,
            )?;
        }
        let filtered = Self::reviewed_without_excluded(reviewed, excluded);
        Self::verify_reviewed_tickets(filtered.as_deref(), &mut tickets)?;
        let id = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let batch = ExportBatch {
            id,
            items: tickets
                .iter()
                .map(|ticket| BatchItem {
                    photo_id: ticket.photo_id.clone(),
                    row_id: ticket.row_id.clone(),
                    state: match &ticket.prepare_failure {
                        Some(reason) if ticket.preflight_skip => BatchItemState::Skipped {
                            reason: reason.clone(),
                        },
                        Some(reason) => BatchItemState::Failed {
                            reason: reason.clone(),
                            retryable: false,
                            attempt: 0,
                        },
                        None => BatchItemState::Pending,
                    },
                })
                .collect(),
            done: false,
            stopped: false,
            format: req.format,
            size: req.size,
        };
        // `state → batch → manifest` 的短锁序：锁内只比较与安装，不做 I/O。
        let state = lock(&self.state)?;
        if state
            .workspace
            .as_ref()
            .is_none_or(|g| g.id != req.workspace_id)
            || state.activation_id != req.activation_id
            || state
                .ledger
                .as_ref()
                .is_none_or(|ledger| ledger.is_frozen() || ledger.revision() != req.base_revision)
        {
            return Err(ServiceError::Stale("manifest.context"));
        }
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Ok(BatchStart::Busy);
        }
        let mut manifest_state = lock(&self.manifest)?;
        if manifest_state
            .current
            .as_ref()
            .is_none_or(|m| m.manifest_id != wanted_id)
        {
            return Err(ServiceError::Stale("manifest.consumed"));
        }
        let mut active = ActiveBatch {
            id,
            queue_id: None,
            batch: batch.clone(),
            tickets,
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
            retry: None,
            retained_tickets: Vec::new(),
            migration_generation: None,
        };
        self.persist_new_export(&mut active)?;
        manifest_state.current = None;
        manifest_state.bindings.clear();
        drop(manifest_state);
        *slot = Some(active);
        drop(slot);
        drop(state);
        if let Ok(mut last) = self.last_batch.lock() {
            *last = None;
        }
        Ok(BatchStart::Accepted(batch))
    }

    /// V4-11：选片纯浏览与命名组图来源的清单接纳：核对工作区绑定代次或组修订后
    /// 按同一冻结与出票路径装批；不读取活动修图会话。
    #[allow(
        clippy::too_many_lines,
        reason = "新来源核对、行冻结与装批在同一处展开，便于审计与旧路径对照"
    )]
    fn export_begin_plan_manifest(
        &self,
        req: &BatchExportRequest,
        manifest: &crate::export_manifest::ExportManifest,
        stored_bindings: &[Option<SourceBinding>],
        output: Option<&Arc<crate::export_finish::FrozenOutput>>,
        reviewed: Option<&[crate::export_preflight::ExportReviewRow]>,
        excluded: &[String],
    ) -> Result<BatchStart, ServiceError> {
        if manifest.workspace_id != req.workspace_id
            || manifest.current_photo_id != req.current_photo_id
            || manifest.activation_id != req.activation_id
            || manifest.base_revision != req.base_revision
            || manifest.variant_id.as_deref() != req.variant_id.as_deref()
            || manifest.revision_token.as_deref() != req.base_revision_token.as_deref()
        {
            return Err(ServiceError::Stale("manifest.header"));
        }
        let (entries, photo_set): (Vec<WorkspaceEntry>, Option<crate::archive::PhotoSetRecord>) =
            match (&req.scope, manifest.source) {
                (
                    ExportScope::Culling {
                        ordered_ids,
                        binding_generation,
                    },
                    "culling",
                ) => {
                    if manifest.binding_generation != Some(*binding_generation)
                        || *ordered_ids != manifest.photo_ids()
                    {
                        return Err(ServiceError::Stale("manifest.scope"));
                    }
                    let state = lock(&self.state)?;
                    let group = state
                        .workspace
                        .clone()
                        .ok_or(ServiceError::Fault("workspace.none"))?;
                    if group.id != manifest.workspace_id
                        || group.binding_generation != *binding_generation
                    {
                        return Err(ServiceError::Stale("manifest.binding"));
                    }
                    let entries = manifest
                        .photo_ids()
                        .iter()
                        .map(|id| {
                            group
                                .find(id)
                                .cloned()
                                .ok_or(ServiceError::Stale("workspace.photo"))
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    (entries, None)
                }
                (ExportScope::PhotoSet { set_id, revision }, "photoSet") => {
                    if manifest.photo_set_id.as_deref() != Some(set_id.as_str())
                        || manifest.photo_set_revision != Some(*revision)
                    {
                        return Err(ServiceError::Stale("manifest.scope"));
                    }
                    let archive = self
                        .archive_handle()
                        .ok_or(ServiceError::Fault("archive.detached"))?;
                    let set = archive
                        .load_photo_set(set_id)
                        .map_err(|_| ServiceError::Fault("export.photo_set"))?
                        .filter(|set| set.revision == *revision)
                        .ok_or(ServiceError::Stale("export.photo_set"))?;
                    let entries: Vec<WorkspaceEntry> = set
                        .members
                        .iter()
                        .map(crate::export_manifest::photo_set_entry)
                        .collect();
                    if entries
                        .iter()
                        .map(|e| e.photo_id.clone())
                        .collect::<Vec<_>>()
                        != manifest.photo_ids()
                    {
                        return Err(ServiceError::Stale("export.photo_set"));
                    }
                    (entries, Some(set))
                }
                _ => return Err(ServiceError::Stale("manifest.scope")),
            };
        let wanted_id = manifest.manifest_id;
        let still_live = || {
            lock(&self.manifest).is_ok_and(|state| {
                state
                    .current
                    .as_ref()
                    .is_some_and(|m| m.manifest_id == wanted_id)
            })
        };
        let max_bytes = self.budget.config().max_source_bytes;
        let mut verified: Vec<Option<PreparedSource>> = Vec::with_capacity(entries.len());
        let mut source_failures: Vec<Option<String>> = vec![None; entries.len()];
        for (index, entry) in entries.iter().enumerate() {
            if excluded.contains(&entry.photo_id) {
                verified.push(None);
                continue;
            }
            if manifest
                .row(&entry.photo_id)
                .is_some_and(|row| row.kind == "unavailable")
            {
                let reason = manifest
                    .row(&entry.photo_id)
                    .and_then(|row| row.reason)
                    .unwrap_or("archive.unavailable");
                source_failures[index] = Some(reason.to_string());
                verified.push(None);
                continue;
            }
            let (canonical, sha) = match digest_bounded(&entry.path, max_bytes, &still_live) {
                Ok(pair) => pair,
                Err(error) => {
                    source_failures[index] = Some(error.stable_code());
                    verified.push(None);
                    continue;
                }
            };
            let stored = stored_bindings
                .get(index)
                .and_then(Option::as_ref)
                .ok_or(ServiceError::Stale("manifest.bindings"))?;
            if stored.canonical_path != canonical || stored.sha256 != sha {
                source_failures[index] = Some("source.changed".to_string());
                verified.push(None);
                continue;
            }
            if let Ok(prepared) = self.prepare_source(&entry.path) {
                verified.push(Some(prepared));
            } else {
                source_failures[index] = Some("source.unavailable".to_string());
                verified.push(None);
            }
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut requests = Vec::new();
        if photo_set.is_none() {
            for (index, entry) in entries.iter().enumerate() {
                if excluded.contains(&entry.photo_id)
                    || source_failures[index].is_some()
                    || manifest
                        .row(&entry.photo_id)
                        .is_some_and(|row| row.kind == "unavailable")
                {
                    continue;
                }
                let row = manifest
                    .row(&entry.photo_id)
                    .ok_or(ServiceError::Stale("manifest.row"))?;
                let prepared = verified[index]
                    .as_ref()
                    .ok_or(ServiceError::Fault("source.unavailable"))?;
                requests.push(StrictRequest {
                    binding: prepared.binding.clone(),
                    variant_id: row.variant_id.clone().unwrap_or_default(),
                    revision_token: row.revision_token.clone().unwrap_or_default(),
                    kind: prepared.info.source_kind,
                    extent: prepared.info.effective_size,
                });
            }
        }
        let frozen = if requests.is_empty() {
            Vec::new()
        } else {
            archive.strict_frozen_rows(&requests, MAX_TICKET_METADATA_BYTES)?
        };
        #[cfg(test)]
        self.probe_wait(ExportProbePoint::ManifestFrozenBeforeInstall);
        let mut frozen_iter = frozen.into_iter();
        let names = allocate_named(&entries, req.format.extension(), req.naming.as_ref());
        let mut metadata = 0usize;
        let mut tickets = Vec::with_capacity(entries.len());
        for (index, (entry, file_name)) in entries.iter().zip(names).enumerate() {
            if excluded.contains(&entry.photo_id) {
                continue;
            }
            if let Some(reason) = &source_failures[index] {
                tickets.push(failed_ticket(entry, req, file_name, reason.clone()));
                continue;
            }
            let row = manifest
                .row(&entry.photo_id)
                .ok_or(ServiceError::Stale("manifest.row"))?;
            if row.kind == "unavailable" {
                tickets.push(failed_ticket(
                    entry,
                    req,
                    file_name,
                    row.reason.unwrap_or("archive.unavailable").to_string(),
                ));
                continue;
            }
            let prepared = if let Some(set) = &photo_set {
                let (session, document, revision, binding, revision_token) = self
                    .export_set_row(set, &entry.photo_id)
                    .map_err(|_| ServiceError::Stale("export.review_changed"))?;
                if row.revision != revision || row.revision_token != revision_token {
                    return Err(ServiceError::Stale("export.review_changed"));
                }
                PreparedItem {
                    source: session.source().clone(),
                    binding,
                    variant_id: row.variant_id.clone(),
                    revision_token,
                    document,
                    revision,
                }
            } else {
                let source = verified[index]
                    .as_ref()
                    .ok_or(ServiceError::Fault("source.unavailable"))?;
                match frozen_iter.next() {
                    Some(StrictFrozenRow::Matched(record)) => PreparedItem {
                        source: source.session.source.clone(),
                        binding: source.binding.clone(),
                        variant_id: row.variant_id.clone(),
                        revision_token: Some(record.revision_token.clone()),
                        document: record.document,
                        revision: record.revision,
                    },
                    Some(StrictFrozenRow::NoRecord) if row.kind == "noRecord" => PreparedItem {
                        source: source.session.source.clone(),
                        binding: source.binding.clone(),
                        variant_id: None,
                        revision_token: None,
                        document: EditDocument::baseline(),
                        revision: 0,
                    },
                    other => {
                        let reason = match other {
                            Some(StrictFrozenRow::Unavailable(code)) => code,
                            _ => "variant.stale",
                        };
                        tickets.push(failed_ticket(entry, req, file_name, reason.to_string()));
                        continue;
                    }
                }
            };
            self.push_manifest_ticket(
                req,
                output,
                entry,
                file_name,
                prepared,
                &mut metadata,
                &mut tickets,
            )?;
        }
        let filtered = Self::reviewed_without_excluded(reviewed, excluded);
        Self::verify_reviewed_tickets(filtered.as_deref(), &mut tickets)?;
        let id = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let batch = ExportBatch {
            id,
            items: tickets
                .iter()
                .map(|ticket| BatchItem {
                    photo_id: ticket.photo_id.clone(),
                    row_id: ticket.row_id.clone(),
                    state: match &ticket.prepare_failure {
                        Some(reason) if ticket.preflight_skip => BatchItemState::Skipped {
                            reason: reason.clone(),
                        },
                        Some(reason) => BatchItemState::Failed {
                            reason: reason.clone(),
                            retryable: false,
                            attempt: 0,
                        },
                        None => BatchItemState::Pending,
                    },
                })
                .collect(),
            done: false,
            stopped: false,
            format: req.format,
            size: req.size,
        };
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Ok(BatchStart::Busy);
        }
        let mut manifest_state = lock(&self.manifest)?;
        if manifest_state
            .current
            .as_ref()
            .is_none_or(|m| m.manifest_id != wanted_id)
        {
            return Err(ServiceError::Stale("manifest.consumed"));
        }
        let mut active = ActiveBatch {
            id,
            queue_id: None,
            batch: batch.clone(),
            tickets,
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
            retry: None,
            retained_tickets: Vec::new(),
            migration_generation: None,
        };
        self.persist_new_export(&mut active)?;
        manifest_state.current = None;
        manifest_state.bindings.clear();
        drop(manifest_state);
        *slot = Some(active);
        drop(slot);
        if let Ok(mut last) = self.last_batch.lock() {
            *last = None;
        }
        Ok(BatchStart::Accepted(batch))
    }

    /// V4-11：把一行已解析的清单项冻结为可派工票；缺依赖或规格不满足时只记该行失败。
    #[allow(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "行级冻结沿用原票构造的全部上下文与依赖解析顺序"
    )]
    fn push_manifest_ticket(
        &self,
        req: &BatchExportRequest,
        output: Option<&Arc<crate::export_finish::FrozenOutput>>,
        entry: &WorkspaceEntry,
        file_name: String,
        prepared: PreparedItem,
        metadata: &mut usize,
        tickets: &mut Vec<ExportTicket>,
    ) -> Result<(), ServiceError> {
        let snapshot = match Self::snapshot_for(&prepared) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        if snapshot.hdr.is_some() {
            tickets.push(failed_ticket(
                entry,
                req,
                file_name,
                "export.hdr.single_only".into(),
            ));
            return Ok(());
        }
        let snapshot = self.capture_external(&snapshot);
        let inputs = match self.prepare_external(&snapshot.external_refs) {
            Ok(inputs) => inputs,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        *metadata = metadata
            .saturating_add(snapshot_json_len(&snapshot))
            .saturating_add(warp_metadata_len(prepared.document.warp.as_ref()));
        if *metadata > MAX_TICKET_METADATA_BYTES {
            return Err(ServiceError::Budget("batch_metadata"));
        }
        let local_lut = match self.prepare_local_lut(&snapshot) {
            Ok(lut) => lut,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        let (target, dimensions) = match req
            .size
            .resolve(&snapshot, &prepared.source, req.format)
            .and_then(|(target, dimensions)| {
                if let Some(output) = output {
                    output.validate_extent(dimensions)?;
                }
                Ok((target, dimensions))
            }) {
            Ok(resolved) => resolved,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        let person = match crate::person::resolve_person_attachment(self, &snapshot) {
            Ok(person) => person,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        let skin = match crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            prepared.document.skin.as_ref(),
            person.as_ref(),
        ) {
            Ok(skin) => skin,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        let warp = match crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            prepared.document.warp.as_ref(),
            person.as_ref(),
        ) {
            Ok(warp) => warp,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        let makeup = match crate::makeup::resolve_makeup_attachment(
            self,
            &snapshot,
            prepared.document.makeup.as_ref(),
            person.as_ref(),
        ) {
            Ok(makeup) => makeup,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        let auto = match crate::auto_mask::resolve_auto_attachments(self, &snapshot) {
            Ok(auto) => auto,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        // C19：接纳点核对并冻结合成附件；缺必需依赖的项按具体原因失败，不派工。
        let auto_bindings = auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        let composition = match self.resolve_composition_binding(
            &snapshot,
            auto_bindings,
            prepared.source.effective_size,
        ) {
            Ok(composition) => composition,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        // C21：接纳点核对并冻结确认深度附件；坏档按具体原因失败，不派工。
        let lens = match self.resolve_lens_attachment(&snapshot) {
            Ok(lens) => lens,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        // V3-22/FIX10：图层树随票冻结；缺件或坏对象按行受阻，其余行照常出片。
        let layer_tree =
            match self.resolve_export_layer_tree(&snapshot, prepared.source.effective_size) {
                Ok(tree) => tree,
                Err(error) => {
                    tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                    return Ok(());
                }
            };
        // V3-21：自动景深 v2 深度随票冻结；坏档 fail closed，不派工。
        let photo_blur_depth = match self.resolve_photo_blur_depth(&snapshot) {
            Ok(depth) => depth,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        // V3-11：固定范围对象随确切方案解析；坏对象 fail closed，与执行端同身份。
        let ranges = match crate::manual_mask_range::resolve_range_bindings(
            self,
            &snapshot,
            prepared.source.effective_size,
        ) {
            Ok(ranges) => ranges,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
                return Ok(());
            }
        };
        if let Err(error) = self.resolve_generative_binding(&snapshot) {
            tickets.push(failed_ticket(entry, req, file_name, error.stable_code()));
            return Ok(());
        }
        let plan = match crate::person::compile_plan_with_deps(
            &snapshot,
            target,
            &inputs,
            Some(local_lut.as_slice()),
            person.as_ref(),
            skin.as_ref().map(|attachment| &attachment.binding),
            warp.as_ref().map(|attachment| &attachment.binding),
            makeup.as_ref().map(|attachment| &attachment.binding),
            auto.as_ref(),
            composition.as_ref().map(|attachment| &attachment.binding),
            lens.as_ref().map(|attachment| &attachment.ops),
            &ranges,
            Some(&prepared.document),
        ) {
            Ok(plan) => plan,
            Err(error) => {
                tickets.push(failed_ticket(entry, req, file_name, error.to_string()));
                return Ok(());
            }
        };
        let target_path = req.target_dir.join(&file_name);
        tickets.push(ExportTicket {
            photo_id: entry.photo_id.clone(),
            row_id: None,
            path: entry.path.clone(),
            source: crate::SourceRef {
                input_profile: prepared.document.input_profile,
                // V3-19：保留 prepared.source 的 HDR 探测结论，供组图逐行受阻判定。
                ..prepared.source
            },
            binding: prepared.binding,
            variant_id: prepared.variant_id,
            revision_token: prepared.revision_token,
            snapshot,
            frozen_document: Some(prepared.document.clone()),
            inputs,
            local_lut,
            person,
            skin,
            warp_slot: warp.as_ref().and(prepared.document.warp.clone()),
            warp,
            makeup,
            composition,
            auto,
            lens,
            photo_blur_depth,
            layer_tree,
            makeup_slot: prepared.document.makeup,
            format: req.format,
            size: req.size,
            plan_id: plan.plan_id,
            file_name,
            target: target_path,
            preflight_skip: false,
            prepare_failure: None,
            privacy: req.privacy.clone().unwrap_or_default(),
            output: output.cloned(),
            dimensions: Some(dimensions),
            journal_key: None,
            migration_guard: None,
        });
        Ok(())
    }

    fn reviewed_without_excluded(
        reviewed: Option<&[crate::export_preflight::ExportReviewRow]>,
        excluded: &[String],
    ) -> Option<Vec<crate::export_preflight::ExportReviewRow>> {
        reviewed.map(|rows| {
            rows.iter()
                .filter(|row| !excluded.contains(&row.photo_id))
                .cloned()
                .collect()
        })
    }

    fn verify_reviewed_tickets(
        reviewed: Option<&[crate::export_preflight::ExportReviewRow]>,
        tickets: &mut [ExportTicket],
    ) -> Result<(), ServiceError> {
        let Some(reviewed) = reviewed else {
            return Ok(());
        };
        if reviewed.len() != tickets.len() {
            return Err(ServiceError::Stale("export.review"));
        }
        let mut valid = 0;
        for (row, ticket) in reviewed.iter().zip(tickets) {
            if row.photo_id != ticket.photo_id {
                return Err(ServiceError::Stale("export.review"));
            }
            if let Some(reason) = &row.reason {
                ticket.prepare_failure = Some(reason.clone());
                ticket.preflight_skip = true;
                continue;
            }
            if ticket.prepare_failure.is_some()
                || row.dimensions != ticket.dimensions
                || ticket.target.file_name().and_then(std::ffi::OsStr::to_str)
                    != Some(&row.file_name)
                || ticket.target.symlink_metadata().is_ok()
            {
                return Err(ServiceError::Stale("export.review_changed"));
            }
            valid += 1;
        }
        if valid == 0 {
            return Err(ServiceError::Fault("export.empty"));
        }
        Ok(())
    }

    /// 只读准备一个非当前项：探源 → 精确匹配冻结行 → 迁读。
    /// `Ok(None)` 表示存档读不明；`Err(code)` 表示该项有明确失败原因。
    fn prepare_noncurrent(
        &self,
        entry: &WorkspaceEntry,
        frozen: &FrozenArchive,
        variant_id: Option<&str>,
        revision_token: Option<&str>,
    ) -> Result<PreparedItem, &'static str> {
        let prepared = self
            .prepare_source(&entry.path)
            .map_err(|_| "source.unavailable")?;
        let kind = prepared.session.source.source_kind();
        let extent = prepared.session.source.effective_size;
        let binding = SourceBinding::new(
            prepared.binding.canonical_path.clone(),
            prepared.session.source.identity.as_hex(),
        );
        let (document, revision, token) = match crate::archive::Archive::lookup_frozen_variant(
            frozen, &binding, variant_id, kind, extent,
        ) {
            Lookup::Matched(record) => (record.document, record.revision, record.revision_token),
            Lookup::Clean => (EditDocument::baseline(), 0, String::new()),
            Lookup::SourceChanged { .. } => return Err("source.changed"),
            Lookup::Incompatible(_) => return Err("archive.incompatible"),
        };
        if revision_token.is_some_and(|expected| expected != token) {
            return Err("variant.stale");
        }
        Ok(PreparedItem {
            source: prepared.session.source.clone(),
            binding,
            variant_id: variant_id.map(str::to_string),
            revision_token: Some(token),
            document,
            revision,
        })
    }

    fn snapshot_for(prepared: &PreparedItem) -> Result<ImagingSnapshot, ServiceError> {
        snapshot_for_document(&prepared.source, &prepared.document, prepared.revision)
    }
}

/// 桌面接纳端与 CLI 共用的快照解释入口。
///
/// # Errors
///
/// 参数校验失败时返回文档错误。
pub(crate) fn snapshot_for_document(
    source: &crate::SourceRef,
    document: &lumicraft_core::EditDocument,
    revision: u64,
) -> Result<ImagingSnapshot, ServiceError> {
    let mut snapshot = lumicraft_io::snapshot_with_document(source, document, revision);
    snapshot.validate_params()?;
    crate::stamp_blur_interpretation(&mut snapshot);
    Ok(snapshot)
}
