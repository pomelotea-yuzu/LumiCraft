//! Service-owned export confirmation and on-demand row previews.

use std::path::Path;
use std::sync::Arc;

use lumicraft_core::{EditDocument, PixelRegion, RenderTarget};
use lumicraft_io::{EncodeSpec, OutputColor, Srgb8};
use serde::Serialize;

use crate::archive::{Lookup, SourceBinding};
use crate::batch_export::{
    BatchExportRequest, BatchStart, ExportScope, OutputSize, allocate_named, strict_scope_ids,
    verify_current_identity,
};
use crate::export_finish::{FrozenOutput, OutputOptions};
use crate::export_manifest::ManifestRow;
use crate::{EditorService, OutputFormat, ServiceError, Session, lock};

#[derive(Debug)]
pub(crate) struct PreparedExport {
    id: u64,
    request: BatchExportRequest,
    output: Arc<FrozenOutput>,
    rows: Vec<ExportReviewRow>,
    named_set: Option<NamedExportSet>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NamedExportSet {
    pub set_id: String,
    pub revision: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReviewRow {
    pub(crate) photo_id: String,
    name: String,
    pub(crate) file_name: String,
    pub(crate) dimensions: Option<(u32, u32)>,
    pub(crate) reason: Option<String>,
    pub revision: Option<u64>,
    #[serde(skip)]
    pub(crate) revision_token: Option<String>,
    /// V4-11：写入路径（目标目录 + 计划文件名，或单张指定文件）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    /// V4-11：该行实际取用的版本与来源种类，供逐张核对显示。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// V4-11：相对上次已展示计划是否发生变化。
    pub changed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub change: Option<String>,
    /// V4-11：本次核对中该行是否被明确排除。
    pub excluded: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportReview {
    id: u64,
    rows: Vec<ExportReviewRow>,
}

pub struct ExportPreview {
    pub pixels: Srgb8,
    pub dimensions: (u32, u32),
    pub color: OutputColor,
    pub edr_pixels: Option<crate::edr_view::EdrPixels>,
}

#[derive(serde::Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PreviewView {
    #[serde(default)]
    pub clip: bool,
    pub region: Option<[u32; 4]>,
    pub edr_headroom: Option<f32>,
}

pub(crate) struct PreviewFinish<'a> {
    pub output: &'a FrozenOutput,
    pub view: PreviewView,
    pub extent: (u32, u32),
    pub edr_pixels: &'a mut Option<crate::edr_view::EdrPixels>,
}

type NamedRowSource = (
    Arc<Session>,
    EditDocument,
    u64,
    SourceBinding,
    Option<String>,
);

impl EditorService {
    /// Resolve exact names and dimensions for the displayed confirmation.
    ///
    /// # Errors
    ///
    /// Stale manifest, invalid output options, or an unusable target directory.
    #[allow(
        clippy::too_many_lines,
        reason = "bind each displayed preflight row in one pass"
    )]
    pub fn prepare_output_review(
        &self,
        req: &BatchExportRequest,
        options: &OutputOptions,
        named_set: Option<&NamedExportSet>,
    ) -> Result<ExportReview, ServiceError> {
        // V3-19：HDR 成片只从修图工作区单张出片；选片/组图的多行清单不得提交 HDR。
        if req.format.is_hdr() {
            if named_set.is_some() || !matches!(req.scope, ExportScope::Current) {
                return Err(ServiceError::Fault("export.hdr.single_only"));
            }
            if !lumicraft_io::encoder_available(req.format.encode_format()) {
                return Err(ServiceError::Fault("export.hdr.unavailable"));
            }
        }
        let set = named_set.map(|named| self.export_set(named)).transpose()?;
        let manifest_entries = if set.is_some() {
            None
        } else {
            self.manifest_scope_entries(req)?
        };
        let entries = if let Some(set) = &set {
            set.members.iter().map(Self::set_workspace_entry).collect()
        } else if let Some(entries) = &manifest_entries {
            entries.clone()
        } else {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            let ids = strict_scope_ids(&group, &req.current_photo_id, &req.scope)?;
            if group.id != req.workspace_id
                || state.activation_id != req.activation_id
                || state.ledger.as_ref().is_none_or(|ledger| {
                    ledger.has_draft() || ledger.revision() != req.base_revision
                })
            {
                return Err(ServiceError::Stale("export.current"));
            }
            if matches!(req.scope, ExportScope::Current) {
                verify_current_identity(req, &group, &state)?;
            }
            ids.iter()
                .map(|id| {
                    group
                        .find(id)
                        .cloned()
                        .ok_or(ServiceError::Stale("workspace.photo"))
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        let id = {
            let mut review = lock(&self.output_review)?;
            let id = self
                .batch_seq
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *review = (id, None);
            id
        };
        let output = Arc::new(FrozenOutput::freeze(options, req.format)?);
        if !req.target_dir.is_dir() {
            return Err(ServiceError::Fault("target_directory"));
        }
        if req
            .privacy
            .as_ref()
            .is_some_and(|privacy| !privacy.keep.is_empty())
            && !lumicraft_io::capability(req.format.encode_format()).exif_write
        {
            return Err(ServiceError::Fault("export.privacy.unsupported"));
        }
        let names = allocate_named(&entries, req.format.extension(), req.naming.as_ref());
        let mut rows = Vec::with_capacity(entries.len());
        for (entry, file_name) in entries.iter().zip(names) {
            if lock(&self.output_review)?.0 != id {
                return Err(ServiceError::Stale("export.review"));
            }
            let single_target = matches!(req.scope, ExportScope::Current)
                .then_some(req.target_file.as_deref())
                .flatten();
            let file_name = single_target
                .and_then(Path::file_name)
                .and_then(std::ffi::OsStr::to_str)
                .map_or(file_name, str::to_owned);
            let target =
                single_target.map_or_else(|| req.target_dir.join(&file_name), Path::to_path_buf);
            let resolved = if let Some(set) = &set {
                self.export_set_row(set, &entry.photo_id).map(
                    |(session, document, revision, _, token)| (session, document, revision, token),
                )
            } else {
                self.export_row(req.manifest_id, &entry.photo_id, req.base_revision)
            }
            .and_then(|(session, document, revision, token)| {
                let snapshot =
                    lumicraft_io::snapshot_with_document(session.source(), &document, revision);
                // V3-19：HDR 目标要求该版本带有效 HDR 解释；受阻修订不能据旁路效果出片。
                if document.hdr.is_some()
                    && (set.is_some() || !matches!(req.scope, ExportScope::Current))
                {
                    return Err(ServiceError::Fault("export.hdr.single_only"));
                }
                if document
                    .hdr
                    .as_ref()
                    .is_some_and(lumicraft_core::HdrSegment::is_blocked)
                {
                    return Err(ServiceError::Fault("export.hdr.blocked"));
                }
                if req.format.is_hdr() {
                    let hdr = document
                        .hdr
                        .as_ref()
                        .ok_or(ServiceError::Fault("export.hdr.not_hdr"))?;
                    if hdr.is_blocked() {
                        return Err(ServiceError::Fault("export.hdr.blocked"));
                    }
                    hdr.validate()
                        .map_err(|_| ServiceError::Fault("export.hdr.invalid"))?;
                }
                let (_, dimensions) = req.size.resolve(&snapshot, session.source(), req.format)?;
                output.validate_extent(dimensions)?;
                self.check_export_dependencies(session.source(), &document, &snapshot)?;
                Ok((dimensions, revision, token))
            });
            let (variant_id, variant_name, kind) =
                self.review_row_meta(req, &entry.photo_id, set.as_ref());
            rows.push(ExportReviewRow {
                photo_id: entry.photo_id.clone(),
                name: entry.name.clone(),
                file_name,
                target: Some(target.to_string_lossy().to_string()),
                reason: match &resolved {
                    Err(error) => Some(error.stable_code()),
                    Ok(_) if target.symlink_metadata().is_ok() => {
                        Some("export.target_exists".into())
                    }
                    Ok(_) => None,
                },
                dimensions: resolved.as_ref().ok().map(|(extent, _, _)| *extent),
                revision: resolved.as_ref().ok().map(|(_, revision, _)| *revision),
                revision_token: resolved.ok().and_then(|(_, _, token)| token),
                variant_id,
                variant_name,
                kind,
                changed: false,
                change: None,
                excluded: false,
            });
        }
        let mut review = lock(&self.output_review)?;
        if review.0 != id {
            return Err(ServiceError::Stale("export.review"));
        }
        review.1 = Some(PreparedExport {
            id,
            request: req.clone(),
            output,
            rows: rows.clone(),
            named_set: named_set.cloned(),
        });
        Ok(ExportReview { id, rows })
    }

    /// Accept a prepared desktop export. An already consumed confirmation cannot be replayed.
    ///
    /// # Errors
    ///
    /// The confirmation or a confirmed row changed, or the batch could not be durably accepted.
    pub fn accept_output_review(
        &self,
        req: &BatchExportRequest,
        id: u64,
    ) -> Result<BatchStart, ServiceError> {
        let review = {
            let mut state = lock(&self.output_review)?;
            if state
                .1
                .as_ref()
                .is_none_or(|review| review.id != id || review.request != *req)
            {
                return Err(ServiceError::Stale("export.review"));
            }
            state.1.take().ok_or(ServiceError::Stale("export.review"))?
        };
        let result = if let Some(named) = &review.named_set {
            self.begin_named_output(req, named, &review.output, &review.rows)
        } else {
            self.export_begin_inner(req, Some(&review.output), Some(&review.rows))
        };
        if !matches!(result, Ok(BatchStart::Accepted(_))) {
            let mut state = lock(&self.output_review)?;
            if state.0 == id && state.1.is_none() {
                state.1 = Some(review);
            }
        }
        result
    }

    fn export_set(
        &self,
        named: &NamedExportSet,
    ) -> Result<crate::archive::PhotoSetRecord, ServiceError> {
        self.archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?
            .load_photo_set(&named.set_id)?
            .filter(|set| set.revision == named.revision)
            .ok_or(ServiceError::Stale("export.photo_set"))
    }

    fn set_workspace_entry(
        member: &crate::archive::PhotoSetMemberRecord,
    ) -> crate::workspace::WorkspaceEntry {
        crate::workspace::WorkspaceEntry {
            photo_id: member.member_id.clone(),
            name: member.display_name.clone(),
            path: member.path.clone(),
            failure: None,
            expected_binding: member.expected_binding(),
            verified_binding: None,
            member_id: None,
            rel_path: member.rel_path.clone(),
        }
    }

    fn export_set_row(
        &self,
        set: &crate::archive::PhotoSetRecord,
        photo_id: &str,
    ) -> Result<NamedRowSource, ServiceError> {
        let member = set
            .members
            .iter()
            .find(|member| member.member_id == photo_id)
            .ok_or(ServiceError::Stale("export.photo_set_member"))?;
        let binding = member
            .expected_binding()
            .ok_or(ServiceError::Fault("source.unavailable"))?;
        let mut prepared = self.prepare_source_expected(&member.path, Some(&binding))?;
        let (document, revision, token) = if member.variant_id.is_empty() {
            (EditDocument::baseline(), 0, None)
        } else {
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            match archive.lookup_variant(
                &binding,
                Some(&member.variant_id),
                prepared.info.source_kind,
                prepared.info.effective_size,
                true,
            )? {
                Lookup::Matched(record) if record.variant_id == member.variant_id => (
                    record.document,
                    record.revision,
                    Some(record.revision_token),
                ),
                _ => return Err(ServiceError::Stale("export.photo_set_variant")),
            }
        };
        Arc::get_mut(&mut prepared.session)
            .ok_or(ServiceError::Fault("export.source_shared"))?
            .set_input_profile(document.input_profile);
        Ok((prepared.session, document, revision, binding, token))
    }

    #[allow(
        clippy::too_many_lines,
        reason = "prepare, validate and durably install the named set as one admission"
    )]
    fn begin_named_output(
        &self,
        req: &BatchExportRequest,
        named: &NamedExportSet,
        output: &Arc<FrozenOutput>,
        rows: &[ExportReviewRow],
    ) -> Result<BatchStart, ServiceError> {
        use crate::batch_export::{
            ActiveBatch, BatchItem, BatchItemState, ExportBatch, failed_ticket,
        };
        use crate::export_queue::{ExportRowInput, TicketOutput};
        use std::sync::atomic::{AtomicBool, Ordering};
        self.require_exit_admission()?;
        let set = self.export_set(named)?;
        if rows.len() != set.members.len() || !req.target_dir.is_dir() {
            return Err(ServiceError::Stale("export.photo_set"));
        }
        let mut tickets = Vec::with_capacity(rows.len());
        for (row, member) in rows.iter().zip(&set.members) {
            if row.photo_id != member.member_id {
                return Err(ServiceError::Stale("export.photo_set"));
            }
            if let Some(reason) = &row.reason {
                tickets.push(failed_ticket(
                    &Self::set_workspace_entry(member),
                    req,
                    row.file_name.clone(),
                    reason.clone(),
                ));
                continue;
            }
            let (session, document, revision, binding, token) = self
                .export_set_row(&set, &row.photo_id)
                .map_err(|_| ServiceError::Stale("export.review_changed"))?;
            let snapshot =
                lumicraft_io::snapshot_with_document(session.source(), &document, revision);
            let target = req.target_dir.join(&row.file_name);
            if target.symlink_metadata().is_ok()
                || row.revision != Some(revision)
                || row.revision_token != token
            {
                return Err(ServiceError::Stale("export.review_changed"));
            }
            let ticket = self.compile_export_row(
                ExportRowInput {
                    photo_id: row.photo_id.clone(),
                    row_id: None,
                    source: session.source().clone(),
                    binding,
                    variant_id: (!member.variant_id.is_empty()).then(|| member.variant_id.clone()),
                    revision_token: token,
                    document,
                    snapshot,
                },
                TicketOutput {
                    format: req.format,
                    size: req.size,
                    target,
                    output: Some(Arc::clone(output)),
                    privacy: req.privacy.clone().unwrap_or_default(),
                },
            )?;
            if ticket.dimensions != row.dimensions {
                return Err(ServiceError::Stale("export.review_changed"));
            }
            tickets.push(ticket);
        }
        if !tickets
            .iter()
            .any(|ticket| ticket.prepare_failure.is_none())
        {
            return Err(ServiceError::Fault("export.empty"));
        }
        let id = self.batch_seq.fetch_add(1, Ordering::SeqCst);
        let batch = ExportBatch {
            id,
            done: false,
            stopped: false,
            format: req.format,
            size: req.size,
            items: tickets
                .iter()
                .map(|ticket| BatchItem {
                    photo_id: ticket.photo_id.clone(),
                    row_id: ticket.row_id.clone(),
                    state: ticket.prepare_failure.as_ref().map_or(
                        BatchItemState::Pending,
                        |reason| BatchItemState::Failed {
                            reason: reason.clone(),
                            retryable: false,
                            attempt: 0,
                        },
                    ),
                })
                .collect(),
        };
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
        Ok(BatchStart::Accepted(batch))
    }

    fn check_export_dependencies(
        &self,
        source: &crate::SourceRef,
        document: &EditDocument,
        snapshot: &lumicraft_core::ImagingSnapshot,
    ) -> Result<(), ServiceError> {
        let snapshot = self.capture_external(snapshot);
        let _inputs = self.prepare_external(&snapshot.external_refs)?;
        let _lut = self.prepare_local_lut(&snapshot)?;
        let person = crate::person::resolve_person_attachment(self, &snapshot)?;
        let _skin = crate::skin::resolve_skin_attachment(
            self,
            &snapshot,
            document.skin.as_ref(),
            person.as_ref(),
        )?;
        let _warp = crate::warp::resolve_warp_attachment(
            self,
            &snapshot,
            document.warp.as_ref(),
            person.as_ref(),
        )?;
        let _makeup = crate::makeup::resolve_makeup_attachment(
            self,
            &snapshot,
            document.makeup.as_ref(),
            person.as_ref(),
        )?;
        let auto = crate::auto_mask::resolve_auto_attachments(self, &snapshot)?;
        let bindings = auto
            .as_ref()
            .map_or(&[][..], |attachment| attachment.bindings.as_slice());
        let _composition =
            self.resolve_composition_binding(&snapshot, bindings, source.effective_size)?;
        let _lens = self.resolve_lens_attachment(&snapshot)?;
        // V3-21：自动景深的 v2 深度对象须随预检解析；缺对象 fail closed 并标出受影响行。
        let _photo_blur_depth = self.resolve_photo_blur_depth(&snapshot)?;
        let ranges = crate::manual_mask_range::resolve_range_bindings(
            self,
            &snapshot,
            source.effective_size,
        )?;
        lumicraft_core::binding_from_segment_ranges(snapshot.portrait.as_ref(), &ranges)
            .map_err(|_| ServiceError::Fault("portrait.range_missing"))?;
        // V3-25：生成对象随预检解析；缺件/损坏按行受阻并指出原因。
        let _generative = self.resolve_generative_binding(&snapshot)?;
        Ok(())
    }

    fn export_row(
        &self,
        manifest_id: Option<u64>,
        photo_id: &str,
        base_revision: u64,
    ) -> Result<(Arc<Session>, EditDocument, u64, Option<String>), ServiceError> {
        let manifest_row: Option<(ManifestRow, SourceBinding)> = if let Some(id) = manifest_id {
            let guard = lock(&self.manifest)?;
            let manifest = guard
                .current
                .as_ref()
                .filter(|manifest| {
                    manifest.manifest_id == id && manifest.base_revision == base_revision
                })
                .ok_or(ServiceError::Stale("manifest.id"))?;
            let index = manifest
                .rows
                .iter()
                .position(|row| row.photo_id == photo_id)
                .ok_or(ServiceError::Stale("manifest.row"))?;
            let row = &manifest.rows[index];
            let binding =
                guard
                    .bindings
                    .get(index)
                    .and_then(Clone::clone)
                    .ok_or(ServiceError::Fault(
                        row.reason.unwrap_or("source.unavailable"),
                    ))?;
            Some((row.clone(), binding))
        } else {
            None
        };
        {
            let state = lock(&self.state)?;
            if state
                .workspace
                .as_ref()
                .and_then(|group| group.current.as_deref())
                == Some(photo_id)
                && manifest_row
                    .as_ref()
                    .is_none_or(|(row, _)| row.kind == "currentConfirmed")
            {
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.has_draft() || ledger.revision() != base_revision {
                    return Err(ServiceError::Stale("export.current"));
                }
                let session = state.session.clone().ok_or(ServiceError::NoSession)?;
                return Ok((
                    session,
                    ledger.confirmed().clone(),
                    ledger.revision(),
                    state.variant.as_ref().map(|v| v.revision_token.clone()),
                ));
            }
        }
        let (row, binding) = manifest_row.ok_or(ServiceError::Stale("manifest.row"))?;
        if let Some(reason) = row.reason {
            return Err(ServiceError::Fault(reason));
        }
        let mut prepared = self.prepare_source_expected(&binding.canonical_path, Some(&binding))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let document = match archive.lookup_variant(
            &binding,
            row.variant_id.as_deref(),
            prepared.info.source_kind,
            prepared.info.effective_size,
            true,
        )? {
            Lookup::Matched(record)
                if row.revision_token.as_deref() == Some(&record.revision_token) =>
            {
                record.document
            }
            Lookup::Clean if row.kind == "noRecord" => EditDocument::baseline(),
            _ => return Err(ServiceError::Stale("manifest.revision")),
        };
        Arc::get_mut(&mut prepared.session)
            .ok_or(ServiceError::Fault("export.source_shared"))?
            .set_input_profile(document.input_profile);
        Ok((
            prepared.session,
            document,
            row.revision,
            row.revision_token.clone(),
        ))
    }

    /// V4-11：清单来源为选片纯浏览或命名组图时，按清单核对当前状态并给出有序条目；
    /// 编辑器来源返回 `None`，继续走原有的会话／账本校验。
    #[allow(
        clippy::too_many_lines,
        reason = "按来源核对工作区绑定代次或组修订后还原有序条目"
    )]
    fn manifest_scope_entries(
        &self,
        req: &BatchExportRequest,
    ) -> Result<Option<Vec<crate::workspace::WorkspaceEntry>>, ServiceError> {
        let Some(manifest_id) = req.manifest_id else {
            return Ok(None);
        };
        let manifest = {
            let guard = lock(&self.manifest)?;
            guard
                .current
                .as_ref()
                .filter(|m| m.manifest_id == manifest_id)
                .cloned()
                .ok_or(ServiceError::Stale("manifest.id"))?
        };
        match manifest.source {
            "culling" => {
                let ExportScope::Culling {
                    ordered_ids,
                    binding_generation,
                } = &req.scope
                else {
                    return Err(ServiceError::Stale("manifest.scope"));
                };
                if Some(*binding_generation) != manifest.binding_generation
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
                Ok(Some(entries))
            }
            "photoSet" => {
                let ExportScope::PhotoSet { set_id, revision } = &req.scope else {
                    return Err(ServiceError::Stale("manifest.scope"));
                };
                if Some(set_id.as_str()) != manifest.photo_set_id.as_deref()
                    || Some(*revision) != manifest.photo_set_revision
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
                let entries: Vec<crate::workspace::WorkspaceEntry> = set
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
                Ok(Some(entries))
            }
            _ => Ok(None),
        }
    }

    /// V4-11：返回每行取用的版本与来源种类，供预检回执与逐张核对显示。
    fn review_row_meta(
        &self,
        req: &BatchExportRequest,
        photo_id: &str,
        set: Option<&crate::archive::PhotoSetRecord>,
    ) -> (Option<String>, Option<String>, Option<String>) {
        if matches!(req.scope, ExportScope::Current) && set.is_none() {
            return (
                req.variant_id.clone(),
                None,
                Some("currentConfirmed".to_string()),
            );
        }
        if let Some(set) = set
            && let Some(member) = set.members.iter().find(|m| m.member_id == photo_id)
        {
            if member.variant_id.is_empty() {
                return (None, None, Some("noRecord".to_string()));
            }
            return (
                Some(member.variant_id.clone()),
                None,
                Some("archiveConfirmed".to_string()),
            );
        }
        if let Some(id) = req.manifest_id
            && let Ok(guard) = lock(&self.manifest)
            && let Some(manifest) = guard.current.as_ref().filter(|m| m.manifest_id == id)
            && let Some(row) = manifest.row(photo_id)
        {
            return (
                row.variant_id.clone(),
                row.variant_name.clone(),
                Some(row.kind.to_string()),
            );
        }
        (None, None, None)
    }

    /// Render a selected confirmation row without changing the editor session.
    ///
    /// # Errors
    ///
    /// The row, options, render budget, or viewport do not support the request.
    #[allow(clippy::too_many_arguments)]
    pub fn preview_output_row(
        &self,
        manifest_id: Option<u64>,
        photo_id: &str,
        revision: u64,
        size: OutputSize,
        options: &OutputOptions,
        view: PreviewView,
        named_set: Option<&NamedExportSet>,
    ) -> Result<ExportPreview, ServiceError> {
        let (session, document, revision) = if let Some(named) = named_set {
            let (session, document, revision, _, _) =
                self.export_set_row(&self.export_set(named)?, photo_id)?;
            (session, document, revision)
        } else {
            let (session, document, revision, _) =
                self.export_row(manifest_id, photo_id, revision)?;
            (session, document, revision)
        };
        let format = OutputFormat::from_encode_format(options.encode.format);
        if format.is_hdr()
            && (named_set.is_some() || manifest_id.is_some() || document.hdr.is_none())
        {
            return Err(ServiceError::Fault("export.hdr.single_only"));
        }
        let output = FrozenOutput::freeze(options, format)?;
        let snapshot = lumicraft_io::snapshot_with_document(session.source(), &document, revision);
        let (exact, extent) = size.resolve(&snapshot, session.source(), format)?;
        output.validate_extent(extent)?;
        let target = if view.region.is_some() {
            exact
        } else {
            // An overview uses the window-scale image. The explicit pixel view uses the exact plan.
            let fitted = lumicraft_core::target_extent(
                extent,
                &RenderTarget::Fit {
                    width: 960,
                    height: 960,
                },
            );
            if fitted == extent {
                exact
            } else {
                let (_, crop) =
                    OutputSize::Original.resolve(&snapshot, session.source(), OutputFormat::Png)?;
                RenderTarget::Scaled {
                    region: PixelRegion {
                        x: 0,
                        y: 0,
                        width: crop.0,
                        height: crop.1,
                    },
                    width: fitted.0,
                    height: fitted.1,
                }
            }
        };
        let mut edr_pixels = None;
        let pixels = self.render_document_preview(
            &session,
            &document,
            revision,
            target,
            &[],
            Some(&output.encode),
            Some(PreviewFinish {
                output: &output,
                view,
                extent,
                edr_pixels: &mut edr_pixels,
            }),
        )?;
        Ok(ExportPreview {
            pixels,
            dimensions: extent,
            color: output.encode.color,
            edr_pixels,
        })
    }
}

pub(crate) fn apply_preview_finish(
    service: &EditorService,
    mut image: lumicraft_core::WorkingImage,
    finish: &mut PreviewFinish<'_>,
    spec: EncodeSpec,
    hdr: bool,
) -> Result<Srgb8, ServiceError> {
    let actual = (image.width(), image.height());
    let format = OutputFormat::from_encode_format(spec.format);
    let target = hdr.then(|| crate::export_finish::hdr_target(format, spec.color));
    finish.output.finish(&mut image, actual, 0, target)?;
    if let Some([x, y, w, h]) = finish.view.region {
        let width = w.min(finish.extent.0).clamp(1, 1200);
        let height = h.min(finish.extent.1).clamp(1, 1200);
        image = lumicraft_core::execute(
            &image,
            &RenderTarget::Region(PixelRegion {
                x: x.min(finish.extent.0 - width),
                y: y.min(finish.extent.1 - height),
                width,
                height,
            }),
            1200 * 1200,
        )?;
    }
    if format.is_hdr() {
        if !finish.view.clip {
            *finish.edr_pixels = finish
                .view
                .edr_headroom
                .and_then(|headroom| service.edr_pixels(&image, headroom));
        }
        lumicraft_io::map_hdr_output(&mut image, lumicraft_io::HdrOutput::Sdr(spec.color));
    }
    let mut result = crate::export_exec::quantize_8bit(
        &image,
        OutputFormat::from_encode_format(spec.format),
        Some(&spec),
    );
    if finish.view.clip {
        crate::export_finish::mark_clipping(&image, spec, &mut result);
    }
    Ok(result)
}
