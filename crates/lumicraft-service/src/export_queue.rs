//! V3-10 · 可继续导出队列的服务层：接纳时冻结元数据入档、结算时落终态、
//! 重开后列出未完成并手动继续。
//!
//! 冻结的是**可核验的输入身份**（原片摘要、方案修订 token、输出计划、成像版本），
//! 不是像素或资源租约。继续导出时按冻结身份重新探源与读取同修订文档，任何一项
//! 变化只单独受阻，其余项照常执行。已发布成片由 `PublishJournal` 单独核对，
//! 本模块只维护队列项的可见状态。

use std::sync::atomic::Ordering;

use crate::EditorService;
use crate::archive::{ExportQueueRecord, QueueItem, QueueItemState, QueueState, SourceBinding};
use crate::error::ServiceError;

/// 从冻结规格串还原尺寸；未知串回落到原尺寸（不放大、不臆造）。
fn parse_size(spec: &str) -> crate::batch_export::OutputSize {
    use crate::batch_export::OutputSize;
    if let Some(edge) = spec
        .strip_prefix("maxLongEdge:")
        .and_then(|s| s.parse::<u32>().ok())
    {
        return OutputSize::MaxLongEdge(edge).normalize();
    }
    match spec {
        "fit2048" => OutputSize::Fit2048,
        _ => OutputSize::Original,
    }
}

impl EditorService {
    /// 结算后把每项终态写回队列，并标记批次结束（或停止以便续跑）。
    /// 发布/失败原因以稳定码记录，不携带用户数值。
    #[allow(
        clippy::too_many_lines,
        reason = "终态映射按状态逐一写回，集中一处便于审计"
    )]
    pub(crate) fn export_queue_settle(
        &self,
        batch: &crate::batch_export::ExportBatch,
        frozen: ExportQueueRecord,
    ) -> Result<(), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut items = frozen.items;
        for batch_item in &batch.items {
            if let Some(item) = items.iter_mut().find(|i| i.photo_id == batch_item.photo_id) {
                use crate::batch_export::BatchItemState as S;
                let (state, bytes) = match &batch_item.state {
                    S::Published { bytes, .. } => (QueueItemState::Published, Some(*bytes)),
                    S::Failed { .. } => (QueueItemState::Failed, None),
                    S::NotRun | S::Cancelled { .. } => (QueueItemState::NotRun, None),
                    S::Skipped { .. } => (QueueItemState::Skipped, None),
                    S::Pending | S::Running => (QueueItemState::Pending, None),
                };
                item.state = state;
                item.bytes = bytes;
            }
        }
        // 还有未完成项（失败／未执行／待核对）时保留队列供续跑；全项终态才结束。
        let has_pending = items.iter().any(|item| {
            matches!(
                item.state,
                QueueItemState::Pending
                    | QueueItemState::Failed
                    | QueueItemState::NotRun
                    | QueueItemState::NeedsReconcile
            )
        });
        let record = ExportQueueRecord {
            batch_id: format!("export-{}", batch.id),
            target_dir: frozen.target_dir,
            format: frozen.format,
            size: frozen.size,
            items,
            stopped: batch.stopped,
        };
        let state = if batch.stopped || has_pending {
            QueueState::Stopped
        } else {
            QueueState::Finished
        };
        if state == QueueState::Finished {
            let _ = archive.remove_export_queue(&record.batch_id);
            return Ok(());
        }
        archive
            .put_export_queue(&record, state)
            .map_err(|_| ServiceError::Fault("queue.settle"))
    }

    /// 重开后列出未完成的导出队列。只读，不改任何状态。
    ///
    /// # Errors
    ///
    /// 存档未接入或读档失败。
    pub fn export_unfinished(&self) -> Result<Vec<ExportQueueRecord>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let rows = archive
            .unfinished_export_queues()
            .map_err(|_| ServiceError::Fault("queue.list"))?;
        Ok(rows.into_iter().map(|(_, _, record)| record).collect())
    }

    /// 手动继续一条未完成队列：只重派其中未完成项，沿用冻结的目录、格式、尺寸与命名。
    /// 通过既有清单接纳路径重建票，保证与首次导出共用同一冻结与发布语义。
    ///
    /// # Errors
    ///
    /// 无存档、队列不存在、原片失联、范围与当前工作区不符或无可用项。
    #[allow(
        clippy::too_many_lines,
        reason = "续跑按队列行逐项核验冻结身份后重建票，集中一处便于审计"
    )]
    pub fn export_continue(&self, batch_id: &str) -> Result<u64, ServiceError> {
        use crate::batch_export::{BatchExportRequest, BatchStart, ExportScope};
        use crate::export::OutputFormat;
        use crate::export_manifest::ExportManifestRequest;

        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .export_queue(batch_id)
            .map_err(|_| ServiceError::Fault("queue.read"))?
            .ok_or(ServiceError::Fault("queue.none"))?;
        // V3-11/R1：冻结文档存在时**必须**按原修订重建，绝不回落到当前工作区新修订。
        // 至少一行可重建就装批出片；全部不可重建则明确受阻（fail closed），队列保留待续。
        if record
            .items
            .iter()
            .any(|item| item.frozen_document.is_some())
        {
            return self.export_continue_frozen(&record);
        }
        // 只重派未完成项；已发布项不重复输出。
        let pending_ids: Vec<String> = record
            .items
            .iter()
            .filter(|item| {
                matches!(
                    item.state,
                    QueueItemState::Pending
                        | QueueItemState::Failed
                        | QueueItemState::NotRun
                        | QueueItemState::NeedsReconcile
                )
            })
            .map(|item| item.photo_id.clone())
            .collect();
        if pending_ids.is_empty() {
            return Err(ServiceError::Fault("queue.empty"));
        }
        // V3-11/R1：续跑的变体身份取自队列行冻结值，不取当前工作区。
        // 排队后改过蒙版保存 ⇒ 当前 state 的 revision_token 已变 ⇒ 接纳校验
        // 会因冻结 token 与当前不符而 Stale("variant")，该项受阻而不会用新覆盖出片。
        // 同一批按当前照片对应的冻结行取；无对应行时取任一未完成冻结行。
        let frozen_identity = record
            .items
            .iter()
            .find(|item| {
                pending_ids.first().is_some_and(|id| *id == item.photo_id)
                    && item.revision_token.is_some()
            })
            .or_else(|| {
                record
                    .items
                    .iter()
                    .find(|item| item.revision_token.is_some())
            });
        // 短锁内取出标量身份后立刻释放；后续清单准备与接纳都会再锁 state，
        // 持锁跨越它们会自锁死。
        let (workspace_id, activation, current, base_revision, variant_id, revision_token) = {
            let state = crate::batch_export::lock(&self.state)?;
            let ws = state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            let current = ws
                .current
                .clone()
                .ok_or(ServiceError::Fault("workspace.current"))?;
            // 全部未完成项仍需在当前工作区内，否则不能安全重建票。
            if pending_ids.iter().any(|id| ws.find(id).is_none()) {
                return Err(ServiceError::Stale("queue.workspace"));
            }
            (
                ws.id.clone(),
                state.activation_id,
                current,
                state
                    .ledger
                    .as_ref()
                    .map_or(0, crate::gesture::EditLedger::revision),
                frozen_identity.and_then(|item| item.variant_id.clone()),
                frozen_identity.and_then(|item| item.revision_token.clone()),
            )
        };
        let intent = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let manifest = self.prepare_export_manifest(&ExportManifestRequest {
            workspace_id: workspace_id.clone(),
            current_photo_id: current.clone(),
            activation_id: activation,
            scope: ExportScope::Selected {
                selected_ids: pending_ids.clone(),
            },
            intent,
        })?;
        let format = match record.format.as_str() {
            "png" => OutputFormat::Png,
            _ => OutputFormat::Jpeg,
        };
        let size = parse_size(&record.size);
        let req = BatchExportRequest {
            workspace_id,
            current_photo_id: current,
            activation_id: activation,
            base_revision,
            variant_id,
            base_revision_token: revision_token,
            current_confirmation: None,
            target_variants: Vec::new(),
            scope: ExportScope::Selected {
                selected_ids: pending_ids,
            },
            format,
            size,
            target_dir: record.target_dir.clone(),
            target_file: None,
            manifest_id: Some(manifest.manifest_id),
            // 续沿用原文件名；队列项已冻结具体 file_name，命名规格不强加新方案。
            naming: None,
            privacy: None,
        };
        match self.export_begin(&req)? {
            BatchStart::Accepted(batch) => Ok(batch.id),
            BatchStart::Busy => Err(ServiceError::Busy("batch")),
        }
    }

    /// 从队列行的冻结文档重建同修订票。
    ///
    /// 按冻结的源摘要探源、用冻结确认文档构造快照，从档库解析全部不可变附件，
    /// 以原 `plan_id` 核验等价后返回票。任一步失败都返回错误，调用方保留该行待续，
    /// 绝不用当前工作区的新修订顶替（审阅 R1 / 设计 §5）。
    ///
    /// # Errors
    /// 无档库、源失联/变化、冻结文档非法、附件缺失/损坏或计划身份不等价。
    #[allow(
        clippy::too_many_lines,
        clippy::needless_continue,
        clippy::single_match_else,
        reason = "按冻结依赖逐项解析并一次核验，集中便于审计"
    )]
    fn rebuild_frozen_ticket(
        &self,
        record: &ExportQueueRecord,
        item: &QueueItem,
    ) -> Result<crate::batch_export::ExportTicket, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // 按冻结摘要反解规范路径；摘要对应多路径时（如相同夹具多张），用当前工作区
        // 按 photo_id 定位路径，但**仍以冻结摘要核对字节**，绝不因路径一致就放松身份。
        let binding = match archive
            .binding_by_sha(&item.binding_sha256)
            .map_err(|_| ServiceError::Fault("queue.binding"))?
        {
            Some(binding) => binding,
            None => {
                let ws = self
                    .workspace_snapshot()
                    .ok_or(ServiceError::Fault("queue.workspace"))?;
                let entry = ws
                    .find(&item.photo_id)
                    .ok_or(ServiceError::Stale("queue.source_missing"))?;
                SourceBinding::new(entry.path.clone(), item.binding_sha256.clone())
            }
        };
        let prepared = self.prepare_source_expected(&binding.canonical_path, Some(&binding))?;
        let document_json = item
            .frozen_document
            .as_deref()
            .ok_or(ServiceError::Stale("queue.no_frozen_document"))?;
        let document = lumicraft_core::EditDocument::from_json(document_json)
            .map_err(|_| ServiceError::Fault("queue.document"))?;
        document.validate(prepared.info.effective_size, prepared.info.source_kind)?;
        // revision 不进成像身份；用冻结 token 对应的修订（取不到用 0，仅作版本标记）。
        let frozen_revision = archive
            .stored_revision(&binding)
            .map_err(|_| ServiceError::Fault("queue.revision"))?
            .unwrap_or(0);
        let snapshot = lumicraft_io::snapshot_with_document(
            &prepared.session.source,
            &document,
            frozen_revision,
        );
        if snapshot.versions.engine != item.imaging_engine {
            return Err(ServiceError::Stale("queue.imaging_engine"));
        }
        let snapshot = self.capture_external(&snapshot);
        let inputs = self.prepare_external(&snapshot.external_refs)?;
        let local_lut = self.prepare_local_lut(&snapshot)?;
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        let skin = if document.skin.is_some() {
            crate::skin::resolve_skin_attachment(
                self,
                &snapshot,
                document.skin.as_ref(),
                person.as_ref(),
            )?
        } else {
            None
        };
        let warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            document.warp.as_ref(),
            person.as_ref(),
        )?;
        let makeup = if document.makeup.is_some() {
            crate::makeup::resolve_makeup_attachment(
                self,
                &snapshot,
                document.makeup.as_ref(),
                person.as_ref(),
            )?
        } else {
            None
        };
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        let auto_bindings = auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        let composition = self.resolve_composition_binding(
            &snapshot,
            auto_bindings,
            prepared.info.effective_size,
        )?;
        let lens = self.resolve_lens_attachment(&snapshot)?;
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &snapshot,
            prepared.info.effective_size,
        )?;
        let target = parse_size(&item.size).render_target();
        let plan = crate::person::compile_plan_with_deps(
            &snapshot,
            target,
            &inputs,
            local_lut.as_ref(),
            person.as_ref(),
            skin.as_ref().map(|attachment| &attachment.binding),
            warp.as_ref().map(|attachment| &attachment.binding),
            makeup.as_ref().map(|attachment| &attachment.binding),
            auto.as_ref(),
            composition.as_ref().map(|a| &a.binding),
            lens.as_ref().map(|a| &a.ops),
            &ranges,
            Some(&document),
        )?;
        if plan.plan_id != item.dependency_digest {
            return Err(ServiceError::Stale("queue.plan"));
        }
        let privacy = crate::export_privacy::PrivacySpec::from_keys(
            item.frozen_privacy.as_deref().unwrap_or(&[]),
        );
        let warp_slot = document.warp.clone();
        let makeup_slot = document.makeup.clone();
        Ok(crate::batch_export::ExportTicket {
            photo_id: item.photo_id.clone(),
            path: binding.canonical_path.clone(),
            source: prepared.session.source.clone(),
            binding,
            variant_id: item.variant_id.clone(),
            revision_token: item.revision_token.clone(),
            snapshot,
            frozen_document: Some(document),
            inputs,
            local_lut,
            person,
            skin,
            warp,
            makeup,
            auto,
            composition,
            lens,
            warp_slot,
            makeup_slot,
            format: match record.format.as_str() {
                "png" => crate::OutputFormat::Png,
                _ => crate::OutputFormat::Jpeg,
            },
            size: parse_size(&item.size),
            plan_id: plan.plan_id,
            file_name: item.file_name.clone(),
            target: record.target_dir.join(&item.file_name),
            prepare_failure: None,
            privacy,
        })
    }

    /// 按冻结文档重建同修订批次并装批位；至少一行可重建才成功。
    ///
    /// 不可重建的行不进新批次、原队列保留待续；成功装批的批次由调用方驱动。
    fn export_continue_frozen(&self, record: &ExportQueueRecord) -> Result<u64, ServiceError> {
        use crate::batch_export::{
            ActiveBatch, BatchItem, BatchItemState, ExportBatch, ExportTicket,
        };
        use std::sync::atomic::{AtomicBool, Ordering};

        let pending = |item: &QueueItem| {
            matches!(
                item.state,
                QueueItemState::Pending
                    | QueueItemState::Failed
                    | QueueItemState::NotRun
                    | QueueItemState::NeedsReconcile
            )
        };
        let mut tickets: Vec<ExportTicket> = Vec::new();
        for item in record.items.iter().filter(|item| pending(item)) {
            // 该行不可复现则跳过（保留队列），其他项照常续跑。
            if let Ok(ticket) = self.rebuild_frozen_ticket(record, item) {
                tickets.push(ticket);
            }
        }
        if tickets.is_empty() {
            return Err(ServiceError::Fault("queue.frozen_none"));
        }
        let id = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let format = match record.format.as_str() {
            "png" => crate::OutputFormat::Png,
            _ => crate::OutputFormat::Jpeg,
        };
        let size = parse_size(&record.size);
        let batch = ExportBatch {
            id,
            items: tickets
                .iter()
                .map(|ticket| BatchItem {
                    photo_id: ticket.photo_id.clone(),
                    state: BatchItemState::Pending,
                })
                .collect(),
            done: false,
            stopped: false,
            format,
            size,
        };
        let mut slot = crate::batch_export::lock(&self.batch)?;
        if slot.is_some() {
            return Err(ServiceError::Busy("batch"));
        }
        *slot = Some(ActiveBatch {
            id,
            batch,
            tickets,
            stop: std::sync::Arc::new(AtomicBool::new(false)),
            current_cancel: std::sync::Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
            retry: None,
            retained_tickets: Vec::new(),
        });
        Ok(id)
    }

    /// 按冻结项的原片摘要解析绑定，并读取该原片当前档库身份，供续跑前核对。
    #[must_use]
    pub fn export_queue_binding_ready(&self, item: &QueueItem) -> bool {
        let Some(archive) = self.archive_handle() else {
            return false;
        };
        archive
            .binding_by_sha(&item.binding_sha256)
            .is_ok_and(|binding: Option<SourceBinding>| binding.is_some())
    }

    /// 从在办票构建队列项并落档；全程尽力而为——队列持久化失败不改变出片主流程。
    /// 已发布项的字节数在结算时写回。
    pub(crate) fn export_queue_persist_active(&self, batch_id: u64) {
        let Some(archive) = self.archive_handle() else {
            return;
        };
        let snapshot = {
            let Ok(slot) = crate::batch_export::lock(&self.batch) else {
                return;
            };
            let Some(active) = slot.as_ref().filter(|a| a.id == batch_id) else {
                return;
            };
            let target_dir = active
                .tickets
                .first()
                .and_then(|t| t.target.parent())
                .map(std::path::Path::to_path_buf)
                .unwrap_or_default();
            let items: Vec<QueueItem> = active
                .tickets
                .iter()
                .enumerate()
                .filter(|(_, ticket)| ticket.prepare_failure.is_none())
                .map(|(ordinal, ticket)| QueueItem {
                    photo_id: ticket.photo_id.clone(),
                    binding_sha256: ticket.binding.sha256.clone(),
                    variant_id: ticket.variant_id.clone(),
                    revision_token: ticket.revision_token.clone(),
                    file_name: ticket.file_name.clone(),
                    format: ticket.format.as_str().to_string(),
                    size: ticket.size.spec_string(),
                    imaging_engine: ticket.snapshot.versions.engine.clone(),
                    dependency_digest: ticket.plan_id.clone(),
                    frozen_document: ticket
                        .frozen_document
                        .as_ref()
                        .and_then(|document| document.to_json().ok()),
                    frozen_privacy: Some(
                        ticket
                            .privacy
                            .keep
                            .iter()
                            .map(|tag| tag.as_str().to_string())
                            .collect(),
                    ),
                    ordinal: u32::try_from(ordinal).unwrap_or(u32::MAX),
                    state: QueueItemState::Pending,
                    bytes: None,
                })
                .collect();
            let format = active.batch.format;
            let size = active.batch.size;
            let stopped = active.batch.stopped;
            (target_dir, format, size, items, stopped)
        };
        let record = ExportQueueRecord {
            batch_id: format!("export-{batch_id}"),
            target_dir: snapshot.0,
            format: snapshot.1.as_str().to_string(),
            size: snapshot.2.spec_string(),
            items: snapshot.3,
            stopped: snapshot.4,
        };
        let state = if snapshot.4 {
            QueueState::Stopped
        } else {
            QueueState::Running
        };
        let _ = archive.put_export_queue(&record, state);
    }

    /// 结算时把终态写回队列；尽力而为，失败不改变出片结果。
    pub(crate) fn export_queue_settle_active(&self, batch: &crate::batch_export::ExportBatch) {
        let Some(archive) = self.archive_handle() else {
            return;
        };
        let frozen = archive
            .export_queue(&format!("export-{}", batch.id))
            .ok()
            .flatten();
        if let Some(frozen) = frozen {
            let _ = self.export_queue_settle(batch, frozen);
        }
    }
}
