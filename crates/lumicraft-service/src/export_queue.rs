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
use crate::backup::bundle::migration::{self, MigrationAccess};
use crate::error::ServiceError;

pub(crate) struct ExportRowInput {
    pub photo_id: String,
    /// 稳定行 ID（排版成片）；旧照片队列留空。
    pub row_id: Option<String>,
    pub source: crate::SourceRef,
    pub binding: SourceBinding,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
    pub document: lumicraft_core::EditDocument,
    pub snapshot: lumicraft_core::ImagingSnapshot,
}

#[derive(Clone)]
pub(crate) struct TicketOutput {
    pub format: crate::OutputFormat,
    pub size: crate::OutputSize,
    pub target: std::path::PathBuf,
    pub output: Option<std::sync::Arc<crate::export_finish::FrozenOutput>>,
    pub privacy: crate::export_privacy::PrivacySpec,
}

/// 从冻结规格串还原尺寸；未知串回落到原尺寸（不放大、不臆造）。
fn parse_size(spec: &str) -> Result<crate::batch_export::OutputSize, ServiceError> {
    use crate::batch_export::OutputSize;
    if let Some(edge) = spec
        .strip_prefix("maxLongEdge:")
        .and_then(|text| text.parse::<u32>().ok())
    {
        return Ok(OutputSize::MaxLongEdge(edge).normalize());
    }
    match spec {
        "fit2048" => Ok(OutputSize::Fit2048),
        "original" => Ok(OutputSize::Original),
        _ => serde_json::from_str(spec).map_err(|_| ServiceError::Fault("queue.size")),
    }
}

/// 从冻结格式串还原格式（V3-18）。未知串沿用旧兼容回落 `jpeg`。
fn parse_format(spec: &str) -> Result<crate::OutputFormat, ServiceError> {
    use crate::OutputFormat as F;
    Ok(match spec {
        "png" => F::Png,
        "jpeg" | "jpg" => F::Jpeg,
        "tiff" | "tif" => F::Tiff,
        "heic" => F::Heic,
        "heif10" => F::Heif10,
        "webp" => F::Webp,
        "avif" => F::Avif,
        _ => return Err(ServiceError::Fault("queue.format")),
    })
}

/// 迁移授权行本轮核对后的处置：跳过（已发布/待核对）、可派工或需重新规划。
#[derive(Clone, Copy)]
enum AuthStep {
    Skip,
    Dispatch,
    Replan(&'static str),
}

/// 一行发布日志证据的核对结论：可证明已发布 / 可证明未发布 / 保持待核对。
enum JournalRowVerdict {
    Published { bytes: u64 },
    NotPublished,
    NeedsReconcile(&'static str),
}

/// 比较日志记录的目标与当前计划目标：先比字面路径，再比规范化父目录下的同名文件。
fn same_queue_target(recorded: &std::path::Path, expected: &std::path::Path) -> bool {
    if recorded == expected {
        return true;
    }
    if recorded.file_name() != expected.file_name() {
        return false;
    }
    match (recorded.parent(), expected.parent()) {
        (Some(left), Some(right)) => {
            match (std::fs::canonicalize(left), std::fs::canonicalize(right)) {
                (Ok(left), Ok(right)) => left == right,
                _ => left == right,
            }
        }
        _ => false,
    }
}

/// 已有已发布终态时 `settle` 的幂等冲突视作成功；只有写入失败才算待补回执。
fn settle_published(journal: &lumicraft_io::PublishJournal, key: &str) -> bool {
    journal
        .settle(key, &lumicraft_io::PublishSettlement::Published)
        .is_ok()
        || matches!(
            journal.terminal(key),
            Some(lumicraft_io::PublishSettlement::Published)
        )
}

/// 只读核对一行尝试键对应的发布日志：已发布（目标字节吻合）、可信未发布，或证据不足待核对。
/// 待核对的行不得再次派工；目标路径与当前计划不符也算证据不足。
fn inspect_journal_row(
    journal: &lumicraft_io::PublishJournal,
    key: &str,
    expected_target: Option<&std::path::Path>,
) -> JournalRowVerdict {
    let Ok(intent) = journal.intent(key) else {
        return JournalRowVerdict::NeedsReconcile("queue.publish_needs_check");
    };
    let terminal = journal.terminal(key);
    if matches!(
        terminal,
        Some(lumicraft_io::PublishSettlement::NotPublished(_))
    ) {
        return JournalRowVerdict::NotPublished;
    }
    let Some(intent) = intent else {
        // 结算记录缺失：无法证明旧尝试是否已发布，保持待核对，不再次派工。
        return JournalRowVerdict::NeedsReconcile("queue.publish_needs_check");
    };
    if let Some(expected) = expected_target
        && !same_queue_target(&intent.target, expected)
    {
        return JournalRowVerdict::NeedsReconcile("queue.publish_needs_check");
    }
    if journal.verify_target(&intent) {
        return JournalRowVerdict::Published {
            bytes: intent.bytes,
        };
    }
    if !matches!(terminal, Some(lumicraft_io::PublishSettlement::Published))
        && std::fs::symlink_metadata(&intent.target)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
        && intent.target.parent().is_some_and(std::path::Path::is_dir)
    {
        return JournalRowVerdict::NotPublished;
    }
    JournalRowVerdict::NeedsReconcile("queue.publish_needs_check")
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
            if let Some(item) = items
                .iter_mut()
                .find(|i| i.identity() == batch_item.identity())
            {
                use crate::batch_export::BatchItemState as S;
                let (state, bytes) = match &batch_item.state {
                    S::Published { bytes, .. } => (QueueItemState::Published, Some(*bytes)),
                    S::ReceiptPending { bytes, .. } => {
                        (QueueItemState::NeedsReconcile, Some(*bytes))
                    }
                    S::Failed { .. } => (QueueItemState::Failed, None),
                    S::NotRun | S::Cancelled { .. } => (QueueItemState::NotRun, None),
                    S::Skipped { .. } => (QueueItemState::Skipped, None),
                    S::Pending | S::Running => (QueueItemState::Pending, None),
                };
                if item.state == QueueItemState::NeedsReconcile && state == QueueItemState::Failed {
                    continue;
                }
                item.state = state;
                item.bytes = bytes;
                item.reason = match &batch_item.state {
                    S::Failed { reason, .. } | S::Skipped { reason } => Some(reason.clone()),
                    S::ReceiptPending { .. } => Some("queue.publish_receipt_pending".into()),
                    _ => None,
                };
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
            batch_id: frozen.batch_id,
            target_dir: frozen.target_dir,
            format: frozen.format,
            size: frozen.size,
            items,
            stopped: batch.stopped,
            target_dir_identity: frozen.target_dir_identity,
        };
        let state = if batch.stopped || has_pending {
            QueueState::Stopped
        } else {
            QueueState::Finished
        };
        if state == QueueState::Finished {
            archive
                .remove_export_queue(&record.batch_id)
                .map_err(|_| ServiceError::Fault("queue.settle"))?;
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
        use crate::export_manifest::ExportManifestRequest;

        let _resume = crate::batch_export::lock(&self.queue_resume)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // V4-02：统一迁移判断；暂停的迁移批次禁止续跑、重试与旧目录写入。
        let authorized = match migration::access(&archive, "photo", batch_id)? {
            MigrationAccess::Paused(reason) => return Err(ServiceError::Fault(reason)),
            MigrationAccess::Ordinary => None,
            MigrationAccess::Authorized(batch) => Some(batch),
        };
        let mut record = archive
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
            return self.export_continue_frozen(&mut record, authorized.as_ref());
        }
        // 只重派未完成项；迁移批次仅限已确认的行。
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
                ) && authorized
                    .as_ref()
                    .is_none_or(|batch| migration::row_authorized(batch, item.identity()).is_some())
            })
            .map(|item| item.identity().to_string())
            .collect();
        if pending_ids.is_empty() {
            if authorized.is_some()
                && record.items.iter().any(|item| {
                    matches!(
                        item.state,
                        QueueItemState::Pending
                            | QueueItemState::Failed
                            | QueueItemState::NotRun
                            | QueueItemState::NeedsReconcile
                    )
                })
            {
                return Err(ServiceError::Fault("migration.paused"));
            }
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
                pending_ids
                    .first()
                    .is_some_and(|id| id.as_str() == item.identity())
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
        let format = parse_format(&record.format)?;
        let size = parse_size(&record.size)?;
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
    pub(crate) fn rebuild_frozen_ticket(
        &self,
        record: &ExportQueueRecord,
        item: &QueueItem,
    ) -> Result<crate::batch_export::ExportTicket, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // FIX10：按队列行自身的原绑定解析当前源定位（稳定身份优先），再核验字节；
        // 同摘要多条路径不拿其他照片顶替，身份不完整的行受阻保留原票。
        let binding = self.resolve_queue_source_binding(&archive, item)?;
        let mut prepared = self.prepare_source_expected(&binding.canonical_path, Some(&binding))?;
        let document_json = item
            .frozen_document
            .as_deref()
            .ok_or(ServiceError::Stale("queue.no_frozen_document"))?;
        let document = lumicraft_core::EditDocument::from_json(document_json)
            .map_err(|_| ServiceError::Fault("queue.document"))?;
        document.validate(prepared.info.effective_size, prepared.info.source_kind)?;
        std::sync::Arc::get_mut(&mut prepared.session)
            .ok_or(ServiceError::Fault("queue.source_shared"))?
            .set_input_profile(document.input_profile);
        // FIX10：三档证据——票内冻结修订；带令牌旧票按令牌还原原修订；无令牌旧票才沿当前存储修订。
        // 令牌查不到或读失败时该行受阻，禁止以当前版本或数字修订顶替原画面。
        let frozen_revision = if let Some(revision) = item.frozen_revision {
            revision
        } else if let Some(token) = item
            .revision_token
            .as_deref()
            .filter(|token| !token.is_empty())
        {
            match archive.revision_for_token(&binding, item.variant_id.as_deref(), token) {
                Ok(Some(revision)) => revision,
                Ok(None) => return Err(ServiceError::Stale("queue.revision_unverifiable")),
                Err(_) => return Err(ServiceError::Fault("queue.revision")),
            }
        } else {
            match archive.stored_revision(&binding) {
                Ok(Some(revision)) => revision,
                Ok(None) => 0,
                Err(_) => return Err(ServiceError::Fault("queue.revision")),
            }
        };
        let mut snapshot = lumicraft_io::snapshot_with_document(
            &prepared.session.source,
            &document,
            frozen_revision,
        );
        // V4-15/11：新票据以 0.35.0 标记修正解释（文档本身仍保留原存档引擎）；
        // 旧队列行保留当初保存的旧引擎标签与执行解释。
        if matches!(
            item.imaging_engine.as_str(),
            lumicraft_core::PHOTO_BLUR_V2_ENGINE_VERSION
                | lumicraft_core::LOCAL_REPAIR_ENGINE_VERSION
        ) {
            snapshot.versions.engine.clone_from(&item.imaging_engine);
        }
        if snapshot.versions.engine != item.imaging_engine {
            return Err(ServiceError::Stale("queue.imaging_engine"));
        }
        let format = parse_format(&item.format)?;
        let size = parse_size(&item.size)?;
        if item.configured_output && item.output.is_none() {
            return Err(ServiceError::Fault("queue.output_missing"));
        }
        let privacy = crate::export_privacy::PrivacySpec::from_keys(
            item.frozen_privacy.as_deref().unwrap_or(&[]),
        );
        let constraints = TicketOutput {
            format,
            size,
            privacy,
            target: item
                .destination
                .clone()
                .unwrap_or_else(|| record.target_dir.join(&item.file_name)),
            output: item.output.clone().map(std::sync::Arc::new),
        };
        let legacy_hdr = document.hdr.is_some()
            && item
                .output
                .as_ref()
                .is_none_or(|output| !output.hdr_mapping);
        let ticket = self.compile_export_row(
            ExportRowInput {
                photo_id: item.photo_id.clone(),
                row_id: item.row_id.clone(),
                source: prepared.session.source.clone(),
                binding,
                variant_id: item.variant_id.clone(),
                revision_token: item.revision_token.clone(),
                document,
                snapshot,
            },
            constraints.clone(),
        )?;
        let ticket = if legacy_hdr && ticket.plan_id != item.dependency_digest {
            let mut legacy = ticket.snapshot.clone();
            legacy.versions.source_interpretation = format!(
                "{}{}",
                ticket.source.interpretation_version(),
                ticket.source.hdr_interpretation_suffix()
            );
            self.compile_export_row(
                ExportRowInput {
                    photo_id: item.photo_id.clone(),
                    row_id: item.row_id.clone(),
                    source: ticket.source,
                    binding: ticket.binding,
                    variant_id: item.variant_id.clone(),
                    revision_token: item.revision_token.clone(),
                    document: ticket
                        .frozen_document
                        .ok_or(ServiceError::Fault("queue.document"))?,
                    snapshot: legacy,
                },
                constraints,
            )?
        } else {
            ticket
        };
        if item
            .dimensions
            .is_some_and(|saved| Some(saved) != ticket.dimensions)
            || ticket.plan_id != item.dependency_digest
        {
            return Err(ServiceError::Stale("queue.plan"));
        }
        Ok(ticket)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "freeze all render attachments and compile their output plan together"
    )]
    pub(crate) fn compile_export_row(
        &self,
        row: ExportRowInput,
        constraints: TicketOutput,
    ) -> Result<crate::batch_export::ExportTicket, ServiceError> {
        let ExportRowInput {
            photo_id,
            row_id: item_row_id,
            source,
            binding,
            variant_id,
            revision_token,
            document,
            snapshot,
        } = row;
        let TicketOutput {
            format,
            size,
            target: destination,
            output,
            privacy,
        } = constraints;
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
        let composition =
            self.resolve_composition_binding(&snapshot, auto_bindings, source.effective_size)?;
        let lens = self.resolve_lens_attachment(&snapshot)?;
        // V3-21：自动景深 v2 深度随票冻结；坏档 fail closed。
        let photo_blur_depth = self.resolve_photo_blur_depth(&snapshot)?;
        let layer_tree = self.resolve_export_layer_tree(&snapshot, source.effective_size)?;
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &snapshot,
            source.effective_size,
        )?;
        // V3-25：续跑/重建票时同样解析生成对象；缺件只受阻该行，其余行继续。
        let _generative = self.resolve_generative_binding(&snapshot)?;
        let (target, dimensions) = size.resolve(&snapshot, &source, format)?;
        if let Some(output) = &output {
            output.validate(format)?;
            output.validate_extent(dimensions)?;
        }
        let plan = crate::person::compile_plan_with_deps(
            &snapshot,
            target,
            &inputs,
            Some(local_lut.as_slice()),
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
        let warp_slot = document.warp.clone();
        let makeup_slot = document.makeup.clone();
        Ok(crate::batch_export::ExportTicket {
            photo_id,
            row_id: item_row_id,
            path: binding.canonical_path.clone(),
            source,
            binding,
            variant_id,
            revision_token,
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
            photo_blur_depth,
            layer_tree,
            warp_slot,
            makeup_slot,
            format,
            size,
            plan_id: plan.plan_id,
            file_name: destination
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .ok_or(ServiceError::Fault("queue.file_name"))?
                .into(),
            target: destination,
            preflight_skip: false,
            prepare_failure: None,
            privacy,
            output,
            dimensions: Some(dimensions),
            journal_key: None,
            migration_guard: None,
        })
    }

    /// 按冻结文档重建同修订批次并装批位；至少一行可重建才成功。
    ///
    /// 不可重建的行不进新批次、原队列保留待续；成功装批的批次由调用方驱动。
    #[allow(
        clippy::too_many_lines,
        reason = "keep durable row reconciliation and resume installation together"
    )]
    fn export_continue_frozen(
        &self,
        record: &mut ExportQueueRecord,
        authorized: Option<&crate::archive::StoredMigrationBatch>,
    ) -> Result<u64, ServiceError> {
        use crate::batch_export::{
            ActiveBatch, BatchItem, BatchItemState, ExportBatch, ExportTicket,
        };
        use std::sync::atomic::{AtomicBool, Ordering};

        if self.batch_busy() {
            return Err(ServiceError::Busy("batch"));
        }
        let pending = |item: &QueueItem| {
            matches!(
                item.state,
                QueueItemState::Pending
                    | QueueItemState::Failed
                    | QueueItemState::NotRun
                    | QueueItemState::NeedsReconcile
            )
        };
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let journal = self
            .publish_journal()
            .ok_or(ServiceError::Fault("publish_journal_unavailable"))?;
        let mut tickets: Vec<ExportTicket> = Vec::new();
        for index in 0..record.items.len() {
            if record.items[index].state == QueueItemState::Published {
                if authorized.is_some() {
                    // 迁移批次的源档已完成行保留完成事实，不按旧目录离线降级。
                    continue;
                }
                let item = &mut record.items[index];
                if let Some(key) = item.journal_key.clone() {
                    let expected = item
                        .destination
                        .clone()
                        .unwrap_or_else(|| record.target_dir.join(&item.file_name));
                    if !matches!(
                        inspect_journal_row(&journal, &key, Some(&expected)),
                        JournalRowVerdict::Published { .. }
                    ) {
                        item.state = QueueItemState::NeedsReconcile;
                        item.reason = Some("queue.published_changed".into());
                    }
                }
                continue;
            }
            if !pending(&record.items[index]) {
                continue;
            }
            if let Some(batch) = &authorized {
                // V4-02：迁移批次只重建已确认行；未授权行保持原状且不清理旧目录。
                let identity = record.items[index].identity().to_string();
                let Some(mrow) = migration::row_authorized(batch, &identity) else {
                    continue;
                };
                if mrow.planned_file_name.as_deref() != Some(record.items[index].file_name.as_str())
                {
                    continue;
                }
                let planned_target = mrow.planned_target.clone().unwrap_or_default();
                if record.items[index].destination.as_deref()
                    != Some(std::path::Path::new(&planned_target))
                {
                    continue;
                }
                let Some(dir_identity) = batch.dir_identity.clone() else {
                    continue;
                };
                let planned_path = std::path::PathBuf::from(&planned_target);
                let step = {
                    let item = &mut record.items[index];
                    // 确认的新目标目录必须仍是同一目录；被替换时停住该行等待重新核对。
                    let dir_current = batch
                        .target_dir
                        .as_deref()
                        .and_then(|dir| crate::directory_identity(std::path::Path::new(dir)).ok())
                        .is_some_and(|(_, current)| current == dir_identity);
                    if !dir_current {
                        item.state = QueueItemState::NeedsReconcile;
                        item.reason = Some("migration.target_changed".into());
                        AuthStep::Replan("migration.target_changed")
                    } else if let Some(key) = item.journal_key.clone() {
                        // 授权迁移后按新目标与本次发布键核对原尝试：已发布只补记回执、不重写；
                        // 证据不足或目标不符保持待核对、不派工；只有可证明未发布才重新派工。
                        match inspect_journal_row(&journal, &key, Some(&planned_path)) {
                            JournalRowVerdict::Published { bytes } => {
                                let settled = settle_published(&journal, &key);
                                if let Some(parent) = planned_path.parent() {
                                    let _ = lumicraft_io::publish::cleanup_task_temps(parent, &key);
                                }
                                item.bytes = Some(bytes);
                                if settled {
                                    item.state = QueueItemState::Published;
                                    item.reason = None;
                                } else {
                                    item.state = QueueItemState::NeedsReconcile;
                                    item.reason = Some("queue.publish_receipt_pending".into());
                                }
                                AuthStep::Skip
                            }
                            JournalRowVerdict::NeedsReconcile(reason) => {
                                item.state = QueueItemState::NeedsReconcile;
                                item.reason = Some(reason.into());
                                AuthStep::Skip
                            }
                            JournalRowVerdict::NotPublished => {
                                if planned_path.symlink_metadata().is_ok() {
                                    // 确认后新目标出现同名文件（即使同内容）：不覆盖不复用。
                                    item.state = QueueItemState::NeedsReconcile;
                                    item.reason = Some("migration.target_exists".into());
                                    AuthStep::Replan("migration.target_exists")
                                } else {
                                    let cleanup_ok = planned_path.parent().is_some_and(|parent| {
                                        key.starts_with("pub-")
                                            && key
                                                .bytes()
                                                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
                                            && lumicraft_io::publish::cleanup_task_temps(
                                                parent, &key,
                                            )
                                            .is_ok()
                                    });
                                    if cleanup_ok {
                                        item.journal_key = None;
                                        AuthStep::Dispatch
                                    } else {
                                        item.state = QueueItemState::Failed;
                                        item.reason = Some("queue.staging_cleanup".into());
                                        AuthStep::Skip
                                    }
                                }
                            }
                        }
                    } else if item.state == QueueItemState::NeedsReconcile {
                        // 待核对且没有发布日志：不再次派工。
                        AuthStep::Skip
                    } else if planned_path.symlink_metadata().is_ok() {
                        item.state = QueueItemState::NeedsReconcile;
                        item.reason = Some("migration.target_exists".into());
                        AuthStep::Replan("migration.target_exists")
                    } else {
                        AuthStep::Dispatch
                    }
                };
                match step {
                    AuthStep::Skip => continue,
                    AuthStep::Replan(reason) => {
                        let _ = migration::mark_row_requires_replan(
                            archive.as_ref(),
                            "photo",
                            &record.batch_id,
                            &identity,
                            reason,
                        );
                        continue;
                    }
                    AuthStep::Dispatch => {}
                }
                match self.rebuild_frozen_ticket(record, &record.items[index]) {
                    Ok(mut ticket) if ticket.target.to_string_lossy() == planned_target => {
                        ticket.migration_guard = Some(crate::batch_export::MigrationPublishGuard {
                            batch_id: record.batch_id.clone(),
                            row_id: identity.clone(),
                            generation: batch.generation,
                            dir_identity,
                        });
                        tickets.push(ticket);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        let item = &mut record.items[index];
                        item.state = QueueItemState::Failed;
                        item.reason = Some(error.stable_code());
                    }
                }
                continue;
            }
            let item = &mut record.items[index];
            if let Some(key) = item.journal_key.clone() {
                let expected = item
                    .destination
                    .clone()
                    .unwrap_or_else(|| record.target_dir.join(&item.file_name));
                match inspect_journal_row(&journal, &key, Some(&expected)) {
                    JournalRowVerdict::Published { bytes } => {
                        let settled = settle_published(&journal, &key);
                        if let Some(parent) = expected.parent() {
                            let _ = lumicraft_io::publish::cleanup_task_temps(parent, &key);
                        }
                        item.bytes = Some(bytes);
                        if settled {
                            item.state = QueueItemState::Published;
                            item.reason = None;
                        } else {
                            // V4-03：成片证据吻合但回执未落盘，保留成片并等待补记。
                            item.state = QueueItemState::NeedsReconcile;
                            item.reason = Some("queue.publish_receipt_pending".into());
                        }
                        continue;
                    }
                    JournalRowVerdict::NotPublished => {}
                    JournalRowVerdict::NeedsReconcile(reason) => {
                        item.state = QueueItemState::NeedsReconcile;
                        item.reason = Some(reason.into());
                        continue;
                    }
                }
            } else if item.state == QueueItemState::NeedsReconcile {
                continue;
            }
            if let Some(key) = &item.journal_key
                && let Some(parent) = item
                    .destination
                    .as_deref()
                    .and_then(std::path::Path::parent)
                && (!key.starts_with("pub-")
                    || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    || lumicraft_io::publish::cleanup_task_temps(parent, key).is_err())
            {
                item.state = QueueItemState::Failed;
                item.reason = Some("queue.staging_cleanup".into());
                continue;
            }
            let result = self.rebuild_frozen_ticket(record, &record.items[index]);
            match result {
                Ok(ticket) => tickets.push(ticket),
                Err(error) => {
                    record.items[index].state = QueueItemState::Failed;
                    record.items[index].reason = Some(error.stable_code());
                }
            }
        }
        archive
            .put_export_queue(record, QueueState::Stopped)
            .map_err(|_| ServiceError::Fault("queue.settle"))?;
        if tickets.is_empty()
            && record.items.iter().any(pending)
            && !record.items.iter().any(|row| row.configured_output)
        {
            return Err(ServiceError::Fault("queue.frozen_none"));
        }
        let id = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let format = parse_format(&record.format)?;
        let size = parse_size(&record.size)?;
        let batch = ExportBatch {
            id,
            items: record
                .items
                .iter()
                .map(|row| BatchItem {
                    photo_id: row.photo_id.clone(),
                    row_id: row.row_id.clone(),
                    state: match row.state {
                        QueueItemState::Published => BatchItemState::Published {
                            bytes: row.bytes.unwrap_or_default(),
                            file_name: row.file_name.clone(),
                        },
                        QueueItemState::Skipped => BatchItemState::Skipped {
                            reason: "queue.skipped".into(),
                        },
                        _ if tickets
                            .iter()
                            .any(|ticket| ticket.identity() == row.identity()) =>
                        {
                            BatchItemState::Pending
                        }
                        _ => BatchItemState::Failed {
                            reason: row
                                .reason
                                .clone()
                                .unwrap_or_else(|| "queue.frozen_none".into()),
                            attempt: 0,
                            retryable: false,
                        },
                    },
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
            queue_id: Some(record.batch_id.clone()),
            batch,
            tickets,
            stop: std::sync::Arc::new(AtomicBool::new(false)),
            current_cancel: std::sync::Arc::new(AtomicBool::new(false)),
            attempts: std::collections::HashMap::new(),
            retry: None,
            retained_tickets: Vec::new(),
            migration_generation: authorized.map(|batch| batch.generation),
        });
        Ok(id)
    }

    /// 按队列行自身记录的原绑定解析当前源定位：稳定照片身份优先，其次票内原路径、
    /// 摘要唯一路径与工作区定位；同摘要多条路径不拿其他照片顶替。
    fn resolve_queue_source_binding(
        &self,
        archive: &crate::archive::Archive,
        item: &QueueItem,
    ) -> Result<SourceBinding, ServiceError> {
        // 1. source_id 是跨重连/恢复重绑保留的稳定身份；行仍在即以它的当前定位为准。
        if let Some(source_id) = item.source_id
            && let Some(binding) = archive
                .source_binding_for_id(source_id, item.variant_id.as_deref())
                .map_err(|_| ServiceError::Fault("queue.binding"))?
        {
            if binding.sha256.eq_ignore_ascii_case(&item.binding_sha256) {
                return Ok(binding);
            }
            return Err(ServiceError::Stale("queue.source_changed"));
        }
        // 2. 原票定位仍在时优先沿用；同摘要的其他路径不改变原照片身份。
        if let Some(path) = item.source_path.clone()
            && path.symlink_metadata().is_ok()
        {
            return Ok(SourceBinding::new(path, item.binding_sha256.clone()));
        }
        // 3. 原路径失联时只接受档库中该摘要的唯一路径；有冻结令牌时须能对上原修订。
        if let Some(binding) = archive
            .binding_by_sha(&item.binding_sha256)
            .map_err(|_| ServiceError::Fault("queue.binding"))?
        {
            let token_matches = item
                .revision_token
                .as_deref()
                .filter(|token| !token.is_empty())
                .is_none_or(|token| {
                    matches!(
                        archive.revision_for_token(&binding, item.variant_id.as_deref(), token),
                        Ok(Some(_))
                    )
                });
            if token_matches {
                return Ok(binding);
            }
        }
        // 4. 旧票无路径时按当前工作区同 photo_id 条目定位；字节身份由随后验源核对。
        if let Some(ws) = self.workspace_snapshot()
            && let Some(entry) = ws.find(&item.photo_id)
        {
            return Ok(SourceBinding::new(
                entry.path.clone(),
                item.binding_sha256.clone(),
            ));
        }
        Err(ServiceError::Stale("queue.source_missing"))
    }

    /// 按冻结项的原绑定解析当前源定位，供续跑前核对。
    #[must_use]
    pub fn export_queue_binding_ready(&self, item: &QueueItem) -> bool {
        let Some(archive) = self.archive_handle() else {
            return false;
        };
        self.resolve_queue_source_binding(&archive, item).is_ok()
    }

    /// Freeze new queues before reporting acceptance. Resumed workers reuse their original ID.
    pub(crate) fn persist_new_export(
        &self,
        active: &mut crate::batch_export::ActiveBatch,
    ) -> Result<(), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let batch_id = self.next_publish_key().replace("pub-", "export-");
        let mut items = Vec::new();
        let mut target_dir = std::path::PathBuf::new();
        for (ordinal, ticket) in active
            .tickets
            .iter()
            .enumerate()
            .filter(|(_, ticket)| ticket.prepare_failure.is_none())
        {
            let file_name = ticket
                .target
                .file_name()
                .and_then(std::ffi::OsStr::to_str)
                .ok_or(ServiceError::Fault("queue.file_name"))?
                .to_owned();
            if items.is_empty() {
                target_dir = ticket
                    .target
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new(""))
                    .to_path_buf();
            }
            let frozen_revision = archive
                .revision_for_token(
                    &ticket.binding,
                    ticket.variant_id.as_deref(),
                    ticket.revision_token.as_deref().unwrap_or(""),
                )
                .map_err(|_| ServiceError::Fault("queue.revision"))?;
            // FIX10：随票记录归档稳定照片身份，恢复重绑或重连后仍按原照片定位；
            // 无档照片（未保存过）没有 source_id，重建时走旧票定位规则。
            let source_id = archive.source_id_for(&ticket.binding).ok().flatten();
            items.push(QueueItem {
                photo_id: ticket.photo_id.clone(),
                row_id: ticket.row_id.clone(),
                binding_sha256: ticket.binding.sha256.clone(),
                source_id,
                variant_id: ticket.variant_id.clone(),
                revision_token: ticket.revision_token.clone(),
                frozen_revision,
                file_name,
                format: ticket.format.as_str().into(),
                size: ticket.size.spec_string(),
                imaging_engine: ticket.snapshot.versions.engine.clone(),
                dependency_digest: ticket.plan_id.clone(),
                frozen_document: ticket
                    .frozen_document
                    .as_ref()
                    .map(lumicraft_core::EditDocument::to_json)
                    .transpose()
                    .map_err(|_| ServiceError::Fault("queue.document"))?,
                frozen_privacy: Some(
                    ticket
                        .privacy
                        .keep
                        .iter()
                        .map(|tag| tag.as_str().into())
                        .collect(),
                ),
                ordinal: u32::try_from(ordinal)
                    .map_err(|_| ServiceError::Budget("batch_metadata"))?,
                output: ticket.output.as_deref().cloned(),
                configured_output: ticket.output.is_some(),
                dimensions: ticket.dimensions,
                journal_key: None,
                destination: Some(ticket.target.clone()),
                source_path: Some(ticket.path.clone()),
                reason: None,
                state: QueueItemState::Pending,
                bytes: None,
            });
        }
        if items.is_empty() {
            return Ok(());
        }
        let target_dir_identity = crate::directory_identity(&target_dir)
            .ok()
            .map(|(_, identity)| identity);
        let record = ExportQueueRecord {
            batch_id: batch_id.clone(),
            target_dir: target_dir.clone(),
            items,
            format: active.batch.format.as_str().into(),
            size: active.batch.size.spec_string(),
            stopped: false,
            target_dir_identity,
        };
        archive
            .put_export_queue(&record, QueueState::Running)
            .map_err(|_| ServiceError::Fault("queue.persist"))?;
        active.queue_id = Some(batch_id);
        if !target_dir.as_os_str().is_empty() {
            let _ = self.remember_export_directory(&target_dir);
        }
        Ok(())
    }

    /// Release an admitted in-memory worker slot if the thread could not be started.
    /// V4-11：已持久接纳的队列保持未开工并转为可继续的停止态，等待任务入口继续。
    pub fn release_unstarted_export(&self, batch_id: u64) {
        let queue_id = if let Ok(mut slot) = self.batch.lock() {
            if slot.as_ref().is_some_and(|batch| batch.id == batch_id) {
                slot.take().and_then(|active| active.queue_id)
            } else {
                None
            }
        } else {
            None
        };
        if let Some(queue_id) = queue_id
            && let Some(archive) = self.archive_handle()
            && let Ok(Some(record)) = archive.export_queue(&queue_id)
        {
            let _ = archive.put_export_queue(&record, QueueState::Stopped);
        }
    }

    /// Bind an attempt key and the actual destination before the encoder can publish.
    pub(crate) fn persist_export_attempt(
        &self,
        queue_id: &str,
        ticket: &mut crate::batch_export::ExportTicket,
        migration_generation: Option<u64>,
    ) -> Result<(), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // V4-02：领取时核对恢复身份、行与确认的新目标计划；不满足则停住且不写发布意图。
        migration::ensure_photo_row_claim(
            &archive,
            queue_id,
            ticket.identity(),
            &ticket.target,
            &ticket.file_name,
            migration_generation,
        )?;
        let mut record = archive
            .export_queue(queue_id)
            .map_err(|_| ServiceError::Fault("queue.read"))?
            .ok_or(ServiceError::Fault("queue.none"))?;
        // V4-11：领取时复核目标目录身份；同路径换绑时不写发布意图，令该行等待重新核对。
        if let Some(expected) = record.target_dir_identity.as_deref() {
            let current = crate::directory_identity(&record.target_dir)
                .ok()
                .map(|(_, identity)| identity);
            if current.as_deref() != Some(expected) {
                return Err(ServiceError::Fault("queue.directory_changed"));
            }
        }
        let row = record
            .items
            .iter_mut()
            .find(|row| row.identity() == ticket.identity())
            .ok_or(ServiceError::Fault("queue.row"))?;
        let key = self.next_publish_key();
        row.journal_key = Some(key.clone());
        row.destination = Some(ticket.target.clone());
        archive
            .put_export_queue(&record, QueueState::Running)
            .map_err(|_| ServiceError::Fault("queue.persist"))?;
        ticket.journal_key = Some(key);
        Ok(())
    }

    pub(crate) fn export_queue_settle_active(
        &self,
        batch: &crate::batch_export::ExportBatch,
        queue_id: Option<&str>,
        migration_generation: Option<u64>,
    ) {
        let Some(queue_id) = queue_id else { return };
        if let Some(archive) = self.archive_handle() {
            // V4-02：晚到的结算（代次变化或被暂停）不覆盖后续确认。
            if !migration::settlement_allowed(&archive, queue_id, migration_generation)
                .unwrap_or(false)
            {
                return;
            }
            if let Ok(Some(record)) = archive.export_queue(queue_id) {
                let _ = self.export_queue_settle(batch, record);
            }
        }
    }
}

/// V4-11：任务视图中一行照片的实际状态与可用动作来源。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportTaskRowView {
    pub row_key: String,
    pub photo_id: String,
    pub name: Option<String>,
    pub file_name: Option<String>,
    pub status: &'static str,
    pub reason: Option<String>,
    pub attempt: Option<u64>,
    pub retryable: bool,
    pub variant_id: Option<String>,
    pub revision: Option<u64>,
    pub revision_token: Option<String>,
    pub published_path: Option<String>,
    pub planned_path: Option<String>,
    pub location_confirmed: bool,
    pub resumable: bool,
    pub note: Option<String>,
}

/// V4-11：统一任务视图：按批次或队列身份返回有序行、汇总与可继续条件。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportTaskView {
    pub batch_id: Option<u64>,
    pub queue_id: Option<String>,
    pub state: &'static str,
    pub done: bool,
    pub total: usize,
    pub published: usize,
    pub failed: usize,
    pub skipped: usize,
    pub pending: usize,
    pub expired: bool,
    pub can_continue: bool,
    pub paused_reason: Option<String>,
    pub rows: Vec<ExportTaskRowView>,
}

impl ExportTaskView {
    fn expired(batch_id: Option<u64>, queue_id: Option<String>) -> Self {
        Self {
            batch_id,
            queue_id,
            state: "expired",
            done: true,
            total: 0,
            published: 0,
            failed: 0,
            skipped: 0,
            pending: 0,
            expired: true,
            can_continue: false,
            paused_reason: None,
            rows: Vec::new(),
        }
    }

    fn summarize(mut self) -> Self {
        self.total = self.rows.len();
        self.published = self
            .rows
            .iter()
            .filter(|row| row.status == "published")
            .count();
        self.failed = self
            .rows
            .iter()
            .filter(|row| row.status == "failed")
            .count();
        self.skipped = self
            .rows
            .iter()
            .filter(|row| row.status == "skipped")
            .count();
        self.pending = self
            .total
            .saturating_sub(self.published + self.failed + self.skipped);
        self
    }
}

fn batch_status_label(state: &crate::batch_export::BatchItemState) -> &'static str {
    use crate::batch_export::BatchItemState as S;
    match state {
        S::Pending => "pending",
        S::Running => "running",
        S::Published { .. } => "published",
        S::ReceiptPending { .. } => "receiptPending",
        S::Failed { .. } => "failed",
        S::Cancelled { .. } => "cancelled",
        S::NotRun => "notRun",
        S::Skipped { .. } => "skipped",
    }
}

fn queue_status_label(state: QueueItemState) -> &'static str {
    match state {
        QueueItemState::Pending => "pending",
        QueueItemState::Published => "published",
        QueueItemState::Skipped => "skipped",
        QueueItemState::Failed => "failed",
        QueueItemState::NotRun => "notRun",
        QueueItemState::NeedsReconcile => "receiptPending",
    }
}

/// 在办/退役行的统一投影；票可能因已跳过而被保留（含计划路径与编号）。
#[allow(clippy::too_many_arguments)]
fn batch_row_view(
    item: &crate::batch_export::BatchItem,
    planned: Option<&std::path::Path>,
    ticket: Option<(&Option<String>, Option<u64>, Option<String>)>,
) -> ExportTaskRowView {
    use crate::batch_export::BatchItemState as S;
    let (reason, attempt, retryable, note, resumable) = match &item.state {
        S::Published { .. } | S::Pending | S::Running => (None, None, false, None, false),
        S::ReceiptPending { .. } => (
            Some("queue.publish_receipt_pending".to_string()),
            None,
            false,
            Some("发布结果待核对，可只读核对后补记回执".to_string()),
            false,
        ),
        S::Failed {
            reason,
            retryable,
            attempt,
        } => (
            Some(reason.clone()),
            Some(*attempt),
            *retryable,
            Some(if *retryable {
                "可在原位置重试或换目录重试".to_string()
            } else {
                "可按当前版本另发新导出".to_string()
            }),
            false,
        ),
        S::Cancelled { attempt } => (
            None,
            Some(*attempt),
            false,
            Some("已停止未执行，可通过继续处理".to_string()),
            false,
        ),
        S::NotRun => (
            None,
            None,
            false,
            Some("已停止未执行，可通过继续处理".to_string()),
            false,
        ),
        S::Skipped { reason } => (
            Some(reason.clone()),
            None,
            false,
            Some("预检已跳过；需要时请另发新导出".to_string()),
            false,
        ),
    };
    let file_name = match &item.state {
        S::Published { file_name, .. } | S::ReceiptPending { file_name, .. } => {
            Some(file_name.clone())
        }
        _ => planned
            .and_then(std::path::Path::file_name)
            .map(|name| name.to_string_lossy().to_string()),
    };
    let published = matches!(item.state, S::Published { .. });
    let planned_text = planned.map(|path| path.to_string_lossy().to_string());
    let location_confirmed =
        published && planned.is_some_and(|path| std::fs::symlink_metadata(path).is_ok());
    let (variant_id, revision, revision_token) = match ticket {
        Some((variant_id, revision, token)) => (variant_id.clone(), revision, token),
        None => (None, None, None),
    };
    ExportTaskRowView {
        row_key: item.identity().to_string(),
        photo_id: item.photo_id.clone(),
        name: file_name.clone(),
        file_name,
        status: batch_status_label(&item.state),
        reason,
        attempt,
        retryable,
        variant_id,
        revision,
        revision_token,
        published_path: if published {
            planned_text.clone()
        } else {
            None
        },
        planned_path: planned_text,
        location_confirmed,
        resumable,
        note,
    }
}

impl EditorService {
    fn can_continue_queue(&self, queue_id: &str) -> bool {
        self.archive_handle()
            .and_then(|archive| archive.export_queue(queue_id).ok().flatten())
            .is_some_and(|record| {
                record.items.iter().any(|item| {
                    matches!(
                        item.state,
                        QueueItemState::Pending
                            | QueueItemState::Failed
                            | QueueItemState::NotRun
                            | QueueItemState::NeedsReconcile
                    )
                })
            })
    }

    fn view_from_active(&self, active: &crate::batch_export::ActiveBatch) -> ExportTaskView {
        let rows = active
            .batch
            .items
            .iter()
            .map(|item| {
                let ticket = active
                    .tickets
                    .iter()
                    .find(|ticket| ticket.identity() == item.identity());
                let planned = ticket.map(|ticket| ticket.target.as_path());
                let info = ticket.map(|ticket| {
                    (
                        &ticket.variant_id,
                        Some(ticket.snapshot.revision),
                        ticket.revision_token.clone(),
                    )
                });
                batch_row_view(item, planned, info)
            })
            .collect();
        let queue_id = active.queue_id.clone();
        let can_continue = queue_id
            .as_deref()
            .is_some_and(|queue_id| self.can_continue_queue(queue_id));
        ExportTaskView {
            batch_id: Some(active.batch.id),
            queue_id,
            state: if active.batch.done { "done" } else { "active" },
            done: active.batch.done,
            expired: false,
            can_continue,
            paused_reason: None,
            rows,
            ..ExportTaskView::expired(None, None)
        }
        .summarize()
    }

    fn view_from_retired(&self, retired: &crate::batch_export::RetiredBatch) -> ExportTaskView {
        let rows = retired
            .batch
            .items
            .iter()
            .map(|item| {
                let ticket = retired
                    .tickets
                    .iter()
                    .find(|ticket| ticket.identity() == item.identity());
                let planned = ticket.map(|ticket| ticket.target.as_path());
                let info = ticket.map(|ticket| {
                    (
                        &ticket.variant_id,
                        Some(ticket.snapshot.revision),
                        ticket.revision_token.clone(),
                    )
                });
                batch_row_view(item, planned, info)
            })
            .collect();
        let queue_id = retired.queue_id.clone();
        let can_continue = queue_id
            .as_deref()
            .is_some_and(|queue_id| self.can_continue_queue(queue_id));
        let state = if retired.batch.stopped {
            "stopped"
        } else {
            "done"
        };
        ExportTaskView {
            batch_id: Some(retired.batch.id),
            queue_id,
            state,
            done: true,
            expired: false,
            can_continue,
            paused_reason: None,
            rows,
            ..ExportTaskView::expired(None, None)
        }
        .summarize()
    }

    fn view_from_batch_only(batch: &crate::batch_export::ExportBatch) -> ExportTaskView {
        let rows = batch
            .items
            .iter()
            .map(|item| batch_row_view(item, None, None))
            .collect();
        ExportTaskView {
            batch_id: Some(batch.id),
            queue_id: None,
            state: if batch.stopped { "stopped" } else { "done" },
            done: true,
            expired: false,
            can_continue: false,
            paused_reason: None,
            rows,
            ..ExportTaskView::expired(None, None)
        }
        .summarize()
    }

    #[allow(clippy::too_many_lines)]
    fn durable_queue_view(&self, queue_id: &str) -> Option<ExportTaskView> {
        use crate::backup::bundle::migration::{MigrationAccess, access};
        let archive = self.archive_handle()?;
        let record = archive.export_queue(queue_id).ok().flatten()?;
        let paused = match access(&archive, "photo", queue_id) {
            Ok(MigrationAccess::Paused(reason)) => Some(reason),
            _ => None,
        };
        let workspace = self.workspace_snapshot();
        let mut rows = Vec::with_capacity(record.items.len());
        for item in &record.items {
            let planned = item
                .destination
                .clone()
                .unwrap_or_else(|| record.target_dir.join(&item.file_name));
            let published = item.state == QueueItemState::Published;
            let mut published_path = if published {
                Some(planned.to_string_lossy().to_string())
            } else {
                None
            };
            let mut location_confirmed = published && std::fs::symlink_metadata(&planned).is_ok();
            let input_available = if item.row_id.is_some() && item.binding_sha256.is_empty() {
                true
            } else {
                let path = item.source_path.clone().or_else(|| {
                    workspace
                        .as_ref()
                        .and_then(|ws| ws.find(&item.photo_id).map(|entry| entry.path.clone()))
                });
                match path {
                    Some(path) => path.is_file(),
                    None => !item.binding_sha256.is_empty(),
                }
            };
            let (mut resumable, mut note) = if let Some(reason) = &paused {
                if matches!(
                    item.state,
                    QueueItemState::Published | QueueItemState::Skipped
                ) {
                    (false, None)
                } else {
                    (
                        false,
                        Some(format!("迁移已暂停：{reason}，目标授权前不会写入")),
                    )
                }
            } else {
                match item.state {
                    QueueItemState::Pending | QueueItemState::Failed | QueueItemState::NotRun => {
                        if input_available {
                            (
                                true,
                                Some(if item.state == QueueItemState::Failed {
                                    "可继续重试该行".to_string()
                                } else {
                                    "可继续派工".to_string()
                                }),
                            )
                        } else {
                            (false, Some("原片或所需资源当前不可用（离线）".to_string()))
                        }
                    }
                    QueueItemState::NeedsReconcile => (
                        false,
                        Some("发布结果待核对，可只读核对后补记回执".to_string()),
                    ),
                    QueueItemState::Published => (false, None),
                    QueueItemState::Skipped => {
                        (false, Some("预检已跳过；需要时请另发新导出".to_string()))
                    }
                }
            };
            // 重开后先按发布日志投影：成片已核对的待补回执与证据不足的待核对都要准确可见，
            // 不把终态写失败的行显示成可再次派工。
            let mut status = queue_status_label(item.state);
            let mut reason = item.reason.clone();
            if paused.is_none()
                && matches!(
                    item.state,
                    QueueItemState::Pending | QueueItemState::Failed | QueueItemState::NotRun
                )
                && let Some(key) = item.journal_key.as_deref()
                && let Some(journal) = self.publish_journal()
            {
                match inspect_journal_row(&journal, key, Some(&planned)) {
                    JournalRowVerdict::Published { .. } => {
                        status = "receiptPending";
                        reason = Some("queue.publish_receipt_pending".to_string());
                        published_path = Some(planned.to_string_lossy().to_string());
                        location_confirmed = std::fs::symlink_metadata(&planned).is_ok();
                        resumable = true;
                        note = Some("成片已核对，可继续补记发布回执".to_string());
                    }
                    JournalRowVerdict::NeedsReconcile(code) => {
                        status = "receiptPending";
                        reason = Some(code.to_string());
                        resumable = false;
                        note = Some("发布结果待核对，可只读核对后补记回执".to_string());
                    }
                    JournalRowVerdict::NotPublished => {}
                }
            }
            rows.push(ExportTaskRowView {
                row_key: item.identity().to_string(),
                photo_id: item.photo_id.clone(),
                name: Some(item.file_name.clone()),
                file_name: Some(item.file_name.clone()),
                status,
                reason,
                attempt: None,
                retryable: false,
                variant_id: item.variant_id.clone(),
                revision: None,
                revision_token: item.revision_token.clone(),
                published_path,
                planned_path: Some(planned.to_string_lossy().to_string()),
                location_confirmed,
                resumable,
                note,
            });
        }
        let can_continue = paused.is_none() && rows.iter().any(|row| row.resumable);
        Some(
            ExportTaskView {
                batch_id: None,
                queue_id: Some(record.batch_id.clone()),
                state: "durable",
                done: true,
                expired: false,
                can_continue,
                paused_reason: paused.map(str::to_owned),
                rows,
                ..ExportTaskView::expired(None, None)
            }
            .summarize(),
        )
    }

    /// V4-11：按批次或队列身份返回任务视图；原批已超出可查范围时返回过期。
    #[must_use]
    pub fn export_task_view(
        &self,
        batch_id: Option<u64>,
        queue_id: Option<&str>,
    ) -> ExportTaskView {
        if let Some(queue_id) = queue_id {
            if let Ok(slot) = self.batch.lock()
                && let Some(active) = slot
                    .as_ref()
                    .filter(|active| active.queue_id.as_deref() == Some(queue_id))
            {
                return self.view_from_active(active);
            }
            // 持久未完成队列优先：给出逐行可继续性与暂停原因；完成后转由内存批次定位。
            if let Some(view) = self.durable_queue_view(queue_id) {
                return view;
            }
            if let Ok(retired) = self.retired_batch.lock()
                && let Some(retired) = retired
                    .as_ref()
                    .filter(|retired| retired.queue_id.as_deref() == Some(queue_id))
            {
                return self.view_from_retired(retired);
            }
            return ExportTaskView::expired(batch_id, Some(queue_id.to_string()));
        }
        let Some(id) = batch_id else {
            return ExportTaskView::expired(None, None);
        };
        if let Ok(slot) = self.batch.lock()
            && let Some(active) = slot.as_ref().filter(|active| active.id == id)
        {
            return self.view_from_active(active);
        }
        if let Ok(retired) = self.retired_batch.lock()
            && let Some(retired) = retired.as_ref().filter(|retired| retired.batch.id == id)
        {
            return self.view_from_retired(retired);
        }
        if let Some(batch) = self.export_last().filter(|batch| batch.id == id) {
            return Self::view_from_batch_only(&batch);
        }
        ExportTaskView::expired(Some(id), None)
    }

    /// V4-11：由批次或队列身份与稳定行键查出该行已证实的发布位置。
    ///
    /// # Errors
    ///
    /// 原批过期、行不存在、未发布或成片文件已不在该位置。
    pub fn export_row_location(
        &self,
        batch_id: Option<u64>,
        queue_id: Option<&str>,
        row_key: &str,
    ) -> Result<std::path::PathBuf, ServiceError> {
        let view = self.export_task_view(batch_id, queue_id);
        if view.expired {
            return Err(ServiceError::Fault("export.reveal.expired"));
        }
        let row = view
            .rows
            .iter()
            .find(|row| row.row_key == row_key)
            .ok_or(ServiceError::Fault("export.reveal.row"))?;
        if row.status != "published" {
            return Err(ServiceError::Fault("export.reveal.not_published"));
        }
        let text = row
            .published_path
            .as_deref()
            .ok_or(ServiceError::Fault("export.reveal.missing"))?;
        let path = std::path::PathBuf::from(text);
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|_| ServiceError::Fault("export.reveal.missing"))?;
        if !meta.is_file() {
            return Err(ServiceError::Fault("export.reveal.missing"));
        }
        Ok(path)
    }

    /// V4-11：换目录重试前核对目标目录、计划文件名与同名冲突。
    ///
    /// # Errors
    ///
    /// 批次或失败行不存在，或目标目录不可用。
    pub fn export_retry_target_check(
        &self,
        id: u64,
        photo_id: &str,
        target_dir: &std::path::Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let file_name = {
            let from_active = {
                let slot = self
                    .batch
                    .lock()
                    .map_err(|_| ServiceError::Fault("batch.lock"))?;
                slot.as_ref()
                    .filter(|active| active.id == id)
                    .and_then(|active| {
                        active
                            .tickets
                            .iter()
                            .find(|ticket| ticket.identity() == photo_id)
                            .map(|ticket| ticket.file_name.clone())
                    })
            };
            if let Some(name) = from_active {
                name
            } else {
                let retired = self
                    .retired_batch
                    .lock()
                    .map_err(|_| ServiceError::Fault("batch.lock"))?;
                retired
                    .as_ref()
                    .filter(|retired| retired.batch.id == id)
                    .and_then(|retired| {
                        retired
                            .tickets
                            .iter()
                            .find(|ticket| ticket.identity() == photo_id)
                            .map(|ticket| ticket.file_name.clone())
                    })
                    .ok_or(ServiceError::Stale("batch"))?
            }
        };
        if !target_dir.is_dir() {
            return Err(ServiceError::Fault("target_directory"));
        }
        let target = target_dir.join(&file_name);
        let exists = target.symlink_metadata().is_ok();
        Ok(serde_json::json!({
            "target": target.to_string_lossy(),
            "fileName": file_name,
            "exists": exists,
            "ready": !exists,
        }))
    }
}
