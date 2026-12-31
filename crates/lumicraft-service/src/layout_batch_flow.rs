//! V4-20 任务5 · 逐张套版草稿的服务编排。
//!
//! 从单框个人模板与有序来源范围（选片范围或命名组图确认后的待放栏）建立并持久套版草稿：
//! - 只接受恰有一个可填照片框、且不含照片引用的模板；
//! - 按确认的实际文件、修法与顺序解析确切绑定，稳定行 ID 与照片身份分离；
//! - 同一文件两个修法、不同目录同名文件各占一行；失联/未验行保留原因不阻止草稿保存；
//! - 草稿冻结模板修订与模板快照，之后改模板或改组序，重开草稿仍使用原确认输入。

#![allow(clippy::missing_errors_doc)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{LayoutBatchDraft, PendingPhoto};

use crate::EditorService;
use crate::archive::{Archive, ArchiveError, LayoutAssetKind};
use crate::error::ServiceError;

/// 稳定草稿 ID：时间纳秒 + 单调序列，只增不复用。
#[must_use]
pub fn new_batch_draft_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("lb{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

fn batch_archive_error(error: ArchiveError) -> ServiceError {
    match error {
        ArchiveError::Write("layout_batch.stale" | "layout_batch.missing") => {
            ServiceError::Stale("layout_batch.stale")
        }
        other => ServiceError::Archive(other),
    }
}

impl EditorService {
    fn batch_archive(&self) -> Result<Arc<Archive>, ServiceError> {
        self.archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))
    }

    /// V4-20 任务5 · 从单框模板与有序来源建立持久套版草稿。
    ///
    /// `photos` 为确认范围的有序条目（选片范围或命名组图确认后的待放栏投影）。
    /// 模板必须恰有一个可填照片框且已清理照片引用；逐行按确切文件与修法解析绑定，
    /// 失联或未验行保留稳定原因，不阻止草稿保存。
    ///
    /// # Errors
    /// 无存档、模板不存在/类型不符/修订过期/仍含照片引用/不是单框模板、存档失败时返回稳定错误。
    pub fn layout_batch_create(
        &self,
        template_id: &str,
        expected_template_revision: u64,
        scope: &str,
        photos: &[PendingPhoto],
    ) -> Result<LayoutBatchDraft, ServiceError> {
        let archive = self.batch_archive()?;
        let template = archive
            .load_layout_asset(template_id)
            .map_err(|_| ServiceError::Fault("layout.template_load"))?
            .ok_or(ServiceError::Fault("layout.template_missing"))?;
        if template.kind != LayoutAssetKind::Template {
            return Err(ServiceError::Fault("layout.not_template"));
        }
        if template.revision != expected_template_revision {
            return Err(ServiceError::Stale("layout_batch.template_changed"));
        }
        if lumicraft_core::template_has_photo_refs(&template.document) {
            return Err(ServiceError::Fault("layout.template_needs_cleanup"));
        }
        if lumicraft_core::fillable_frame_count(&template.document) != 1 {
            return Err(ServiceError::Fault("layout_batch.template_frames"));
        }
        let mut draft = LayoutBatchDraft::new(
            new_batch_draft_id(),
            template_id.to_string(),
            template.revision,
            scope.to_string(),
        );
        // 冻结模板确认修订快照：模板后续更新不影响既有草稿。
        draft.template_snapshot = Some(template.document);
        for photo in photos {
            let mut reason: Option<String> = None;
            let binding = if photo.verified {
                match self.resolve_pending_entry(&archive, photo) {
                    Ok(binding) => Some(binding),
                    Err(error) => {
                        reason = Some(error.stable_code());
                        None
                    }
                }
            } else {
                reason = Some(if photo.unavailable_reason.is_empty() {
                    "pending.unverified".to_string()
                } else {
                    photo.unavailable_reason.clone()
                });
                None
            };
            let row_id = draft.add_from_pending(photo, binding);
            if let Some(reason) = reason
                && let Some(row) = draft.row_mut(&row_id)
            {
                row.mark_unusable(reason);
            }
        }
        archive
            .create_layout_batch_draft(&mut draft)
            .map_err(batch_archive_error)?;
        Ok(draft)
    }

    /// V4-20 任务5 · 读取套版草稿：按原确认输入原样返回（不重新解析组序或模板）。
    ///
    /// # Errors
    /// 无存档、草稿不存在或正文损坏时返回稳定错误。
    pub fn layout_batch_open(&self, draft_id: &str) -> Result<LayoutBatchDraft, ServiceError> {
        let archive = self.batch_archive()?;
        archive
            .load_layout_batch_draft(draft_id)
            .map_err(batch_archive_error)?
            .ok_or(ServiceError::Fault("layout_batch.missing"))
    }

    /// V4-20 任务5 · 列出已保存的套版草稿（最近更新在前）。
    ///
    /// # Errors
    /// 无存档或存档读取失败时返回稳定错误。
    pub fn layout_batch_list(&self) -> Result<Vec<LayoutBatchDraft>, ServiceError> {
        let archive = self.batch_archive()?;
        archive
            .list_layout_batch_drafts()
            .map_err(batch_archive_error)
    }

    /// V4-20 任务5 · 按期望修订保存套版草稿（行设置/排除等单步修改后回写）。
    ///
    /// # Errors
    /// 无存档、草稿不存在、期望修订过期或写盘失败时返回稳定错误。
    pub fn layout_batch_save(
        &self,
        mut draft: LayoutBatchDraft,
        expected_revision: u64,
    ) -> Result<LayoutBatchDraft, ServiceError> {
        let archive = self.batch_archive()?;
        if draft.revision == 0 {
            draft.revision = expected_revision;
        }
        archive
            .save_layout_batch_draft(&mut draft, expected_revision)
            .map_err(batch_archive_error)?;
        Ok(draft)
    }

    /// V4-20 任务5 · 删除套版草稿（按期望修订条件删除）。
    ///
    /// # Errors
    /// 无存档、修订过期或写盘失败时返回稳定错误。
    pub fn layout_batch_delete(
        &self,
        draft_id: &str,
        expected_revision: u64,
    ) -> Result<bool, ServiceError> {
        let archive = self.batch_archive()?;
        let deleted = archive
            .delete_layout_batch_draft(draft_id, expected_revision)
            .map_err(batch_archive_error)?;
        if !deleted {
            return Err(ServiceError::Stale("layout_batch.stale"));
        }
        Ok(true)
    }
}

/// V4-20 任务6 · 单行编辑：取景微调、题签覆盖与排除/恢复（各自一次保存）。
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct BatchRowEdit {
    /// 逐行取景微调；`clear_framing` 为真时恢复模板默认取景。
    pub framing: Option<lumicraft_core::FrameFraming>,
    pub clear_framing: bool,
    /// 题签字段手动覆盖（类别 + 文本）。
    pub caption_override: Option<BatchCaptionOverride>,
    /// 清除某题签字段的手动覆盖。
    pub clear_caption_kind: Option<String>,
    /// 排除（true）或恢复（false）该行。
    pub excluded: Option<bool>,
}

/// 单行题签覆盖输入。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BatchCaptionOverride {
    pub kind: String,
    pub text: String,
}

fn parse_caption_kind(kind: &str) -> Option<lumicraft_core::ExifFieldKind> {
    use lumicraft_core::ExifFieldKind;
    match kind.trim().to_ascii_lowercase().as_str() {
        "camera" => Some(ExifFieldKind::Camera),
        "lens" => Some(ExifFieldKind::Lens),
        "focal" | "focallength" => Some(ExifFieldKind::FocalLength),
        "aperture" => Some(ExifFieldKind::Aperture),
        "shutter" => Some(ExifFieldKind::Shutter),
        "iso" => Some(ExifFieldKind::Iso),
        "date" => Some(ExifFieldKind::Date),
        _ => None,
    }
}

impl EditorService {
    fn load_batch_draft_checked(
        archive: &Archive,
        draft_id: &str,
        expected_revision: u64,
    ) -> Result<LayoutBatchDraft, ServiceError> {
        let draft = archive
            .load_layout_batch_draft(draft_id)
            .map_err(batch_archive_error)?
            .ok_or(ServiceError::Fault("layout_batch.missing"))?;
        if draft.revision != expected_revision {
            return Err(ServiceError::Stale("layout_batch.stale"));
        }
        Ok(draft)
    }

    /// V4-20 任务6 · 单行编辑：取景微调、题签覆盖、排除/恢复（保留该行其余设置）。
    ///
    /// # Errors
    /// 无存档、草稿/行不存在、期望修订过期、取景越界或写盘失败时返回稳定错误。
    pub fn layout_batch_edit_row(
        &self,
        draft_id: &str,
        expected_revision: u64,
        row_id: &str,
        edit: &BatchRowEdit,
    ) -> Result<LayoutBatchDraft, ServiceError> {
        let archive = self.batch_archive()?;
        let mut draft = Self::load_batch_draft_checked(&archive, draft_id, expected_revision)?;
        if draft.row(row_id).is_none() {
            return Err(ServiceError::Fault("layout_batch.no_row"));
        }
        if let Some(framing) = edit.framing
            && !framing.is_valid()
        {
            return Err(ServiceError::Fault("layout_batch.framing"));
        }
        {
            let row = draft
                .row_mut(row_id)
                .ok_or(ServiceError::Fault("layout_batch.no_row"))?;
            if edit.clear_framing {
                row.framing = None;
            } else if let Some(framing) = edit.framing {
                row.framing = Some(framing);
            }
            if let Some(over) = &edit.caption_override {
                let kind = over.kind.trim().to_ascii_lowercase();
                if parse_caption_kind(&kind).is_none() {
                    return Err(ServiceError::Fault("layout_batch.caption_kind"));
                }
                if let Some(position) = row
                    .caption_overrides
                    .iter()
                    .position(|(existing, _)| existing.eq_ignore_ascii_case(&kind))
                {
                    row.caption_overrides[position].1.clone_from(&over.text);
                } else {
                    row.caption_overrides.push((kind, over.text.clone()));
                }
            }
            if let Some(kind) = &edit.clear_caption_kind {
                row.caption_overrides
                    .retain(|(existing, _)| !existing.eq_ignore_ascii_case(kind.trim()));
            }
        }
        if let Some(excluded) = edit.excluded {
            if excluded {
                draft.exclude(row_id);
            } else {
                draft.restore(row_id);
            }
        }
        archive
            .save_layout_batch_draft(&mut draft, expected_revision)
            .map_err(batch_archive_error)?;
        Ok(draft)
    }

    /// 重新解析该行来源（重试）：按原确认文件/修法重建绑定与可用状态。
    fn retry_batch_row_resolution(
        &self,
        archive: &Arc<Archive>,
        draft: &mut LayoutBatchDraft,
        row_id: &str,
    ) -> Result<(), ServiceError> {
        let row = draft
            .row(row_id)
            .cloned()
            .ok_or(ServiceError::Fault("layout_batch.no_row"))?;
        let photo = PendingPhoto {
            content_id: row.content_id.clone(),
            variant_id: row.variant_id.clone(),
            revision: row.revision,
            display_name: row.display_name.clone(),
            item_id: row.item_id.clone(),
            source_photo_id: row.source_photo_id.clone(),
            source_revision: row.revision,
            verified: true,
            unavailable_reason: String::new(),
        };
        let resolved = self.resolve_pending_entry(archive, &photo);
        let target = draft
            .row_mut(row_id)
            .ok_or(ServiceError::Fault("layout_batch.no_row"))?;
        match resolved {
            Ok(binding) => {
                target.binding = Some(binding);
                target.usable = true;
                target.reason = None;
            }
            Err(error) => {
                target.binding = None;
                target.usable = false;
                target.reason = Some(error.stable_code());
            }
        }
        Ok(())
    }

    /// V4-20 任务6 · 单行来源重试：重新解析该行确切文件与修法（成功恢复可用）。
    ///
    /// # Errors
    /// 无存档、草稿/行不存在、期望修订过期或写盘失败时返回稳定错误。
    pub fn layout_batch_retry_row(
        &self,
        draft_id: &str,
        expected_revision: u64,
        row_id: &str,
    ) -> Result<LayoutBatchDraft, ServiceError> {
        let archive = self.batch_archive()?;
        let mut draft = Self::load_batch_draft_checked(&archive, draft_id, expected_revision)?;
        self.retry_batch_row_resolution(&archive, &mut draft, row_id)?;
        archive
            .save_layout_batch_draft(&mut draft, expected_revision)
            .map_err(batch_archive_error)?;
        Ok(draft)
    }

    /// V4-20 任务6 · 单行重连原片：候选字节与行内容身份一致才把来源迁到新路径并重试。
    ///
    /// # Errors
    /// 无存档、草稿/行不存在、期望修订过期、候选字节不一致或写盘失败时返回稳定错误。
    pub fn layout_batch_relink_row(
        &self,
        draft_id: &str,
        expected_revision: u64,
        row_id: &str,
        candidate: &std::path::Path,
    ) -> Result<LayoutBatchDraft, ServiceError> {
        let archive = self.batch_archive()?;
        let mut draft = Self::load_batch_draft_checked(&archive, draft_id, expected_revision)?;
        let row = draft
            .row(row_id)
            .cloned()
            .ok_or(ServiceError::Fault("layout_batch.no_row"))?;
        let verified =
            crate::layout_flow::verify_relink_candidate(self, candidate, &row.content_id)?;
        let existing = archive
            .binding_for_variant(&row.variant_id, &row.content_id)
            .map_err(|_| ServiceError::Fault("layout_batch.relink"))?
            .or(archive
                .binding_by_sha(&row.content_id)
                .map_err(|_| ServiceError::Fault("layout_batch.relink"))?);
        match existing {
            Some(old) => archive
                .rebind_source_path(&old, &verified)
                .map_err(|_| ServiceError::Fault("layout_batch.relink_rejected"))?,
            None => archive
                .ensure_source_binding(&verified)
                .map_err(|_| ServiceError::Fault("layout_batch.relink_rejected"))?,
        }
        self.retry_batch_row_resolution(&archive, &mut draft, row_id)?;
        archive
            .save_layout_batch_draft(&mut draft, expected_revision)
            .map_err(batch_archive_error)?;
        Ok(draft)
    }

    /// V4-20 任务6 · 由模板快照与单行设置构造该行的实际版式文档（预览/出片口径）。
    ///
    /// 填该行确切绑定到唯一可填框，套用行取景微调、题签手动覆盖；不可用行拒绝预览。
    ///
    /// # Errors
    /// 草稿/行不存在、行不可用、模板快照缺失或构造后文档非法时返回稳定错误。
    pub fn layout_batch_row_document(
        &self,
        draft: &LayoutBatchDraft,
        row_id: &str,
    ) -> Result<lumicraft_core::LayoutDocument, ServiceError> {
        let row = draft
            .row(row_id)
            .ok_or(ServiceError::Fault("layout_batch.no_row"))?;
        if !row.usable {
            return Err(ServiceError::Fault("layout_batch.row_unavailable"));
        }
        let binding = row
            .binding
            .clone()
            .ok_or(ServiceError::Fault("layout_batch.row_unavailable"))?;
        let mut document = draft
            .template_snapshot
            .clone()
            .ok_or(ServiceError::Fault("layout_batch.snapshot_missing"))?;
        let mut filled = None;
        for node in &mut document.root.children {
            if let lumicraft_core::LayoutNodeKind::Frame {
                binding: slot,
                framing,
                ..
            } = &mut node.kind
                && slot.is_none()
            {
                *slot = Some(binding.clone());
                if let Some(override_framing) = row.framing.as_ref() {
                    *framing = *override_framing;
                }
                filled = Some(node.node_id);
                break;
            }
        }
        if filled.is_none() {
            return Err(ServiceError::Fault("layout_batch.template_frames"));
        }
        for node in &mut document.root.children {
            if let lumicraft_core::LayoutNodeKind::Caption(caption) = &mut node.kind {
                for (kind_text, text) in &row.caption_overrides {
                    let Some(kind) = parse_caption_kind(kind_text) else {
                        continue;
                    };
                    for field in &mut caption.fields {
                        if field.kind == kind {
                            field.value = lumicraft_core::CaptionFieldValue::Manual(text.clone());
                        }
                    }
                }
            }
        }
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout_batch.row_invalid"))?;
        Ok(document)
    }

    /// V4-20 任务6 · 所选行的实际版式预览（PNG；与整幅出片共用求值与编码）。
    ///
    /// # Errors
    /// 无存档、草稿/行不存在、行不可用、模板快照缺失或成像依赖不可用时返回稳定错误。
    pub fn layout_batch_row_preview(
        &self,
        draft_id: &str,
        row_id: &str,
        long_edge: u32,
    ) -> Result<Vec<u8>, ServiceError> {
        let archive = self.batch_archive()?;
        let draft = archive
            .load_layout_batch_draft(draft_id)
            .map_err(batch_archive_error)?
            .ok_or(ServiceError::Fault("layout_batch.missing"))?;
        let document = self.layout_batch_row_document(&draft, row_id)?;
        self.render_layout_document_png(&archive, &document, None, long_edge)
    }
}

/// 稳定创建记录 ID。
#[must_use]
pub fn new_batch_creation_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("bc{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

/// V4-20 任务7 · 一次确认实际创建的行与作品。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchConfirmCreated {
    pub row_id: String,
    pub work_asset_id: String,
    pub display_name: String,
}

/// V4-20 任务7 · 暂缓的行与稳定原因。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchConfirmSkipped {
    pub row_id: String,
    pub reason: String,
}

/// V4-20 任务7 · 「生成作品」回执：实际创建、暂缓与丢回执重试查回。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBatchConfirmReport {
    pub draft: LayoutBatchDraft,
    pub creation_id: String,
    pub created: Vec<BatchConfirmCreated>,
    pub skipped: Vec<BatchConfirmSkipped>,
    /// 同一草稿修订与纳入行已创建过（丢回执重试）：返回原作品，不重复创建。
    pub duplicate: bool,
}

/// V4-20 任务7 · 撤回时发现的另有独立编辑的作品。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchEditedWork {
    pub work_asset_id: String,
    pub display_name: String,
    pub revision: u64,
}

/// V4-20 任务7 · 整批撤回回执：是否撤回、受影响作品与移除的创建作品。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBatchWithdrawReport {
    pub draft: LayoutBatchDraft,
    pub withdrawn: bool,
    pub edited: Vec<BatchEditedWork>,
    pub removed_works: Vec<String>,
}

fn creation_matches(creation: &lumicraft_core::LayoutBatchCreation, requested: &[String]) -> bool {
    if creation.submitted_rows.len() != requested.len() {
        return false;
    }
    let mut mine: Vec<&str> = creation.submitted_rows.iter().map(String::as_str).collect();
    let mut theirs: Vec<&str> = requested.iter().map(String::as_str).collect();
    mine.sort_unstable();
    theirs.sort_unstable();
    mine == theirs
}

impl EditorService {
    /// V4-20 任务7 · 生成作品：有效纳入的行在一笔档库事务中生成独立作品并回填行→作品映射。
    ///
    /// 无效/排除/已生成行暂缓并给出原因；`row_ids` 为空表示全部行。同一草稿修订与纳入行
    /// 重复提交时查回原作品，不重复创建（丢回执重试安全）。
    ///
    /// # Errors
    /// 无存档、草稿不存在、期望修订过期或事务写盘失败时返回稳定错误；失败不留下半成品。
    #[allow(clippy::too_many_lines)]
    pub fn layout_batch_confirm(
        &self,
        draft_id: &str,
        expected_revision: u64,
        row_ids: &[String],
        name_prefix: &str,
    ) -> Result<LayoutBatchConfirmReport, ServiceError> {
        let archive = self.batch_archive()?;
        let draft = archive
            .load_layout_batch_draft(draft_id)
            .map_err(batch_archive_error)?
            .ok_or(ServiceError::Fault("layout_batch.missing"))?;
        // 丢回执重试：同一草稿修订 + 同一纳入行集合 → 查回原作品。
        let requested_all: Vec<String> = if row_ids.is_empty() {
            draft.rows.iter().map(|row| row.row_id.clone()).collect()
        } else {
            row_ids.to_vec()
        };
        if let Some(existing) = draft
            .creations
            .iter()
            .find(|creation| {
                creation.draft_revision == expected_revision
                    && creation_matches(creation, &requested_all)
            })
            .cloned()
        {
            let mut created = Vec::with_capacity(existing.rows.len());
            for row_map in &existing.rows {
                let display_name = archive
                    .load_layout_asset(&row_map.work_asset_id)
                    .ok()
                    .flatten()
                    .map_or_else(String::new, |record| record.display_name);
                created.push(BatchConfirmCreated {
                    row_id: row_map.row_id.clone(),
                    work_asset_id: row_map.work_asset_id.clone(),
                    display_name,
                });
            }
            return Ok(LayoutBatchConfirmReport {
                draft,
                creation_id: existing.creation_id,
                created,
                skipped: Vec::new(),
                duplicate: true,
            });
        }
        if draft.revision != expected_revision {
            return Err(ServiceError::Stale("layout_batch.stale"));
        }
        let prefix = if name_prefix.trim().is_empty() {
            "套版"
        } else {
            name_prefix.trim()
        };
        let mut included: Vec<(String, String, String, lumicraft_core::LayoutDocument)> =
            Vec::new();
        let mut skipped: Vec<BatchConfirmSkipped> = Vec::new();
        for row_id in &requested_all {
            let Some(row) = draft.row(row_id).cloned() else {
                skipped.push(BatchConfirmSkipped {
                    row_id: row_id.clone(),
                    reason: "layout_batch.no_row".to_string(),
                });
                continue;
            };
            if !row.work_asset_id.is_empty() {
                skipped.push(BatchConfirmSkipped {
                    row_id: row_id.clone(),
                    reason: "layout_batch.already_created".to_string(),
                });
                continue;
            }
            if draft.excluded.iter().any(|id| id == row_id) {
                skipped.push(BatchConfirmSkipped {
                    row_id: row_id.clone(),
                    reason: "layout_batch.excluded".to_string(),
                });
                continue;
            }
            if !row.usable || row.binding.is_none() {
                skipped.push(BatchConfirmSkipped {
                    row_id: row_id.clone(),
                    reason: row
                        .reason
                        .clone()
                        .unwrap_or_else(|| "layout_batch.row_unavailable".to_string()),
                });
                continue;
            }
            let document = self.layout_batch_row_document(&draft, row_id)?;
            let work_asset_id = crate::layout_flow::new_layout_asset_id();
            let display_name = format!("{prefix} · {}", row.display_name);
            included.push((row_id.clone(), work_asset_id, display_name, document));
        }
        if included.is_empty() {
            return Ok(LayoutBatchConfirmReport {
                draft,
                creation_id: String::new(),
                created: Vec::new(),
                skipped,
                duplicate: false,
            });
        }
        let creation_id = new_batch_creation_id();
        let mut creation_rows = Vec::with_capacity(included.len());
        let mut works = Vec::with_capacity(included.len());
        let mut created = Vec::with_capacity(included.len());
        let mut next_draft = draft.clone();
        for (row_id, work_asset_id, display_name, document) in included {
            if let Some(row) = next_draft.row_mut(&row_id) {
                row.work_asset_id.clone_from(&work_asset_id);
            }
            creation_rows.push(lumicraft_core::LayoutBatchCreationRow {
                row_id: row_id.clone(),
                work_asset_id: work_asset_id.clone(),
                work_revision: 1,
            });
            created.push(BatchConfirmCreated {
                row_id,
                work_asset_id: work_asset_id.clone(),
                display_name: display_name.clone(),
            });
            works.push((work_asset_id, display_name, document));
        }
        next_draft
            .creations
            .push(lumicraft_core::LayoutBatchCreation {
                creation_id: creation_id.clone(),
                draft_revision: expected_revision,
                submitted_rows: requested_all.clone(),
                rows: creation_rows,
            });
        archive
            .confirm_layout_batch_draft(&mut next_draft, expected_revision, &works)
            .map_err(batch_archive_error)?;
        Ok(LayoutBatchConfirmReport {
            draft: next_draft,
            creation_id,
            created,
            skipped,
            duplicate: false,
        })
    }

    /// V4-20 任务7 · 整批撤回一次创建：只处理排版创建记录，移回可再确认的草稿状态。
    ///
    /// 该次生成的作品若另有已确认编辑（修订大于生成时修订），列出受影响作品并保留
    /// 整次创建结果（不撤回）。已接纳的出片任务、已发布文件与照片修法均不受影响。
    ///
    /// # Errors
    /// 无存档、草稿/创建记录不存在、期望修订过期或写盘失败时返回稳定错误。
    pub fn layout_batch_withdraw(
        &self,
        draft_id: &str,
        expected_revision: u64,
        creation_id: &str,
    ) -> Result<LayoutBatchWithdrawReport, ServiceError> {
        let archive = self.batch_archive()?;
        let mut draft = Self::load_batch_draft_checked(&archive, draft_id, expected_revision)?;
        let creation = draft
            .creations
            .iter()
            .find(|creation| creation.creation_id == creation_id)
            .cloned()
            .ok_or(ServiceError::Fault("layout_batch.creation_missing"))?;
        let mut edited = Vec::new();
        for row_map in &creation.rows {
            let record = archive
                .load_layout_asset(&row_map.work_asset_id)
                .map_err(|_| ServiceError::Fault("layout.open"))?;
            if let Some(record) = record
                && record.revision > row_map.work_revision
            {
                edited.push(BatchEditedWork {
                    work_asset_id: row_map.work_asset_id.clone(),
                    display_name: record.display_name,
                    revision: record.revision,
                });
            }
        }
        if !edited.is_empty() {
            return Ok(LayoutBatchWithdrawReport {
                draft,
                withdrawn: false,
                edited,
                removed_works: Vec::new(),
            });
        }
        let (_, removed_works) = archive
            .withdraw_layout_batch_creation(&mut draft, expected_revision, creation_id)
            .map_err(batch_archive_error)?;
        Ok(LayoutBatchWithdrawReport {
            draft,
            withdrawn: true,
            edited: Vec::new(),
            removed_works,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lumicraft_core::{LayoutBatchRow, PhotoBinding};

    fn temp_workspace(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "lumicraft-v420-bunit-{tag}-{nanos}-{}",
            std::process::id()
        ));
        let workspace = dir.join("data").join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        workspace
    }

    #[test]
    fn confirm_write_failure_rolls_back_works_and_draft() {
        let workspace = temp_workspace("rollback");
        let service = EditorService::new();
        service.attach_archive(&workspace).unwrap();
        let work = service.layout_create_blank(40, 20, "回滚模板").unwrap();
        let (rev2, _) = service
            .layout_add_empty_frame(&work.asset_id, work.revision, "回滚模板")
            .unwrap();
        let (tpl, _) = service
            .layout_save_as_template(
                &work.asset_id,
                rev2,
                "",
                0,
                "回滚模板",
                &lumicraft_core::TemplateSaveOptions::default(),
            )
            .unwrap();
        let template_doc = service.layout_open(&tpl).unwrap().document;
        let archive = service.archive().unwrap();
        let mut draft = LayoutBatchDraft::new(
            "lb-rollback".to_string(),
            tpl.clone(),
            1,
            "curation".to_string(),
        );
        draft.template_snapshot = Some(template_doc);
        let mut row = LayoutBatchRow::new(
            "lb-rollback:r0".to_string(),
            "cid-rollback".to_string(),
            String::new(),
            0,
            "rollback.png".to_string(),
        );
        row.binding = Some(PhotoBinding {
            content_id: "cid-rollback".to_string(),
            variant_id: String::new(),
            revision: 0,
            crop_width: 10,
            crop_height: 10,
            input_interpretation: "10:10".to_string(),
            imaging_deps: "d".to_string(),
        });
        draft.rows.push(row);
        archive.create_layout_batch_draft(&mut draft).unwrap();
        let works_before = service.layout_list(LayoutAssetKind::Work).unwrap().len();
        // 注入一次写入失败：第二件作品插入中途失败，整笔事务退回。
        archive
            .test_connection()
            .execute_batch(
                "CREATE TRIGGER fail_confirm BEFORE INSERT ON layout_asset \
                 BEGIN SELECT RAISE(ABORT, 'injected'); END;",
            )
            .unwrap();
        let error = service
            .layout_batch_confirm(&draft.draft_id, 1, &[], "套版")
            .err()
            .unwrap();
        assert!(
            error.stable_code().contains("layout_confirm")
                || error.stable_code().contains("archive"),
            "{}",
            error.stable_code()
        );
        assert_eq!(
            service.layout_list(LayoutAssetKind::Work).unwrap().len(),
            works_before,
            "失败不留下半成品作品"
        );
        let untouched = service.layout_batch_open(&draft.draft_id).unwrap();
        assert_eq!(untouched.revision, 1, "失败不推进草稿修订");
        assert_eq!(untouched.creations, Vec::new());
        assert_eq!(untouched.rows[0].work_asset_id, "");
        archive
            .test_connection()
            .execute_batch("DROP TRIGGER fail_confirm;")
            .unwrap();
        // 解除故障后同一草稿可正常确认。
        let report = service
            .layout_batch_confirm(&draft.draft_id, 1, &[], "套版")
            .unwrap();
        assert_eq!(report.created.len(), 1);
        assert_eq!(report.draft.revision, 2);
        assert_eq!(
            service.layout_list(LayoutAssetKind::Work).unwrap().len(),
            works_before + 1
        );
        drop(archive);
        drop(service);
        let _ = std::fs::remove_dir_all(workspace.parent().unwrap().parent().unwrap());
    }
}
