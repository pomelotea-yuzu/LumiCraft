// 源码模块边界整理 · 服务批：批导原票重取与收尾。
use super::{
    ActiveBatch, Arc, AtomicBool, BatchItemState, EditorService, ExportBatch, ExportTicket,
    PathBuf, RetiredBatch, RetiredTicket, ServiceError, lock,
};

impl EditorService {
    /// 正式重试入口：终态恢复后由这里启动唯一工作者，失败不遗留 `Pending`。
    ///
    /// # Errors
    ///
    /// 批次或照片不存在、不可重试、目标目录非法、原片变化或启动工作失败。
    pub fn export_retry_with_worker(
        self: &Arc<Self>,
        id: u64,
        photo_id: &str,
        target_dir: Option<&PathBuf>,
        expected_attempt: Option<u64>,
    ) -> Result<(), ServiceError> {
        let terminal = lock(&self.retired_batch)?
            .as_ref()
            .is_some_and(|retired| retired.batch.id == id);
        self.export_retry(id, photo_id, target_dir, expected_attempt)?;
        if terminal && let Err(error) = self.export_start(id) {
            // 启动失败：把刚恢复的票退回可诊断的失败终态，批位与临时占用都归还。
            if let Ok(mut slot) = lock(&self.batch)
                && let Some(active) = slot.take()
            {
                let mut batch = active.batch;
                batch.done = true;
                if let Some(item) = batch
                    .items
                    .iter_mut()
                    .find(|item| item.identity() == photo_id)
                {
                    item.state = BatchItemState::Failed {
                        reason: error.stable_code(),
                        retryable: true,
                        attempt: active.attempts.get(photo_id).copied().unwrap_or(0),
                    };
                }
                if let Ok(mut retired) = lock(&self.retired_batch) {
                    let mut rollback_tickets: Vec<RetiredTicket> = active
                        .tickets
                        .iter()
                        .map(|ticket| RetiredTicket {
                            photo_id: ticket.photo_id.clone(),
                            row_id: ticket.row_id.clone(),
                            path: ticket.path.clone(),
                            source: ticket.source.clone(),
                            binding: ticket.binding.clone(),
                            variant_id: ticket.variant_id.clone(),
                            revision_token: ticket.revision_token.clone(),
                            snapshot: ticket.snapshot.clone(),
                            frozen_document: ticket.frozen_document.clone(),
                            skin: ticket.skin.clone(),
                            skin_slot: None,
                            warp_slot: ticket.warp_slot.clone(),
                            makeup_slot: ticket.makeup_slot.clone(),
                            format: ticket.format,
                            size: ticket.size,
                            plan_id: ticket.plan_id.clone(),
                            lens_policy: ticket.lens.as_ref().map(|lens| lens.policy.clone()),
                            file_name: ticket.file_name.clone(),
                            target: ticket.target.clone(),
                            attempt: active.attempts.get(&ticket.photo_id).copied().unwrap_or(0),
                            privacy: ticket.privacy.clone(),
                            output: ticket.output.clone(),
                            dimensions: ticket.dimensions,
                            journal_key: ticket.journal_key.clone(),
                        })
                        .collect();
                    // UI03 R07/R08：启动失败也保留同批其他有效原票，不因回滚丢失。
                    for retained in active.retained_tickets.iter().cloned() {
                        if !rollback_tickets
                            .iter()
                            .any(|t| t.identity() == retained.identity())
                        {
                            rollback_tickets.push(retained);
                        }
                    }
                    *retired = Some(RetiredBatch {
                        queue_id: active.queue_id.clone(),
                        batch,
                        tickets: rollback_tickets,
                        migration_generation: active.migration_generation,
                    });
                }
            }
            return Err(error);
        }
        Ok(())
    }

    /// 只重试原批中指定、仍有冻结票且可恢复的失败项；可换目录，规格不变。
    ///
    /// # Errors
    ///
    /// 批次或照片不存在、状态不可重试、目标目录非法、原片已变化。
    #[allow(
        clippy::too_many_lines,
        reason = "重试入口按当前批与退役批共用迁移判断与核验"
    )]
    pub fn export_retry(
        &self,
        id: u64,
        photo_id: &str,
        target_dir: Option<&PathBuf>,
        expected_attempt: Option<u64>,
    ) -> Result<(), ServiceError> {
        // C22 D4/R18：退出先赢则不再接纳新重试（原票在办重试按身份另行纳入等待/停止）。
        self.require_exit_admission()?;
        // 原批可能已终态：终态只留轻量原票，按另一条两段核验路径恢复。
        {
            let slot = lock(&self.batch)?;
            if slot.as_ref().is_none_or(|a| a.id != id) {
                drop(slot);
                return self.retry_retired(id, photo_id, target_dir, expected_attempt);
            }
        }
        let (path, source, attempt, queue_id, migration_generation, ticket_target, ticket_file) = {
            let slot = lock(&self.batch)?;
            let active = slot
                .as_ref()
                .filter(|a| a.id == id)
                .ok_or(ServiceError::Stale("batch"))?;
            let item = active
                .batch
                .items
                .iter()
                .find(|i| i.identity() == photo_id)
                .ok_or(ServiceError::Fault("batch.photo"))?;
            let BatchItemState::Failed {
                retryable, attempt, ..
            } = &item.state
            else {
                return Err(ServiceError::Fault("batch.not_retryable"));
            };
            // UI03 R06：调用者给的失败尝试必须与初读到的失败尝试一致。
            if !retryable || expected_attempt.is_some_and(|expected| expected != *attempt) {
                return Err(ServiceError::Fault("batch.not_retryable"));
            }
            let ticket = active
                .tickets
                .iter()
                .find(|t| t.identity() == photo_id && t.prepare_failure.is_none())
                .ok_or(ServiceError::Fault("batch.no_ticket"))?;
            crate::lens::check_frozen_backend(ticket.lens.as_ref())?;
            (
                ticket.path.clone(),
                ticket.source.clone(),
                *attempt,
                active.queue_id.clone(),
                active.migration_generation,
                ticket.target.clone(),
                ticket.file_name.clone(),
            )
        };
        // V4-02：照片重试共用迁移判断；暂停、代次变化或未授权时停住，不写旧目标。
        if let Some(queue_id) = &queue_id {
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            match crate::backup::bundle::migration::access(&archive, "photo", queue_id)? {
                crate::backup::bundle::migration::MigrationAccess::Paused(reason) => {
                    return Err(ServiceError::Fault(reason));
                }
                crate::backup::bundle::migration::MigrationAccess::Ordinary => {
                    if migration_generation.is_some() {
                        return Err(ServiceError::Fault("migration.missing"));
                    }
                }
                crate::backup::bundle::migration::MigrationAccess::Authorized(batch) => {
                    let Some(expected) = migration_generation else {
                        return Err(ServiceError::Fault("migration.generation"));
                    };
                    if batch.generation != expected {
                        return Err(ServiceError::Fault("migration.generation"));
                    }
                    let Some(row) =
                        crate::backup::bundle::migration::row_authorized(&batch, photo_id)
                    else {
                        return Err(ServiceError::Fault("migration.row_unauthorized"));
                    };
                    let planned_target = row.planned_target.clone().unwrap_or_default();
                    let final_target = target_dir
                        .map_or_else(|| ticket_target.clone(), |dir| dir.join(&ticket_file));
                    if planned_target.is_empty() || final_target.to_string_lossy() != planned_target
                    {
                        return Err(ServiceError::Fault("migration.row_unauthorized"));
                    }
                }
            }
        }
        // C31/T07：在办重试的锁外重验走单一句柄限读接缝（仅核验，租约随函数结束归还）。
        // 失败不改回执、不清冻结值，也不碰停止标记。
        let (_verified, _verify_lease) = self.reopen_verified(&path, source.identity)?;
        if let Some(dir) = target_dir
            && !dir.is_dir()
        {
            return Err(ServiceError::Fault("target_directory"));
        }
        let mut slot = lock(&self.batch)?;
        let active = slot
            .as_mut()
            .filter(|a| a.id == id)
            .ok_or(ServiceError::Stale("batch"))?;
        let item = active
            .batch
            .items
            .iter_mut()
            .find(|i| i.identity() == photo_id)
            .ok_or(ServiceError::Fault("batch.photo"))?;
        let BatchItemState::Failed {
            retryable,
            attempt: current,
            ..
        } = &item.state
        else {
            return Err(ServiceError::Fault("batch.not_retryable"));
        };
        if !retryable
            || *current != attempt
            || expected_attempt.is_some_and(|expected| expected != *current)
            || active.retry.is_some()
        {
            // 在办重试槽已被占用／尝试失配：拒绝且不改行。
            return Err(ServiceError::Fault("batch.not_retryable"));
        }
        if let Some(ticket) = active.tickets.iter_mut().find(|t| t.identity() == photo_id)
            && let Some(dir) = target_dir
        {
            ticket.target = dir.join(&ticket.file_name);
        }
        item.state = BatchItemState::Pending;
        active.retry = Some(photo_id.to_string());
        active.batch.done = false;
        // 停止先提交就不被在办重试撤销：stop 与 stopped 都原样保留。
        Ok(())
    }

    /// 从已终态批次中重试指定失败项：恢复票与状态到唯一工作位。
    #[allow(clippy::too_many_lines)]
    fn retry_retired(
        &self,
        id: u64,
        photo_id: &str,
        target_dir: Option<&PathBuf>,
        expected_attempt: Option<u64>,
    ) -> Result<(), ServiceError> {
        let original = {
            let retired = lock(&self.retired_batch)?;
            let retained = retired
                .as_ref()
                .filter(|r| r.batch.id == id)
                .ok_or(ServiceError::Stale("batch"))?;
            let item = retained
                .batch
                .items
                .iter()
                .find(|i| i.identity() == photo_id)
                .ok_or(ServiceError::Fault("batch.photo"))?;
            let BatchItemState::Failed {
                retryable, attempt, ..
            } = &item.state
            else {
                return Err(ServiceError::Fault("batch.not_retryable"));
            };
            if !retryable || expected_attempt.is_some_and(|expected| expected != *attempt) {
                return Err(ServiceError::Fault("batch.not_retryable"));
            }
            let ticket = retained
                .tickets
                .iter()
                .find(|t| t.identity() == photo_id)
                .ok_or(ServiceError::Fault("batch.no_ticket"))?
                .clone();
            (
                ticket,
                *attempt,
                retained.queue_id.clone(),
                retained.migration_generation,
            )
        };
        // V4-02：终态重试同样共用迁移判断；暂停或未授权时停住，不写旧目标。
        if let Some(queue_id) = &original.2 {
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            match crate::backup::bundle::migration::access(&archive, "photo", queue_id)? {
                crate::backup::bundle::migration::MigrationAccess::Paused(reason) => {
                    return Err(ServiceError::Fault(reason));
                }
                crate::backup::bundle::migration::MigrationAccess::Ordinary => {
                    if original.3.is_some() {
                        return Err(ServiceError::Fault("migration.missing"));
                    }
                }
                crate::backup::bundle::migration::MigrationAccess::Authorized(batch) => {
                    let Some(expected) = original.3 else {
                        return Err(ServiceError::Fault("migration.generation"));
                    };
                    if batch.generation != expected {
                        return Err(ServiceError::Fault("migration.generation"));
                    }
                    let Some(row) =
                        crate::backup::bundle::migration::row_authorized(&batch, photo_id)
                    else {
                        return Err(ServiceError::Fault("migration.row_unauthorized"));
                    };
                    let planned_target = row.planned_target.clone().unwrap_or_default();
                    let final_target = target_dir.map_or_else(
                        || original.0.target.clone(),
                        |dir| dir.join(&original.0.file_name),
                    );
                    if planned_target.is_empty() || final_target.to_string_lossy() != planned_target
                    {
                        return Err(ServiceError::Fault("migration.row_unauthorized"));
                    }
                }
            }
        }
        if let Some(policy) = &original.0.lens_policy {
            policy.check()?;
        }
        // C31/T07：终态重试的锁外重验走单一句柄限读接缝（仅核验，租约随函数结束归还）。
        // 再按原引用核对候选并重新租额度；任一步失败都不改回执。
        let (_verified, _verify_lease) =
            self.reopen_verified(&original.0.path, original.0.source.identity)?;
        let inputs = self.prepare_external(&original.0.snapshot.external_refs)?;
        // C30 D5：改变原回执或派工前，用重取的等价绑定重建同身份计划并核对。
        // 内容不等价 ⇒ 计划身份改变 ⇒ 保留原回执与可重试资格，不发布替代成片。
        let (retry_target, _) =
            original
                .0
                .size
                .resolve(&original.0.snapshot, &original.0.source, original.0.format)?;
        // 终态票不持有租约：按原快照引用重新准备，再用原计划身份核验等价输入。
        let retry_lut = self.prepare_local_lut(&original.0.snapshot)?;
        let retry_person = crate::person::resolve_person_attachment(self, &original.0.snapshot)?;
        let retry_skin = if original.0.skin.is_some() {
            crate::skin::resolve_skin_attachment(
                self,
                &original.0.snapshot,
                original.0.skin_slot.as_ref(),
                retry_person.as_ref(),
            )?
        } else {
            None
        };
        let retry_warp = crate::warp::resolve_warp_attachment(
            self,
            &original.0.snapshot,
            original.0.warp_slot.as_ref(),
            retry_person.as_ref(),
        )?;
        let retry_makeup = if original.0.makeup_slot.is_some() {
            crate::makeup::resolve_makeup_attachment(
                self,
                &original.0.snapshot,
                original.0.makeup_slot.as_ref(),
                retry_person.as_ref(),
            )?
        } else {
            None
        };
        let retry_auto = crate::auto_mask::resolve_auto_attachments(self, &original.0.snapshot)?;
        // C19：终态重试只从原票约束重取经核验等价的合成素材，重编后核对原计划。
        let retry_auto_bindings = retry_auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        let retry_composition = self.resolve_composition_binding(
            &original.0.snapshot,
            retry_auto_bindings,
            original.0.source.effective_size,
        )?;
        // V4-18/14：原票重试沿用冻结快照的图层树绑定，绝不置空丢失层序与蒙版。
        let retry_layer_tree =
            self.resolve_export_layer_tree(&original.0.snapshot, original.0.source.effective_size)?;
        // C21：终态重试从原票快照重取确认深度；缺件/不等价在此拒绝，不读活态方案。
        let retry_lens = self.resolve_lens_attachment(&original.0.snapshot)?;
        // V3-21：自动景深 v2 深度从原票快照重取；缺件/不等价在此拒绝。
        let retry_photo_blur_depth = self.resolve_photo_blur_depth(&original.0.snapshot)?;
        // V3-11：固定范围对象随冻结票解析；坏对象 fail closed，与接纳端同身份。
        let retry_ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &original.0.snapshot,
            original.0.source.effective_size,
        )?;
        let retry_plan = crate::person::compile_plan_with_deps(
            &original.0.snapshot,
            retry_target,
            &inputs,
            Some(retry_lut.as_slice()),
            retry_person.as_ref(),
            retry_skin.as_ref().map(|attachment| &attachment.binding),
            retry_warp.as_ref().map(|attachment| &attachment.binding),
            retry_makeup.as_ref().map(|attachment| &attachment.binding),
            retry_auto.as_ref(),
            retry_composition.as_ref().map(|a| &a.binding),
            retry_lens.as_ref().map(|a| &a.ops),
            &retry_ranges,
            original.0.frozen_document.as_ref(),
        )?;
        if retry_plan.plan_id != original.0.plan_id {
            return Err(ServiceError::Stale("plan"));
        }
        if let Some(dir) = target_dir
            && !dir.is_dir()
        {
            return Err(ServiceError::Fault("target_directory"));
        }
        let mut retired = lock(&self.retired_batch)?;
        let retained = retired
            .as_ref()
            .filter(|r| r.batch.id == id)
            .ok_or(ServiceError::Stale("batch"))?;
        let item = retained
            .batch
            .items
            .iter()
            .find(|i| i.identity() == photo_id)
            .ok_or(ServiceError::Fault("batch.photo"))?;
        let BatchItemState::Failed {
            retryable,
            attempt: current,
            ..
        } = &item.state
        else {
            return Err(ServiceError::Fault("batch.not_retryable"));
        };
        if !retryable
            || *current != original.1
            || expected_attempt.is_some_and(|expected| expected != *current)
        {
            return Err(ServiceError::Fault("batch.not_retryable"));
        }
        let mut batch = retained.batch.clone();
        // UI03 R07：保留整批权威行与同行其他仍有效的原票，只让所点行改目录和尝试。
        let retained_tickets: Vec<RetiredTicket> = retained
            .tickets
            .iter()
            .filter(|t| t.identity() != photo_id)
            .cloned()
            .collect();
        let (constraint, attempt, _queue_id, migration_generation) = original;
        let target = match target_dir {
            Some(dir) => dir.join(&constraint.file_name),
            None => constraint.target,
        };
        let ticket = ExportTicket {
            photo_id: constraint.photo_id,
            row_id: constraint.row_id,
            path: constraint.path,
            source: constraint.source,
            binding: constraint.binding,
            variant_id: constraint.variant_id,
            revision_token: constraint.revision_token,
            snapshot: constraint.snapshot,
            frozen_document: constraint.frozen_document.clone(),
            inputs,
            local_lut: retry_lut,
            person: retry_person,
            skin: retry_skin,
            warp: retry_warp,
            makeup: retry_makeup,
            auto: retry_auto,
            composition: retry_composition,
            lens: retry_lens,
            photo_blur_depth: retry_photo_blur_depth,
            layer_tree: retry_layer_tree,
            warp_slot: constraint.warp_slot,
            makeup_slot: constraint.makeup_slot,
            format: constraint.format,
            size: constraint.size,
            plan_id: constraint.plan_id,
            file_name: constraint.file_name,
            target,
            preflight_skip: false,
            prepare_failure: None,
            privacy: constraint.privacy.clone(),
            output: constraint.output,
            dimensions: constraint.dimensions,
            journal_key: constraint.journal_key,
            migration_guard: None,
        };
        // 不再 retain：整批行都留下，只把所点行恢复到 Pending。
        if let Some(item) = batch.items.iter_mut().find(|i| i.identity() == photo_id) {
            item.state = BatchItemState::Pending;
        }
        batch.done = false;
        batch.stopped = false;
        let mut slot = lock(&self.batch)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("batch"));
        }
        let mut attempts = std::collections::HashMap::new();
        attempts.insert(photo_id.to_owned(), attempt);
        *slot = Some(ActiveBatch {
            id,
            queue_id: retained.queue_id.clone(),
            batch,
            tickets: vec![ticket],
            stop: Arc::new(AtomicBool::new(false)),
            current_cancel: Arc::new(AtomicBool::new(false)),
            attempts,
            retry: None,
            retained_tickets,
            migration_generation,
        });
        *retired = None;
        Ok(())
    }

    /// 只给当前尝试号的结果落状态；旧尝试迟到时不覆盖新结果。
    pub(super) fn export_mark_attempt(
        &self,
        id: u64,
        photo_id: &str,
        attempt: u64,
        state: BatchItemState,
    ) {
        if let Ok(mut slot) = lock(&self.batch)
            && let Some(active) = slot.as_mut().filter(|a| a.id == id)
            && active.attempts.get(photo_id).copied() == Some(attempt)
            && let Some(item) = active
                .batch
                .items
                .iter_mut()
                .find(|i| i.identity() == photo_id)
        {
            item.state = state;
        }
    }

    /// 单项用完即归还独占的外部输入对象，不等整批终态。
    pub(super) fn release_ticket_inputs(&self, id: u64, photo_id: &str) {
        if let Ok(mut slot) = lock(&self.batch)
            && let Some(active) = slot.as_mut().filter(|a| a.id == id)
            && let Some(ticket) = active.tickets.iter_mut().find(|t| t.identity() == photo_id)
        {
            ticket.inputs.clear();
        }
    }

    pub(super) fn export_finish(&self, id: u64) -> Result<ExportBatch, ServiceError> {
        let mut slot = lock(&self.batch)?;
        if slot.as_ref().is_none_or(|a| a.id != id) {
            return Err(ServiceError::Stale("batch"));
        }
        let mut active = slot.take().ok_or(ServiceError::Stale("batch"))?;
        active.batch.done = true;
        let mut tickets: Vec<RetiredTicket> = active
            .tickets
            .iter()
            .filter(|ticket| ticket.prepare_failure.is_none() || ticket.preflight_skip)
            .map(|ticket| RetiredTicket {
                photo_id: ticket.photo_id.clone(),
                row_id: ticket.row_id.clone(),
                path: ticket.path.clone(),
                source: ticket.source.clone(),
                binding: ticket.binding.clone(),
                variant_id: ticket.variant_id.clone(),
                revision_token: ticket.revision_token.clone(),
                snapshot: ticket.snapshot.clone(),
                frozen_document: ticket.frozen_document.clone(),
                skin: ticket.skin.clone(),
                skin_slot: None,
                warp_slot: ticket.warp_slot.clone(),
                makeup_slot: ticket.makeup_slot.clone(),
                format: ticket.format,
                size: ticket.size,
                plan_id: ticket.plan_id.clone(),
                lens_policy: ticket.lens.as_ref().map(|lens| lens.policy.clone()),
                file_name: ticket.file_name.clone(),
                target: ticket.target.clone(),
                attempt: active.attempts.get(&ticket.photo_id).copied().unwrap_or(0),
                privacy: ticket.privacy.clone(),
                output: ticket.output.clone(),
                dimensions: ticket.dimensions,
                journal_key: ticket.journal_key.clone(),
            })
            .collect();
        // UI03 R07：退役重试只重派所点项；同批其他项的有效原票一并带回终态，
        // 其结果与重试资格都不被这次单点重试抹掉。
        for retained in active.retained_tickets.drain(..) {
            if !tickets.iter().any(|t| t.identity() == retained.identity()) {
                tickets.push(retained);
            }
        }
        // 票内资源随 ActiveBatch 一起释放；终态只留轻量原票约束。
        active.tickets.clear();
        if let Ok(mut retired) = lock(&self.retired_batch) {
            *retired = Some(RetiredBatch {
                queue_id: active.queue_id.clone(),
                batch: active.batch.clone(),
                tickets,
                migration_generation: active.migration_generation,
            });
        }
        if let Ok(mut last) = self.last_batch.lock() {
            *last = Some(active.batch.clone());
        }
        let result = active.batch;
        drop(slot);
        // V3-10：把每项终态写回持久队列；尽力而为，不改变出片结果。
        let migration_generation = active.migration_generation;
        self.export_queue_settle_active(&result, active.queue_id.as_deref(), migration_generation);
        if result.items.len() > 1 {
            self.reclaim_delivery_residency();
        }
        Ok(result)
    }

    /// 执行一张冻结票：重验源 → 计划核对 → 共享成像 → 共用编码发布器。
    pub(super) fn execute_ticket(
        &self,
        batch: u64,
        ticket: &ExportTicket,
        attempt: u64,
        cancel: &AtomicBool,
    ) -> Result<crate::ExportResult, ServiceError> {
        let guard = ticket.migration_guard.clone();
        let result = self.execute_frozen_traced(
            &crate::FrozenExport {
                snapshot: ticket.snapshot.clone(),
                inputs: ticket.inputs.clone(),
                local_lut: ticket.local_lut.clone(),
                person: ticket.person.clone(),
                skin: ticket.skin.clone(),
                warp: ticket.warp.clone(),
                makeup: ticket.makeup.clone(),
                auto: ticket.auto.clone(),
                composition: ticket.composition.clone(),
                lens: ticket.lens.clone(),
                photo_blur_depth: ticket.photo_blur_depth.clone(),
                layer_tree: ticket.layer_tree.clone(),
                source: ticket.source.clone(),
                path: ticket.path.clone(),
                plan_id: ticket.plan_id.clone(),
                format: ticket.format,
                size: ticket.size,
                target: ticket.target.clone(),
                privacy: ticket.privacy.clone(),
                output: ticket.output.clone(),
                dimensions: ticket.dimensions,
                journal_key: ticket.journal_key.clone(),
                migration_guard: ticket.migration_guard.clone(),
            },
            cancel,
            || {
                serde_json::json!({"batchId": batch, "photoId": ticket.photo_id, "attempt": attempt,
                "variantId": ticket.variant_id, "revisionToken": ticket.revision_token})
            },
        );
        if let (Some(guard), Err(error)) = (&guard, &result) {
            let code = error.stable_code();
            if (code.contains("target_exists")
                || code.contains("target_changed")
                || code.contains("migration."))
                && let Some(archive) = self.archive_handle()
            {
                let reason = if code.contains("target_exists") {
                    "migration.target_exists"
                } else if code.contains("target_changed") {
                    "migration.target_changed"
                } else {
                    "migration.replan"
                };
                let _ = crate::backup::bundle::migration::mark_row_requires_replan(
                    &archive,
                    "photo",
                    &guard.batch_id,
                    &guard.row_id,
                    reason,
                );
            }
        }
        result
    }
}
