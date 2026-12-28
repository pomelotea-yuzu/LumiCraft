//! FIX10 · 从确切保存版本渲染固定版本画面。
//!
//! 只读档库中指定照片版本与修订令牌对应的已确认文档，沿用其记录的解释版本、附件与
//! 确证源字节生成扩展线性 RGBA，再发布为共享像素对象的 `SnapshotRef`。当前未保存草稿
//! 和来源版本后续修改不参与本次渲染。

use std::sync::Arc;

use lumicraft_core::{RenderTarget, SnapshotRef, VersionSnapshotSource};
use serde::Deserialize;

use crate::EditorService;
use crate::error::ServiceError;

/// 从当前照片的某个已保存版本渲染固定画面。
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenderSavedVersionSnapshotReq {
    pub activation_id: u64,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub photo_id: Option<String>,
    pub variant_id: String,
    /// 所见修订令牌；给出时必须仍等于档库该版本当前保存修订。
    #[serde(default)]
    pub revision_token: Option<String>,
}

impl EditorService {
    /// 按确切保存版本渲染并发布固定版本画面。
    ///
    /// # Errors
    ///
    /// 激活/工作区/照片身份过期、版本缺失或已不兼容、修订令牌变化、源字节不可核验、
    /// 渲染或发布失败时返回稳定错误码。
    #[allow(
        clippy::too_many_lines,
        reason = "固定身份核对、版本读取、原位渲染与原子发布按顺序集中展开"
    )]
    pub fn render_saved_version_snapshot(
        &self,
        req: &RenderSavedVersionSnapshotReq,
    ) -> Result<SnapshotRef, ServiceError> {
        let variant_id = req.variant_id.trim();
        if variant_id.is_empty() {
            return Err(ServiceError::Fault("version_snapshot.variant_missing"));
        }
        let (binding, source_kind, extent, workspace_photo_id, current_session) = {
            let state = crate::lock(&self.state)?;
            if state.activation_id != req.activation_id {
                return Err(ServiceError::Stale("activation"));
            }
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("frozen"));
            }
            if let Some(expected) = req.workspace_id.as_deref().filter(|id| !id.is_empty()) {
                let actual = state.workspace.as_ref().map_or("", |ws| ws.id.as_str());
                if expected != actual {
                    return Err(ServiceError::Stale("workspace"));
                }
            }
            if let Some(expected) = req.photo_id.as_deref().filter(|id| !id.is_empty()) {
                let actual = state
                    .workspace
                    .as_ref()
                    .and_then(|ws| ws.current.as_deref())
                    .unwrap_or("");
                if expected != actual {
                    return Err(ServiceError::Stale("photo"));
                }
            }
            let binding = state
                .binding
                .clone()
                .ok_or(ServiceError::Fault("version_snapshot.no_binding"))?;
            let workspace_photo_id = state
                .workspace
                .as_ref()
                .and_then(|workspace| workspace.current.clone())
                .unwrap_or_else(|| session.source.log_label());
            (
                binding,
                session.source.source_kind(),
                session.source.effective_size,
                workspace_photo_id,
                Arc::clone(session),
            )
        };
        let archive = self.archive_handle().ok_or(ServiceError::NoSession)?;
        let lookup = archive
            .lookup_variant(&binding, Some(variant_id), source_kind, extent, true)
            .map_err(ServiceError::from)?;
        let record = match lookup {
            crate::archive::Lookup::Matched(record) if record.variant_id == variant_id => record,
            crate::archive::Lookup::Incompatible(_) => {
                return Err(ServiceError::Fault("version_snapshot.variant_incompatible"));
            }
            crate::archive::Lookup::SourceChanged { .. } => {
                return Err(ServiceError::Fault("version_snapshot.source_changed"));
            }
            _ => return Err(ServiceError::Fault("version_snapshot.variant_missing")),
        };
        if let Some(expected) = req
            .revision_token
            .as_deref()
            .filter(|token| !token.is_empty())
            && record.revision_token != expected
        {
            return Err(ServiceError::Stale("variant_revision"));
        }

        let replacement = if current_session.source().input_profile == record.document.input_profile
        {
            None
        } else {
            let mut prepared =
                self.prepare_source_expected(&binding.canonical_path, Some(&binding))?;
            if let Some(session) = Arc::get_mut(&mut prepared.session) {
                session.set_input_profile(record.document.input_profile);
            }
            Some(prepared)
        };
        let session = replacement
            .as_ref()
            .map_or(current_session.as_ref(), |prepared| {
                prepared.session.as_ref()
            });
        let (rendered, _hdr, _permit) = self.render_document_work_background_with_versions(
            "version-snapshot",
            session,
            &record.document,
            Some(&record.image_versions),
            record.revision,
            RenderTarget::Full,
            &[],
        )?;
        let data_root = self
            .snapshot_data_root(&archive)
            .ok_or(ServiceError::Fault("version_snapshot.data_root"))?;
        let image = rendered.image;
        let source = VersionSnapshotSource {
            photo_id: workspace_photo_id,
            version_id: record.variant_id,
            revision_token: record.revision_token,
        };
        crate::version_snapshot::store_version_snapshot_with_source(
            &data_root,
            image.width(),
            image.height(),
            record.revision,
            image.as_slice(),
            Some(source),
        )
    }
}
