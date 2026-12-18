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
