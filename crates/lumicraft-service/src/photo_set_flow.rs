//! V4-09 · 组图草稿候选引用、指定版本只读小图与精修/交接编排。
//!
//! 候选引用只保存服务已核验的绑定、展示名与相对路径，草稿保存前即可按
//! 引用备图；提交时按同一引用与当前工作区代次重新核对。指定版本直接按显式
//! 版 ID 查档，不受当前方案指针影响；缓存身份由修订 token 区分。

#![allow(
    clippy::missing_errors_doc,
    clippy::doc_markdown,
    clippy::too_many_lines
)]

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use crate::archive::{ArchiveError, Lookup, SourceBinding};
use crate::error::ServiceError;
use crate::verify::Verification;
use crate::{
    ArchiveNote, EditDocument, EditLedger, EditorService, OpenInfo, PreparedOpen, VariantIdentity,
    lock,
};

const MAX_CANDIDATE_REFS: usize = 1024;

#[derive(Debug, Clone)]
pub(crate) struct PreparedCandidate {
    pub(crate) binding: SourceBinding,
    pub(crate) display_name: String,
    pub(crate) rel_path: Option<PathBuf>,
    pub(crate) workspace_scope: Option<(String, u64)>,
    pub(crate) origin: &'static str,
}

/// 服务持有的草稿候选引用池；有界保留最近条目。
#[derive(Debug, Default)]
pub struct PhotoSetDraftRefs {
    next: u64,
    refs: HashMap<String, PreparedCandidate>,
    order: VecDeque<String>,
}

impl PhotoSetDraftRefs {
    fn insert(&mut self, prepared: PreparedCandidate) -> String {
        self.next = self.next.saturating_add(1);
        let id = format!("psref-{:08x}", self.next);
        self.refs.insert(id.clone(), prepared);
        self.order.push_back(id.clone());
        while self.order.len() > MAX_CANDIDATE_REFS {
            if let Some(old) = self.order.pop_front() {
                self.refs.remove(&old);
            }
        }
        id
    }

    fn get(&self, id: &str) -> Option<&PreparedCandidate> {
        self.refs.get(id)
    }
}

fn candidate_wire(ref_id: &str, candidate: &PreparedCandidate) -> serde_json::Value {
    serde_json::json!({
        "refId": ref_id,
        "path": candidate.binding.canonical_path.to_string_lossy(),
        "sha256": candidate.binding.sha256,
        "displayName": candidate.display_name,
        "relPath": candidate.rel_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        "origin": candidate.origin,
    })
}

/// V4-09/1.3、2.3：组图成员小图的只读请求。
/// 已保存成员用 `setId + memberId`；新增/替换/换版的草稿项用已准备候选 `refId`。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoSetPreviewReq {
    #[serde(default)]
    pub set_id: Option<String>,
    #[serde(default)]
    pub member_id: Option<String>,
    #[serde(default)]
    pub ref_id: Option<String>,
    /// 显式版本；`Some("")` 表示原片，`None` 表示成员当前引用或草稿原片。
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub expected_revision_token: Option<String>,
    #[serde(default)]
    pub max_edge: Option<u32>,
}

/// 单张只读小图回执：完整有效画幅小图 + 来源、版本与尺寸元信息。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoSetPreviewMeta {
    /// `saved_version` | `baseline` | `embedded_preview`
    pub source: &'static str,
    pub variant_id: String,
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    pub display_name: String,
    pub sha256: String,
    pub effective_width: u32,
    pub effective_height: u32,
    pub output_width: u32,
    pub output_height: u32,
    /// 已保存成员的当前组图预览取景；草稿缺省为 `None`（居中）。
    pub preview_center: Option<[f64; 2]>,
    pub raw_embedded: bool,
    pub limited_reason: Option<String>,
}

/// 解析后的单张小图目标。
struct PreviewTarget {
    binding: SourceBinding,
    display_name: String,
    variant_id: String,
    preview_center: Option<[f64; 2]>,
}

impl EditorService {
    /// V4-09：按当前选片工作区准备有序候选（已验绑定、展示名与相对路径）。
    /// 内容身份相同的条目只保留首次出现；换源或代次不符返回过期错误。
    ///
    /// # Errors
    ///
    /// 工作区/代次不符、候选缺失、源失效或预算不足。
    pub fn prepare_photo_set_workspace_candidates(
        &self,
        workspace_id: &str,
        binding_generation: u64,
        photo_ids: &[String],
    ) -> Result<serde_json::Value, ServiceError> {
        let workspace = self
            .workspace_snapshot()
            .filter(|group| {
                group.id == workspace_id && group.binding_generation == binding_generation
            })
            .ok_or(ServiceError::Stale("workspace"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let mut candidates = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for photo_id in photo_ids {
            let entry = workspace
                .find(photo_id)
                .ok_or(ServiceError::Stale("photo_set.candidate"))?;
            let expected = entry
                .verified_binding
                .as_ref()
                .or(entry.expected_binding.as_ref());
            let verification = crate::verify::verify_source(
                &entry.path,
                workspace.root_path.as_deref(),
                expected,
                max_bytes,
                &still_current,
            );
            let binding = match verification {
                Verification::Verified(binding) | Verification::Unverified(binding) => binding,
                Verification::Missing => {
                    return Err(ServiceError::Fault("photo_set.source_missing"));
                }
                Verification::Mismatch => {
                    return Err(ServiceError::Stale("photo_set.source_mismatch"));
                }
                Verification::Retryable(error) => return Err(error),
            };
            if !seen.insert(binding.sha256.to_ascii_lowercase()) {
                continue;
            }
            let prepared = PreparedCandidate {
                binding,
                display_name: entry.name.clone(),
                rel_path: entry.rel_path.clone(),
                workspace_scope: Some((workspace_id.to_string(), binding_generation)),
                origin: "workspace",
            };
            let ref_id = lock(&self.photo_set_refs)?.insert(prepared.clone());
            candidates.push(candidate_wire(&ref_id, &prepared));
        }
        Ok(serde_json::json!({ "candidates": candidates }))
    }

    /// V4-09/1.3：从其他目录（系统选文件）准备独立候选引用。
    ///
    /// # Errors
    ///
    /// 文件不可读、缺失或预算不足。
    pub fn prepare_photo_set_file_candidates(
        &self,
        paths: &[String],
    ) -> Result<serde_json::Value, ServiceError> {
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let mut candidates = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for raw in paths {
            let path = PathBuf::from(raw);
            let binding =
                match crate::verify::verify_source(&path, None, None, max_bytes, &still_current) {
                    Verification::Verified(binding) | Verification::Unverified(binding) => binding,
                    Verification::Missing => {
                        return Err(ServiceError::Fault("photo_set.source_missing"));
                    }
                    Verification::Mismatch => {
                        return Err(ServiceError::Stale("photo_set.source_mismatch"));
                    }
                    Verification::Retryable(error) => return Err(error),
                };
            if !seen.insert(binding.sha256.to_ascii_lowercase()) {
                continue;
            }
            let display_name = binding
                .canonical_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let prepared = PreparedCandidate {
                binding,
                display_name,
                rel_path: None,
                workspace_scope: None,
                origin: "file",
            };
            let ref_id = lock(&self.photo_set_refs)?.insert(prepared.clone());
            candidates.push(candidate_wire(&ref_id, &prepared));
        }
        Ok(serde_json::json!({ "candidates": candidates }))
    }

    /// 解析草稿候选引用：核对工作区代次与文件内容仍与准备时同一身份。
    pub(crate) fn resolve_photo_set_candidate_ref(
        &self,
        ref_id: &str,
    ) -> Result<PreparedCandidate, ServiceError> {
        let stored = lock(&self.photo_set_refs)?
            .get(ref_id)
            .cloned()
            .ok_or(ServiceError::Stale("photo_set.candidate"))?;
        if let Some((workspace_id, generation)) = &stored.workspace_scope {
            let state = lock(&self.state)?;
            let workspace = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Stale("workspace"))?;
            if &workspace.id != workspace_id || workspace.binding_generation != *generation {
                return Err(ServiceError::Stale("photo_set.candidate"));
            }
        }
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let binding = match crate::verify::verify_source(
            &stored.binding.canonical_path,
            None,
            Some(&stored.binding),
            max_bytes,
            &still_current,
        ) {
            Verification::Verified(binding) => binding,
            Verification::Missing => return Err(ServiceError::Fault("photo_set.source_missing")),
            Verification::Mismatch | Verification::Unverified(_) => {
                return Err(ServiceError::Stale("photo_set.source_mismatch"));
            }
            Verification::Retryable(error) => return Err(error),
        };
        Ok(PreparedCandidate { binding, ..stored })
    }

    /// V4-09/2.3：成员可用版本清单（原片 + 已保存方案，按显式身份列出，不依赖当前指针）。
    ///
    /// # Errors
    ///
    /// 组或成员不存在、档库不可用。
    pub fn photo_set_member_versions(
        &self,
        set_id: &str,
        member_id: &str,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        let member = set
            .members
            .iter()
            .find(|m| m.member_id == member_id)
            .ok_or(ServiceError::Fault("photo_set.member_missing"))?;
        let Some(binding) = member.expected_binding() else {
            return Ok(serde_json::json!({
                "setId": set_id,
                "memberId": member_id,
                "verified": false,
                "reason": "photo_set.member_unverified",
                "variantId": member.variant_id,
                "variants": [],
            }));
        };
        let variants = archive
            .list_variants(&binding)
            .map_err(ServiceError::Archive)?;
        let variants: Vec<serde_json::Value> = variants
            .into_iter()
            .map(|entry| {
                serde_json::json!({
                    "variantId": entry.variant_id,
                    "name": entry.name,
                    "revision": entry.revision,
                    "revisionToken": entry.revision_token,
                    "current": entry.current,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "setId": set_id,
            "memberId": member_id,
            "verified": true,
            "reason": serde_json::Value::Null,
            "variantId": member.variant_id,
            "sha256": binding.sha256,
            "variants": variants,
        }))
    }

    fn resolve_preview_target(
        &self,
        req: &PhotoSetPreviewReq,
    ) -> Result<PreviewTarget, ServiceError> {
        if let Some(ref_id) = req.ref_id.as_deref().filter(|s| !s.is_empty()) {
            let candidate = self.resolve_photo_set_candidate_ref(ref_id)?;
            let variant_id = req.variant_id.clone().unwrap_or_default();
            return Ok(PreviewTarget {
                binding: candidate.binding,
                display_name: candidate.display_name,
                variant_id,
                preview_center: None,
            });
        }
        let set_id = req
            .set_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or(ServiceError::Fault("photo_set.preview_target"))?;
        let member_id = req
            .member_id
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or(ServiceError::Fault("photo_set.preview_target"))?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        let member = set
            .members
            .iter()
            .find(|m| m.member_id == member_id)
            .ok_or(ServiceError::Fault("photo_set.member_missing"))?;
        let expected = member
            .expected_binding()
            .ok_or(ServiceError::Fault("photo_set.member_unverified"))?;
        let variant_id = req
            .variant_id
            .clone()
            .unwrap_or_else(|| member.variant_id.clone());
        Ok(PreviewTarget {
            binding: expected,
            display_name: member.display_name.clone(),
            variant_id,
            preview_center: member.preview_center.map(|(cx, cy)| [cx, cy]),
        })
    }

    /// V4-09/2.3：为一张已保存成员或草稿候选只读准备完整画幅小图。
    /// 不激活会话、不写版本；指定版本按显式 ID 直接查档并核对修订 token。
    ///
    /// # Errors
    ///
    /// 目标缺失、源失效/变化、版本失联/不兼容、修订已更新或预算不足。
    pub fn photo_set_preview_frame(
        &self,
        req: &PhotoSetPreviewReq,
    ) -> Result<(PhotoSetPreviewMeta, Vec<u8>), ServiceError> {
        let target = self.resolve_preview_target(req)?;
        // FIX10：只打开并读取原片一次；同一次读取同时完成摘要核对与源保留，
        // 不再先单独核验再按路径重开。
        let prepared = match self
            .prepare_source_expected(&target.binding.canonical_path, Some(&target.binding))
        {
            Ok(prepared) => prepared,
            Err(ServiceError::Fault("source.identity_mismatch")) => {
                return Err(ServiceError::Stale("photo_set.source_mismatch"));
            }
            Err(ServiceError::Io(error)) => {
                return Err(match error.code() {
                    lumicraft_io::IoErrorCode::NotFound | lumicraft_io::IoErrorCode::ReadFailed => {
                        ServiceError::Fault("photo_set.source_missing")
                    }
                    lumicraft_io::IoErrorCode::MemoryBudget => {
                        ServiceError::Budget("verify.source.limit")
                    }
                    _ => ServiceError::Io(error),
                });
            }
            Err(error) => return Err(error),
        };
        let binding = prepared.binding.clone();
        let source_kind = prepared.info.source_kind;
        let source_extent = prepared.info.effective_size;
        let (document, revision, variant_name, revision_token, source) =
            if target.variant_id.is_empty() {
                (
                    lumicraft_core::EditDocument::baseline(),
                    0,
                    "原片".to_string(),
                    String::new(),
                    "baseline",
                )
            } else {
                let archive = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("photo_set.archive"))?;
                let header = variant_header_for(&archive, &binding, &target.variant_id)?;
                if let Some(expected) = req.expected_revision_token.as_deref()
                    && !expected.is_empty()
                    && expected != header.revision_token
                {
                    return Err(ServiceError::Stale("photo_set.variant_updated"));
                }
                let record = match archive
                    .lookup_variant(
                        &binding,
                        Some(&target.variant_id),
                        source_kind,
                        source_extent,
                        true,
                    )
                    .map_err(ServiceError::Archive)?
                {
                    Lookup::Matched(record) if record.variant_id == target.variant_id => record,
                    Lookup::Incompatible(_) => {
                        return Err(ServiceError::Fault("photo_set.variant_unavailable"));
                    }
                    Lookup::SourceChanged { .. } => {
                        return Err(ServiceError::Stale("photo_set.source_mismatch"));
                    }
                    _ => return Err(ServiceError::Stale("photo_set.variant_missing")),
                };
                if record.revision_token != header.revision_token {
                    return Err(ServiceError::Stale("photo_set.variant_updated"));
                }
                (
                    record.document,
                    record.revision,
                    record.variant_name,
                    record.revision_token,
                    "saved_version",
                )
            };
        let mut session = prepared.session;
        if let Some(open) = Arc::get_mut(&mut session) {
            open.set_input_profile(document.input_profile);
        }
        let snapshot = lumicraft_io::snapshot_with_document(&session.source, &document, revision);
        snapshot.validate_params()?;
        let o_size = Self::o_size_of_snapshot(&session.source, &snapshot);
        let edge = req.max_edge.unwrap_or(384).clamp(64, 1024);
        let render_target = crate::RenderTarget::Fit {
            width: edge,
            height: edge,
        };
        let rendered = self.render_document_preview(
            &session,
            &document,
            revision,
            render_target,
            &[],
            None,
            None,
        );
        match rendered {
            Ok(pixels) => {
                let png = lumicraft_io::encode_png(&pixels)?;
                let meta = PhotoSetPreviewMeta {
                    source,
                    variant_id: target.variant_id,
                    variant_name,
                    revision,
                    revision_token,
                    display_name: target.display_name,
                    sha256: binding.sha256,
                    effective_width: o_size.0.max(1),
                    effective_height: o_size.1.max(1),
                    output_width: pixels.width,
                    output_height: pixels.height,
                    preview_center: target.preview_center,
                    raw_embedded: false,
                    limited_reason: None,
                };
                Ok((meta, png))
            }
            Err(error) if matches!(source_kind, lumicraft_core::SourceKind::Raw) => {
                // V4-09：RAW 显影超出预算时只把内嵌小图标作「内嵌参考」，不冒充指定版本。
                let verified = session.verified()?;
                let png =
                    lumicraft_io::thumbnail_png_from_verified(&verified, &binding.canonical_path)
                        .map_err(|_| error)?;
                let (width, height) = png_ihdr_size(&png).unwrap_or((o_size.0, o_size.1));
                let meta = PhotoSetPreviewMeta {
                    source: "embedded_preview",
                    variant_id: target.variant_id,
                    variant_name,
                    revision,
                    revision_token,
                    display_name: target.display_name,
                    sha256: binding.sha256,
                    effective_width: o_size.0.max(1),
                    effective_height: o_size.1.max(1),
                    output_width: width,
                    output_height: height,
                    preview_center: target.preview_center,
                    raw_embedded: true,
                    limited_reason: Some(
                        "当前显示 RAW 内嵌参考，指定版本画面尚未准备好".to_string(),
                    ),
                };
                Ok((meta, png))
            }
            Err(error) => Err(error),
        }
    }

    /// V4-09/2.3：草稿候选（新增/替换/换版）的可用版本清单。
    pub fn photo_set_candidate_ref_versions(
        &self,
        ref_id: &str,
    ) -> Result<serde_json::Value, ServiceError> {
        let candidate = self.resolve_photo_set_candidate_ref(ref_id)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let variants = archive
            .list_variants(&candidate.binding)
            .map_err(ServiceError::Archive)?;
        let variants: Vec<serde_json::Value> = variants
            .into_iter()
            .map(|entry| {
                serde_json::json!({
                    "variantId": entry.variant_id,
                    "name": entry.name,
                    "revision": entry.revision,
                    "revisionToken": entry.revision_token,
                    "current": entry.current,
                })
            })
            .collect();
        Ok(serde_json::json!({
            "setId": serde_json::Value::Null,
            "memberId": serde_json::Value::Null,
            "refId": ref_id,
            "verified": true,
            "reason": serde_json::Value::Null,
            "variantId": "",
            "sha256": candidate.binding.sha256,
            "variants": variants,
        }))
    }

    /// V4-09/2.4：核对成员旧确切绑定与新位置内容，给出重连计划（不改档）。
    pub fn photo_set_plan_relink(
        &self,
        set_id: &str,
        member_id: &str,
        expected_revision: u64,
        candidate_path: &Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        if set.revision != expected_revision {
            return Err(ServiceError::Stale("photo_set.revision"));
        }
        let member = set
            .members
            .iter()
            .find(|m| m.member_id == member_id)
            .ok_or(ServiceError::Fault("photo_set.member_missing"))?;
        let expected = member
            .expected_binding()
            .ok_or(ServiceError::Fault("photo_set.member_unverified"))?;
        let new_binding = verified_relink_binding(self, candidate_path, &expected)?;
        if !archive
            .relocation_target_available(&new_binding)
            .map_err(ServiceError::Archive)?
        {
            return Err(ServiceError::Fault("photo_set.target_occupied"));
        }
        Ok(serde_json::json!({
            "setId": set_id,
            "memberId": member_id,
            "revision": set.revision,
            "oldPath": expected.canonical_path.to_string_lossy(),
            "newPath": new_binding.canonical_path.to_string_lossy(),
            "newSha256": new_binding.sha256,
        }))
    }

    /// V4-09/2.4：确认重连：按组修订、旧精确绑定与目标占用原子迁移所有引用。
    #[allow(clippy::too_many_lines)]
    pub fn photo_set_commit_relink(
        &self,
        set_id: &str,
        member_id: &str,
        expected_revision: u64,
        candidate_path: &Path,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        if set.revision != expected_revision {
            return Err(ServiceError::Stale("photo_set.revision"));
        }
        let member = set
            .members
            .iter()
            .find(|m| m.member_id == member_id)
            .ok_or(ServiceError::Fault("photo_set.member_missing"))?;
        let expected = member
            .expected_binding()
            .ok_or(ServiceError::Fault("photo_set.member_unverified"))?;
        let new_binding = verified_relink_binding(self, candidate_path, &expected)?;
        let source_id = archive
            .source_id_for(&expected)
            .map_err(ServiceError::Archive)?;
        let relocation = crate::archive::Relocation {
            old_binding: expected.clone(),
            source_id,
            new_binding: new_binding.clone(),
        };
        let gate = lock(&self.curation_commit)?;
        {
            let again = archive
                .load_photo_set(set_id)
                .map_err(ServiceError::Archive)?
                .ok_or(ServiceError::Fault("photo_set.missing"))?;
            if again.revision != expected_revision {
                return Err(ServiceError::Stale("photo_set.revision"));
            }
            if !archive
                .relocation_target_available(&new_binding)
                .map_err(ServiceError::Archive)?
            {
                return Err(ServiceError::Fault("photo_set.target_occupied"));
            }
        }
        let next = archive
            .relocate_photo_set_member(
                set_id,
                expected_revision,
                member_id,
                std::slice::from_ref(&relocation),
            )
            .map_err(|error| match error {
                ArchiveError::Rejected => ServiceError::Stale("photo_set.relink_conflict"),
                other => ServiceError::Archive(other),
            })?;
        drop(gate);
        self.note_binding_invalidation(&[relocation]);
        Ok(serde_json::json!({
            "setId": set_id,
            "memberId": member_id,
            "revision": next,
            "newPath": new_binding.canonical_path.to_string_lossy(),
            "newSha256": new_binding.sha256,
            "reconnected": true,
        }))
    }

    /// V4-09/2.5：使尚未接纳的组图成员打开意图失效（换组或关闭时调用）。
    pub fn photo_set_cancel_open(&self) -> serde_json::Value {
        let intent = self.photo_set_open_seq.fetch_add(1, Ordering::SeqCst) + 1;
        serde_json::json!({ "intent": intent })
    }

    /// V4-09/2.5：从组图成员进入指定版本精修。
    /// 慢准备在锁外完成；接纳前在短边界复核组修订、成员绑定、目标版本与最新打开意图。
    pub fn photo_set_member_open(
        &self,
        req: &PhotoSetMemberOpenReq,
    ) -> Result<PhotoSetMemberOpenResult, ServiceError> {
        let intent = self.photo_set_open_seq.fetch_add(1, Ordering::SeqCst) + 1;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(&req.set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        if set.revision != req.expected_revision {
            return Err(ServiceError::Stale("photo_set.revision"));
        }
        let member = set
            .members
            .iter()
            .find(|m| m.member_id == req.member_id)
            .ok_or(ServiceError::Fault("photo_set.member_missing"))?;
        let expected = member
            .expected_binding()
            .ok_or(ServiceError::Fault("photo_set.member_unverified"))?;
        let max_bytes = self.budget.config().max_source_bytes;
        let binding = match crate::verify::verify_source(
            &member.path,
            None,
            Some(&expected),
            max_bytes,
            &|| true,
        ) {
            Verification::Verified(binding) => binding,
            Verification::Missing => return Err(ServiceError::Fault("photo_set.source_missing")),
            Verification::Mismatch | Verification::Unverified(_) => {
                return Err(ServiceError::Stale("photo_set.source_mismatch"));
            }
            Verification::Retryable(error) => return Err(error),
        };
        let path = binding.canonical_path.clone();
        if member.variant_id.is_empty() {
            let variants = archive
                .list_variants(&binding)
                .map_err(ServiceError::Archive)?;
            let has_variants = !variants.is_empty();
            if has_variants && !req.from_original {
                return Err(ServiceError::Fault("photo_set.original_choice_required"));
            }
            if req.from_original && has_variants {
                return self.open_original_new_variant(req, &binding, intent);
            }
            let prepared = self.prepare_variant_with_expected(&path, true, None, Some(&binding))?;
            if !prepared.identity.variant_id.is_empty() {
                return Err(ServiceError::Stale("photo_set.original_changed"));
            }
            let open = self.accept_guarded(prepared, None, |prepared| {
                self.photo_set_open_guard(req, &binding, "", intent, prepared)?;
                let archive = self
                    .archive_handle()
                    .ok_or(ServiceError::Fault("photo_set.archive"))?;
                let variants = archive
                    .list_variants(&binding)
                    .map_err(ServiceError::Archive)?;
                if !variants.is_empty() {
                    return Err(ServiceError::Stale("photo_set.original_changed"));
                }
                Ok(())
            })?;
            return Ok(PhotoSetMemberOpenResult {
                path,
                info: open,
                variant_id: String::new(),
                variant_name: "原片".to_string(),
                from_original: req.from_original,
            });
        }
        let variant_id = member.variant_id.clone();
        let probe = self.prepare_source_expected(&path, Some(&binding))?;
        let header = variant_header_for(&archive, &binding, &variant_id)?;
        if let Some(expected_token) = req
            .expected_variant_token
            .as_deref()
            .filter(|token| !token.is_empty())
            && expected_token != header.revision_token
        {
            return Err(ServiceError::Stale("photo_set.variant_updated"));
        }
        let record = match archive
            .lookup_variant(
                &binding,
                Some(&variant_id),
                probe.info.source_kind,
                probe.info.effective_size,
                true,
            )
            .map_err(ServiceError::Archive)?
        {
            Lookup::Matched(record)
                if record.variant_id == variant_id
                    && record.revision_token == header.revision_token =>
            {
                record
            }
            Lookup::Matched(_) => {
                return Err(ServiceError::Stale("photo_set.variant_updated"));
            }
            Lookup::Incompatible(_) => {
                return Err(ServiceError::Fault("photo_set.variant_unavailable"));
            }
            Lookup::SourceChanged { .. } => {
                return Err(ServiceError::Stale("photo_set.source_mismatch"));
            }
            Lookup::Clean => return Err(ServiceError::Stale("photo_set.variant_missing")),
        };
        let checked_token = record.revision_token.clone();
        let variant_name = record.variant_name.clone();
        drop(probe);
        let prepared =
            self.prepare_variant_with_expected(&path, true, Some(&variant_id), Some(&binding))?;
        if prepared.identity.variant_id != variant_id {
            return Err(ServiceError::Stale("photo_set.variant_missing"));
        }
        if prepared.identity.revision_token != checked_token {
            return Err(ServiceError::Stale("photo_set.variant_updated"));
        }
        let open = self.accept_guarded(prepared, None, |prepared| {
            self.photo_set_open_guard(req, &binding, &variant_id, intent, prepared)?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("photo_set.archive"))?;
            match archive
                .lookup_variant(
                    &binding,
                    Some(&variant_id),
                    prepared.info.source_kind,
                    prepared.info.effective_size,
                    true,
                )
                .map_err(ServiceError::Archive)?
            {
                Lookup::Matched(record)
                    if record.variant_id == variant_id
                        && record.revision_token == prepared.identity.revision_token =>
                {
                    Ok(())
                }
                Lookup::Matched(_) => Err(ServiceError::Stale("photo_set.variant_updated")),
                _ => Err(ServiceError::Stale("photo_set.variant_missing")),
            }
        })?;
        Ok(PhotoSetMemberOpenResult {
            path,
            info: open,
            variant_id,
            variant_name,
            from_original: false,
        })
    }

    /// 短接纳边界复核：最新打开意图、组修订、成员绑定与目标版本引用。
    fn photo_set_open_guard(
        &self,
        req: &PhotoSetMemberOpenReq,
        binding: &SourceBinding,
        expected_variant_id: &str,
        intent: u64,
        prepared: &PreparedOpen,
    ) -> Result<(), ServiceError> {
        if self.photo_set_open_seq.load(Ordering::SeqCst) != intent {
            return Err(ServiceError::Stale("photo_set.open_intent"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(&req.set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        if set.revision != req.expected_revision {
            return Err(ServiceError::Stale("photo_set.revision"));
        }
        let member = set
            .members
            .iter()
            .find(|m| m.member_id == req.member_id)
            .ok_or(ServiceError::Fault("photo_set.member_missing"))?;
        let expected = member
            .expected_binding()
            .ok_or(ServiceError::Fault("photo_set.member_unverified"))?;
        if &expected != binding || member.variant_id != expected_variant_id {
            return Err(ServiceError::Stale("photo_set.member_changed"));
        }
        if &prepared.binding != binding {
            return Err(ServiceError::Stale("photo_set.source_mismatch"));
        }
        Ok(())
    }

    /// 从原片新建一个版本并进入编辑；慢准备在锁外完成，版本行与接纳在短边界内提交。
    fn open_original_new_variant(
        &self,
        req: &PhotoSetMemberOpenReq,
        binding: &SourceBinding,
        intent: u64,
    ) -> Result<PhotoSetMemberOpenResult, ServiceError> {
        let prepared_source =
            self.prepare_source_expected(&binding.canonical_path, Some(binding))?;
        let activation_id = self.activation_seq.fetch_add(1, Ordering::SeqCst);
        let kind = prepared_source.info.source_kind;
        let extent = prepared_source.info.effective_size;
        let document = baseline_document(&prepared_source.session);
        let snapshot =
            lumicraft_io::snapshot_with_document(&prepared_source.session.source, &document, 1);
        snapshot.validate_params()?;
        let mut ledger = EditLedger::new(document.clone(), 0, kind, extent, activation_id);
        ledger.set_placement_source(prepared_source.session.source.identity.as_hex());
        let prepared = PreparedOpen {
            session: prepared_source.session,
            binding: binding.clone(),
            ledger,
            note: ArchiveNote::Fresh,
            seal_queue: false,
            activation_id,
            info: prepared_source.info,
            identity: VariantIdentity {
                variant_id: String::new(),
                name: String::new(),
                revision_token: String::new(),
            },
            lut_recovery: false,
        };
        let name = req
            .new_variant_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or("从原片另建")
            .to_string();
        let created: std::sync::Arc<std::sync::Mutex<Option<(String, String)>>> =
            std::sync::Arc::new(std::sync::Mutex::new(None));
        let record = created.clone();
        let open = self.accept_guarded(prepared, None, |prepared| {
            self.photo_set_open_guard(req, binding, "", intent, prepared)?;
            let archive = self
                .archive_handle()
                .ok_or(ServiceError::Fault("photo_set.archive"))?;
            let origin_json = document
                .to_json()
                .map_err(|_| ServiceError::Fault("variant.origin_document"))?;
            let origin_versions =
                lumicraft_io::snapshot_with_document(&prepared.session.source, &document, 1)
                    .versions;
            let origin_versions_json = serde_json::to_string(&origin_versions)
                .map_err(|_| ServiceError::Fault("variant.origin_versions"))?;
            let stored_origin = crate::archive::StoredOrigin {
                document: origin_json,
                document_schema: i64::from(document.schema),
                image_versions: origin_versions_json,
            };
            let existing: std::collections::BTreeSet<String> = archive
                .list_variants(binding)
                .map_err(ServiceError::Archive)?
                .into_iter()
                .map(|entry| entry.name)
                .collect();
            let mut chosen_name = name.clone();
            let mut suffix = 2_u32;
            while existing.contains(&chosen_name) {
                chosen_name = format!("{name} {suffix}");
                suffix = suffix.saturating_add(1);
            }
            let entry = archive
                .create_variant(binding, &chosen_name, kind, extent, Some(&stored_origin))
                .map_err(ServiceError::from)?;
            archive
                .init_history_if_missing(binding, &entry.variant_id)
                .map_err(ServiceError::from)?;
            prepared.ledger = EditLedger::new(document.clone(), 1, kind, extent, activation_id);
            prepared
                .ledger
                .set_placement_source(prepared.session.source.identity.as_hex());
            prepared.note = ArchiveNote::Restored { revision: 1 };
            prepared.identity = VariantIdentity {
                variant_id: entry.variant_id.clone(),
                name: entry.name.clone(),
                revision_token: entry.revision_token.clone(),
            };
            if let Ok(mut slot) = record.lock() {
                *slot = Some((entry.variant_id.clone(), entry.name.clone()));
            }
            Ok(())
        })?;
        let (variant_id, variant_name) = created
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
            .unwrap_or_else(|| (String::new(), name));
        Ok(PhotoSetMemberOpenResult {
            path: binding.canonical_path.clone(),
            info: open,
            variant_id,
            variant_name,
            from_original: true,
        })
    }

    /// V4-09/3.4：把已保存的组图顺序与版本整理为排版核对清单；有可信内容身份的
    /// 失联成员保留为不可用项，无可信身份的旧成员只在清单保留原序号与原因。
    pub fn photo_set_layout_plan(
        &self,
        set_id: &str,
        expected_revision: u64,
        asset_id: Option<&str>,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        if set.revision != expected_revision {
            return Err(ServiceError::Stale("photo_set.revision"));
        }
        let rows = self.photo_set_layout_rows(&archive, &set)?;
        let (asset_revision, pending_count, remaining) = match asset_id.filter(|id| !id.is_empty())
        {
            Some(id) => {
                let record = archive
                    .load_layout_asset(id)
                    .map_err(|_| ServiceError::Fault("layout.open"))?
                    .ok_or(ServiceError::Fault("layout.missing"))?;
                if record.kind != crate::archive::LayoutAssetKind::Work {
                    return Err(ServiceError::Fault("layout.not_work"));
                }
                let count = record.document.pending.len();
                (
                    Some(record.revision),
                    Some(count),
                    Some(lumicraft_core::photo_layout::MAX_PENDING_PHOTOS.saturating_sub(count)),
                )
            }
            None => (None, None, None),
        };
        let importable_count = rows.iter().filter(|row| row["importable"] == true).count();
        Ok(serde_json::json!({
            "setId": set_id,
            "revision": set.revision,
            "assetId": asset_id,
            "assetRevision": asset_revision,
            "pendingCount": pending_count,
            "remaining": remaining,
            "capacity": lumicraft_core::photo_layout::MAX_PENDING_PHOTOS,
            "importableCount": importable_count,
            "rows": rows,
        }))
    }

    fn photo_set_layout_rows(
        &self,
        archive: &Arc<crate::archive::Archive>,
        set: &crate::archive::PhotoSetRecord,
    ) -> Result<Vec<serde_json::Value>, ServiceError> {
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let mut rows = Vec::with_capacity(set.members.len());
        for (index, member) in set.members.iter().enumerate() {
            let mut usable = true;
            let mut reason: Option<String> = None;
            let expected = member.expected_binding();
            let mut content_id = String::new();
            let mut variant_name = "原片".to_string();
            let mut variant_token = String::new();
            let mut revision = 0_u64;
            if let Some(binding) = expected.as_ref() {
                content_id.clone_from(&binding.sha256);
                match crate::verify::verify_source(
                    &member.path,
                    None,
                    Some(binding),
                    max_bytes,
                    &still_current,
                ) {
                    Verification::Verified(_) => {}
                    Verification::Missing => {
                        usable = false;
                        reason = Some("source.missing".to_string());
                    }
                    Verification::Mismatch => {
                        usable = false;
                        reason = Some("source.mismatch".to_string());
                    }
                    Verification::Retryable(_) => {
                        usable = false;
                        reason = Some("source.temporary".to_string());
                    }
                    Verification::Unverified(_) => {
                        usable = false;
                        reason = Some("photo_set.member_unverified".to_string());
                    }
                }
            }
            if !member.variant_id.is_empty() {
                if let Some(binding) = expected.as_ref() {
                    let variants = archive
                        .list_variants(binding)
                        .map_err(ServiceError::Archive)?;
                    if let Some(entry) = variants
                        .into_iter()
                        .find(|entry| entry.variant_id == member.variant_id)
                    {
                        variant_name = entry.name;
                        variant_token = entry.revision_token;
                        revision = entry.revision;
                    } else {
                        usable = false;
                        if reason.is_none() {
                            reason = Some("photo_set.variant_missing".to_string());
                        }
                    }
                } else {
                    usable = false;
                    if reason.is_none() {
                        reason = Some("photo_set.member_unverified".to_string());
                    }
                }
            }
            let importable = expected.is_some();
            if !importable {
                usable = false;
                if reason.is_none() {
                    reason = Some("photo_set.member_unverified".to_string());
                }
            }
            rows.push(serde_json::json!({
                "ordinal": index + 1,
                "memberId": member.member_id,
                "displayName": member.display_name,
                "variantId": member.variant_id,
                "variantName": variant_name,
                "variantToken": variant_token,
                "revision": revision,
                "contentId": content_id,
                "importable": importable,
                "usable": usable,
                "reason": reason,
            }));
        }
        Ok(rows)
    }

    /// V4-09/3.4：确认写入排版待放栏。组修订、实际成员版本与目标作品修订同时核对，
    /// 按组序写入选中已核验子集；失败保留原组与原作品。
    pub fn photo_set_layout_commit(
        &self,
        set_id: &str,
        expected_revision: u64,
        asset_id: &str,
        expected_asset_revision: u64,
        selections: &[crate::photo_set_flow::LayoutHandoffSelection],
    ) -> Result<serde_json::Value, ServiceError> {
        if selections.is_empty() {
            return Err(ServiceError::Fault("layout.empty_selection"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        if set.revision != expected_revision {
            return Err(ServiceError::Stale("photo_set.revision"));
        }
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        if record.kind != crate::archive::LayoutAssetKind::Work {
            return Err(ServiceError::Fault("layout.not_work"));
        }
        if record.revision != expected_asset_revision {
            return Err(ServiceError::Stale("layout.stale_revision"));
        }
        let rows = self.photo_set_layout_rows(&archive, &set)?;
        let by_id: std::collections::BTreeMap<String, &serde_json::Value> = rows
            .iter()
            .map(|row| {
                (
                    row["memberId"].as_str().unwrap_or_default().to_string(),
                    row,
                )
            })
            .collect();
        let mut chosen: std::collections::BTreeMap<&str, &LayoutHandoffSelection> =
            std::collections::BTreeMap::new();
        for selection in selections {
            if chosen
                .insert(selection.member_id.as_str(), selection)
                .is_some()
            {
                return Err(ServiceError::Fault("layout.duplicate_selection"));
            }
            if !by_id.contains_key(&selection.member_id) {
                return Err(ServiceError::Stale("photo_set.member_missing"));
            }
        }
        let remaining = lumicraft_core::photo_layout::MAX_PENDING_PHOTOS
            .saturating_sub(record.document.pending.len());
        if chosen.len() > remaining {
            return Err(ServiceError::Fault("layout.capacity"));
        }
        let mut photos = Vec::with_capacity(chosen.len());
        // 按组序写入，不按选择点击顺序重排。
        for member in &set.members {
            let Some(selection) = chosen.get(member.member_id.as_str()) else {
                continue;
            };
            let row = by_id
                .get(&member.member_id)
                .ok_or(ServiceError::Stale("photo_set.member_missing"))?;
            let content_id = row["contentId"].as_str().unwrap_or_default();
            if content_id.is_empty() || row["importable"] != true {
                return Err(ServiceError::Fault("photo_set.member_unverified"));
            }
            let current_variant = row["variantId"].as_str().unwrap_or_default();
            let current_token = row["variantToken"].as_str().unwrap_or_default();
            let current_revision = row["revision"].as_u64().unwrap_or(0);
            if current_variant != selection.variant_id
                || current_token != selection.variant_token
                || current_revision != selection.revision
            {
                return Err(ServiceError::Stale("photo_set.member_version_changed"));
            }
            let usable = row["usable"] == true;
            let mut photo = lumicraft_core::PendingPhoto {
                content_id: content_id.to_string(),
                variant_id: current_variant.to_string(),
                revision: current_revision,
                display_name: member.display_name.clone(),
                item_id: format!(
                    "set:{}:{}:{}:{}",
                    set_id, member.member_id, current_variant, current_revision
                ),
                source_photo_id: member.member_id.clone(),
                source_revision: current_revision,
                verified: usable,
                unavailable_reason: if usable {
                    String::new()
                } else {
                    row["reason"]
                        .as_str()
                        .unwrap_or("source.unavailable")
                        .to_string()
                },
            };
            // V4-19 任务4 · 带入阶段持久保存可重查来源：登记来源路径并冻结确切
            // 确认文档（或原片基线）。单项失败保留条目但标为未验（原因随条目
            // 展示），其余成员继续带入。
            if usable {
                match self.freeze_set_member_source(
                    &archive,
                    member,
                    content_id,
                    current_variant,
                    current_revision,
                ) {
                    Ok(()) => {}
                    Err(reason) => {
                        photo.verified = false;
                        photo.unavailable_reason = reason;
                    }
                }
            }
            photos.push(photo);
        }
        if photos.len() != chosen.len() {
            return Err(ServiceError::Stale("photo_set.member_missing"));
        }
        let display_name = record.display_name.clone();
        let revision = self.layout_add_pending_batch(
            asset_id,
            expected_asset_revision,
            &photos,
            &display_name,
        )?;
        Ok(serde_json::json!({
            "assetId": asset_id,
            "revision": revision,
            "imported": photos.len(),
            "setId": set_id,
            "setRevision": set.revision,
        }))
    }

    /// V4-19 任务4 · 组图带入时冻结成员来源：登记路径 + 持久保存确切确认文档
    /// 或原片基线，重开与来源工作区关闭后仍可解析。失败返回稳定原因。
    fn freeze_set_member_source(
        &self,
        archive: &std::sync::Arc<crate::archive::Archive>,
        member: &crate::archive::PhotoSetMemberRecord,
        content_id: &str,
        variant_id: &str,
        revision: u64,
    ) -> Result<(), String> {
        let Some(expected) = member.expected_binding() else {
            return Err("photo_set.member_unverified".to_string());
        };
        if expected.sha256 != content_id {
            return Err("photo_set.member_unverified".to_string());
        }
        let prepared = self
            .prepare_source_expected(&member.path, Some(&expected))
            .map_err(|e| match &e {
                ServiceError::Io(io) if io.code() == lumicraft_io::IoErrorCode::NotFound => {
                    "source.missing".to_string()
                }
                ServiceError::Fault("source.identity_mismatch") => "source.mismatch".to_string(),
                other => other.stable_code(),
            })?;
        let extent = prepared.info.effective_size;
        let kind = prepared.info.source_kind;
        archive
            .ensure_source_binding(&expected)
            .map_err(|_| "layout.freeze_failed".to_string())?;
        let document = if variant_id.is_empty() {
            // 原片基线：按确认的原片解释冻结（HDR 源带初始分支）。
            match &prepared.session.source().hdr {
                Some(info) if info.expandable => {
                    lumicraft_core::EditDocument::baseline_for_hdr(info.branch, info.sdr_base)
                }
                _ => lumicraft_core::EditDocument::baseline(),
            }
        } else {
            let probe = lumicraft_core::PhotoBinding {
                content_id: content_id.to_string(),
                variant_id: variant_id.to_string(),
                revision,
                crop_width: 1,
                crop_height: 1,
                input_interpretation: String::new(),
                imaging_deps: String::new(),
            };
            crate::layout_flow::load_frozen_binding_document(
                archive, &expected, &probe, kind, extent,
            )
            .map_err(|e| e.stable_code())?
        };
        document
            .validate(extent, kind)
            .map_err(|_| "layout.freeze_failed".to_string())?;
        archive
            .store_layout_confirmed_document(content_id, variant_id, revision, &document)
            .map_err(|_| "layout.freeze_failed".to_string())
    }
}

/// V4-09/3.4：排版带入的一项选择（来自核对清单的成员与版本身份）。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutHandoffSelection {
    pub member_id: String,
    #[serde(default)]
    pub variant_id: String,
    #[serde(default)]
    pub variant_token: String,
    #[serde(default)]
    pub revision: u64,
}

/// V4-09/2.5：从组图成员打开指定版本的请求。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoSetMemberOpenReq {
    pub set_id: String,
    pub member_id: String,
    pub expected_revision: u64,
    #[serde(default)]
    pub expected_variant_token: Option<String>,
    #[serde(default)]
    pub from_original: bool,
    #[serde(default)]
    pub new_variant_name: Option<String>,
}

/// 打开结果：路径 + 会话回执 + 实际进入的版本身份。
#[derive(Debug, Clone)]
pub struct PhotoSetMemberOpenResult {
    pub path: PathBuf,
    pub info: OpenInfo,
    pub variant_id: String,
    pub variant_name: String,
    pub from_original: bool,
}

fn baseline_document(session: &crate::Session) -> EditDocument {
    match &session.source().hdr {
        Some(info) if info.expandable => EditDocument::baseline_for_hdr(info.branch, info.sdr_base),
        _ => EditDocument::baseline(),
    }
}

fn verified_relink_binding(
    service: &EditorService,
    candidate_path: &Path,
    expected: &SourceBinding,
) -> Result<SourceBinding, ServiceError> {
    let max_bytes = service.budget.config().max_source_bytes;
    let still_current = || true;
    match crate::verify::verify_source(
        candidate_path,
        None,
        Some(expected),
        max_bytes,
        &still_current,
    ) {
        Verification::Verified(binding) => Ok(binding),
        Verification::Missing => Err(ServiceError::Fault("photo_set.source_missing")),
        Verification::Mismatch | Verification::Unverified(_) => {
            Err(ServiceError::Stale("photo_set.source_mismatch"))
        }
        Verification::Retryable(error) => Err(error),
    }
}

fn variant_header_for(
    archive: &crate::archive::Archive,
    binding: &SourceBinding,
    variant_id: &str,
) -> Result<crate::archive::VariantEntry, ServiceError> {
    archive
        .list_variants(binding)
        .map_err(ServiceError::Archive)?
        .into_iter()
        .find(|entry| entry.variant_id == variant_id)
        .ok_or(ServiceError::Stale("photo_set.variant_missing"))
}

fn png_ihdr_size(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[..8] != b"\x89PNG\r\n\x1a\n" || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(png[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(png[20..24].try_into().ok()?);
    Some((width, height))
}
