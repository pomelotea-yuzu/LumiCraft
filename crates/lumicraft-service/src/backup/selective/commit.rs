//! V4-22/任务 8–9 · 选择性恢复的文件发布与单档库事务写入。
//!
//! 确认只提交计划标识：服务重新核验并重算计划，计划变化或存在受阻项时拒绝并要求重看。
//! 文件先分批核对目标卷条件，再在各目标卷暂存与原子无覆盖发布；随后在一个档库事务中
//! 写入来源绑定、照片方案、排版作品、共享确认文档、档库对象引用与结果回执。

//! 按操作 ID 返回原回执；未选作品、原指针与队列保持原状。

#![allow(clippy::missing_errors_doc, clippy::too_many_lines)]

use std::collections::{BTreeMap, BTreeSet};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use lumicraft_core::{
    ENGINE_VERSION, EditDocument, ImageVersions, LayoutDocument, LayoutNode, LayoutNodeKind,
    PendingPhoto, PhotoBinding,
};
use rusqlite::{OptionalExtension as _, params};
use serde::{Deserialize, Serialize};

use super::deps::{DependencyCandidate, DependencyKind};
use super::plan::{PlanAction, ResourcePlan, SelectivePlan};
use super::publish::{
    IntentFile, PublishEnvironment, PublishIntent, file_sha256, publish_file_no_overwrite,
};
use super::verify::SelectiveVerification;
use crate::ServiceError;
use crate::archive::{self, Archive};

/// 确认请求：只提交已生成计划的标识。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectiveConfirmReq {
    pub plan_id: String,
}

/// 恢复结果中的一个项目。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreResultItem {
    pub item_id: String,
    pub item_kind: String,
    pub display_name: String,
    pub action: String,
    pub status: String,
    pub target_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_variant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// 一次确认的完整结果（也是写入回执的内容）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectiveRestoreResult {
    pub op_id: String,
    pub candidate_id: String,
    pub target_generation: String,
    pub plan_digest: String,
    pub created_at: i64,
    pub items: Vec<RestoreResultItem>,
}

struct FileOp {
    role: &'static str,
    identity: String,
    source: PathBuf,
    target: PathBuf,
    expected_sha256: String,
    bytes: u64,
}

#[derive(Clone)]
struct PhotoMapEntry {
    target_variant_id: String,
    target_revision: u64,
    document_digest: String,
}

struct LutPlanEntry {
    asset_id: String,
    name: String,
    content_sha256: String,
    interpretation: String,
    size_bytes: u64,
    location: String,
}

fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

fn fault(code: &'static str) -> ServiceError {
    ServiceError::Fault(code)
}

fn doc_digest(document: &EditDocument) -> String {
    lumicraft_core::plan::digest(&document.canonical_parts())
}

fn default_versions(schema: u32) -> ImageVersions {
    let engine = match schema {
        5 => "0.6.0",
        10 => "0.11.0",
        13 => "0.14.0",
        26 => "0.28.0",
        _ => ENGINE_VERSION,
    };
    ImageVersions {
        engine: engine.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

fn parse_versions(text: Option<&str>, schema: u32) -> ImageVersions {
    if let Some(text) = text
        && let Ok(versions) = serde_json::from_str::<ImageVersions>(text)
        && versions.accepts_document_schema(schema)
    {
        return versions;
    }
    default_versions(schema)
}

fn primary_payload(
    verification: &SelectiveVerification,
    kind: DependencyKind,
    identity: &str,
) -> Option<String> {
    verification
        .dependencies
        .iter()
        .find(|dep| {
            dep.kind == kind
                && dep.identity.eq_ignore_ascii_case(identity)
                && dep.payload_path.is_some()
        })
        .and_then(|dep| dep.payload_path.clone())
}

fn payload_source_path(
    candidate: &DependencyCandidate,
    payload_path: &str,
) -> Result<PathBuf, ServiceError> {
    let root = candidate
        .bundle_root
        .as_deref()
        .ok_or_else(|| fault("selective.payload_missing"))?;
    let rel = super::candidate::open_payload_file_path(root, payload_path)
        .map_err(|_| fault("selective.payload_missing"))?;
    Ok(rel)
}

#[allow(clippy::too_many_lines)]
fn build_file_ops(
    candidate: &DependencyCandidate,
    verification: &SelectiveVerification,
    plan: &SelectivePlan,
    workspace: &Path,
    luts: &mut BTreeMap<(String, String), LutPlanEntry>,
) -> Result<Vec<FileOp>, ServiceError> {
    let mut ops = Vec::new();
    for resource in &plan.resources {
        match resource.kind {
            DependencyKind::Original => {
                if matches!(resource.action, PlanAction::AddNew | PlanAction::AddCopy) {
                    let identity = resource.identity.to_ascii_lowercase();
                    let Some(payload) =
                        primary_payload(verification, DependencyKind::Original, &identity)
                    else {
                        continue; // 外部已核验原片直接引用，不复制
                    };
                    let Some(target) = resource.landing_path.as_deref() else {
                        return Err(fault("selective.target_path"));
                    };
                    let source = payload_source_path(candidate, &payload)?;
                    let bytes = std::fs::metadata(&source)
                        .map_err(|_| fault("selective.payload_missing"))?
                        .len();
                    ops.push(FileOp {
                        role: "original",
                        identity,
                        source,
                        target: PathBuf::from(target),
                        expected_sha256: resource.identity.to_ascii_lowercase(),
                        bytes,
                    });
                }
            }
            DependencyKind::Lut if resource.action == PlanAction::AddNew => {
                let identity = resource.identity.to_ascii_lowercase();
                let interpretation = resource
                    .interpretation
                    .clone()
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let Some(payload) = primary_payload(verification, DependencyKind::Lut, &identity)
                else {
                    return Err(fault("selective.payload_missing"));
                };
                let source = payload_source_path(candidate, &payload)?;
                let bytes = std::fs::metadata(&source)
                    .map_err(|_| fault("selective.payload_missing"))?
                    .len();
                let asset_id = crate::backup::flow::new_id("lut");
                let location = format!("local-luts/{asset_id}/v1.lut");
                let target = workspace.join(&location);
                let name = resource
                    .target_name
                    .clone()
                    .or_else(|| resource.display_name.clone())
                    .unwrap_or_else(|| "恢复的 LUT".to_string());
                ops.push(FileOp {
                    role: "lut",
                    identity: identity.clone(),
                    source,
                    target: target.clone(),
                    expected_sha256: identity.clone(),
                    bytes,
                });
                luts.insert(
                    (identity.clone(), interpretation.clone()),
                    LutPlanEntry {
                        asset_id,
                        name,
                        content_sha256: identity,
                        interpretation,
                        size_bytes: bytes,
                        location,
                    },
                );
            }
            DependencyKind::CompositionAsset
                if matches!(resource.action, PlanAction::AddNew | PlanAction::AddCopy) =>
            {
                let identity = resource.identity.to_ascii_lowercase();
                let Some(payload) =
                    primary_payload(verification, DependencyKind::CompositionAsset, &identity)
                else {
                    return Err(fault("selective.payload_missing"));
                };
                let source = payload_source_path(candidate, &payload)?;
                let bytes = std::fs::metadata(&source)
                    .map_err(|_| fault("selective.payload_missing"))?
                    .len();
                let expected =
                    file_sha256(&source).ok_or_else(|| fault("selective.payload_missing"))?;
                let target = resource
                    .landing_path
                    .clone()
                    .ok_or_else(|| fault("selective.target_path"))?;
                ops.push(FileOp {
                    role: "composition_asset",
                    identity,
                    source,
                    target: PathBuf::from(target),
                    expected_sha256: expected,
                    bytes,
                });
            }
            DependencyKind::VersionSnapshot
                if matches!(resource.action, PlanAction::AddNew | PlanAction::AddCopy) =>
            {
                let identity = resource.identity.to_ascii_lowercase();
                let Some(payload) =
                    primary_payload(verification, DependencyKind::VersionSnapshot, &identity)
                else {
                    return Err(fault("selective.payload_missing"));
                };
                let source = payload_source_path(candidate, &payload)?;
                let bytes = std::fs::metadata(&source)
                    .map_err(|_| fault("selective.payload_missing"))?
                    .len();
                let expected =
                    file_sha256(&source).ok_or_else(|| fault("selective.payload_missing"))?;
                let target = resource
                    .landing_path
                    .clone()
                    .ok_or_else(|| fault("selective.target_path"))?;
                ops.push(FileOp {
                    role: "version_snapshot",
                    identity,
                    source,
                    target: PathBuf::from(target),
                    expected_sha256: expected,
                    bytes,
                });
            }
            _ => {}
        }
    }
    Ok(ops)
}

fn check_volume_groups(workspace: &Path, ops: &[FileOp]) -> Result<(), ServiceError> {
    let mut by_parent: BTreeMap<PathBuf, u64> = BTreeMap::new();
    for op in ops {
        let parent = op
            .target
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| fault("selective.target_path"))?;
        // 根目录最早存在；若中间目录尚不存在，向上找到可探针的祖先。
        let mut probe = parent.clone();
        let mut needed_dirs = 0_u64;
        while !probe.exists() {
            needed_dirs += 1;
            let Some(next) = probe.parent() else {
                break;
            };
            probe = next.to_path_buf();
        }
        *by_parent.entry(probe).or_insert(0) += op.bytes.saturating_add(needed_dirs * 1024);
    }
    for (parent, needed) in by_parent {
        let env = PublishEnvironment::probe(&parent);
        env.check(needed).map_err(fault)?;
    }
    if ops.is_empty() {
        let _ = workspace;
    }
    Ok(())
}

fn publish_ops(
    workspace: &Path,
    candidate_id: &str,
    op_id: &str,
    plan_digest: &str,
    target_generation: &str,
    target_db_path: &Path,
    ops: &[FileOp],
) -> Result<PublishIntent, ServiceError> {
    let mut intent = PublishIntent {
        op_id: op_id.to_string(),
        candidate_id: candidate_id.to_string(),
        target_generation: target_generation.to_string(),
        target_db_path: target_db_path.to_string_lossy().to_string(),
        plan_digest: plan_digest.to_string(),
        status: "planned".to_string(),
        created_at: now_seconds(),
        files: ops
            .iter()
            .map(|op| IntentFile {
                role: op.role.to_string(),
                identity: op.identity.clone(),
                final_path: op.target.to_string_lossy().to_string(),
                expected_sha256: op.expected_sha256.clone(),
                published: false,
                reused: false,
            })
            .collect(),
    };
    intent.save(workspace)?;
    check_volume_groups(workspace, ops)?;
    for (index, op) in ops.iter().enumerate() {
        let published = publish_file_no_overwrite(&op.source, &op.target, &op.expected_sha256)
            .map_err(ServiceError::Fault)?;
        intent.files[index].published = published;
        intent.files[index].reused = !published;
        intent.save(workspace)?;
    }
    intent.status = "files_published".to_string();
    intent.save(workspace)?;
    Ok(intent)
}

#[allow(clippy::too_many_lines)]
fn load_photo_document(
    tx: &rusqlite::Transaction<'_>,
    variant_id: &str,
    content_id: &str,
    revision: u64,
) -> Result<(EditDocument, ImageVersions), ServiceError> {
    let revision_i64 = i64::try_from(revision).unwrap_or(i64::MAX);
    let confirmed: Option<String> = tx
        .query_row(
            "SELECT document FROM cand.layout_confirmed_document
              WHERE content_id = ?1 COLLATE NOCASE AND variant_id = ?2 AND revision = ?3",
            params![content_id, variant_id, revision_i64],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| fault("selective.candidate_read"))?;
    let text = if let Some(text) = confirmed {
        Some(text)
    } else {
        let direct: Option<String> = tx
            .query_row(
                "SELECT document FROM cand.photo_edit
                  WHERE source_sha256 = ?1 COLLATE NOCASE AND (?2 = '' OR variant_id = ?2)
                    AND revision = ?3 ORDER BY photo_id DESC LIMIT 1",
                params![content_id, variant_id, revision_i64],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| fault("selective.candidate_read"))?;
        if let Some(text) = direct {
            Some(text)
        } else {
            tx.query_row(
                "SELECT document FROM cand.edit_step
                  WHERE variant_id = ?1 AND revision = ?2 ORDER BY ordinal DESC LIMIT 1",
                params![variant_id, revision_i64],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| fault("selective.candidate_read"))?
        }
    };
    let versions_row: Option<String> = tx
        .query_row(
            "SELECT image_versions FROM cand.photo_edit
              WHERE source_sha256 = ?1 COLLATE NOCASE
                AND (?2 = '' OR variant_id = ?2)
              ORDER BY revision DESC, photo_id DESC LIMIT 1",
            params![content_id, variant_id],
            |row| row.get(0),
        )
        .optional()
        .map_err(|_| fault("selective.candidate_read"))?;
    let document = match text {
        Some(text) => serde_json::from_str::<EditDocument>(&text)
            .map_err(|_| fault("selective.candidate_document"))?,
        None => EditDocument::baseline(),
    };
    let versions = parse_versions(versions_row.as_deref(), document.schema);
    Ok((document, versions))
}

fn target_path_for_original(
    resources: &[ResourcePlan],
    content_id: &str,
    source_path: &str,
    fallback: &str,
) -> String {
    let file_name = Path::new(source_path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let matches = |resource: &&ResourcePlan| {
        resource.kind == DependencyKind::Original
            && resource.identity.eq_ignore_ascii_case(content_id)
    };
    resources
        .iter()
        .filter(matches)
        .find(|resource| resource.display_name.as_deref() == Some(file_name.as_str()))
        .or_else(|| {
            resources
                .iter()
                .filter(matches)
                .find(|r| r.landing_path.is_some())
        })
        .and_then(|resource| resource.landing_path.clone())
        .or_else(|| {
            resources
                .iter()
                .filter(matches)
                .find_map(|resource| resource.landing_path.clone())
        })
        .unwrap_or_else(|| fallback.to_string())
}

fn conflict_variant_name(
    tx: &rusqlite::Transaction<'_>,
    path: &Path,
    sha: &str,
    desired: &str,
) -> Result<String, ServiceError> {
    let path_bytes = path.as_os_str().as_bytes();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut stmt = tx
        .prepare("SELECT variant_name FROM main.photo_edit WHERE source_path = ?1 AND source_sha256 = ?2")
        .map_err(|_| fault("selective.target_read"))?;
    let rows = stmt
        .query_map(params![path_bytes, sha], |row| row.get::<_, String>(0))
        .map_err(|_| fault("selective.target_read"))?;
    for name in rows.flatten() {
        used.insert(name);
    }
    if !used.contains(desired) {
        return Ok(desired.to_string());
    }
    for index in 2..10_000_u32 {
        let candidate = format!("{desired} {index}");
        if !used.contains(&candidate) {
            return Ok(candidate);
        }
    }
    Ok(desired.to_string())
}

fn find_map_entry<'a>(
    map: &'a BTreeMap<(String, String, u64), PhotoMapEntry>,
    content_id: &str,
    variant_id: &str,
    revision: u64,
) -> Option<&'a PhotoMapEntry> {
    let content = content_id.to_ascii_lowercase();
    if variant_id.is_empty() {
        let mut found = map
            .iter()
            .filter(|((cid, _, rev), _)| *cid == content && *rev == revision)
            .map(|(_, entry)| entry);
        let first = found.next()?;
        return found.next().is_none().then_some(first).or(Some(first));
    }
    map.get(&(content.clone(), variant_id.to_string(), revision))
        .or_else(|| {
            let mut found = map
                .iter()
                .filter(|((cid, _, rev), _)| *cid == content && *rev == revision)
                .map(|(_, entry)| entry);
            let first = found.next()?;
            found.next().is_none().then_some(first).or(Some(first))
        })
}

fn remap_binding(
    binding: &mut PhotoBinding,
    map: &BTreeMap<(String, String, u64), PhotoMapEntry>,
) -> Result<(), ServiceError> {
    let entry = find_map_entry(
        map,
        &binding.content_id,
        &binding.variant_id,
        binding.revision,
    )
    .ok_or_else(|| fault("selective.remap_missing"))?;
    binding.variant_id = entry.target_variant_id.clone();
    binding.revision = entry.target_revision;
    binding.imaging_deps = entry.document_digest.clone();
    Ok(())
}

fn remap_layout_node(
    node: &mut LayoutNode,
    map: &BTreeMap<(String, String, u64), PhotoMapEntry>,
) -> Result<(), ServiceError> {
    match &mut node.kind {
        LayoutNodeKind::Frame { binding, .. } => {
            if let Some(binding) = binding.as_mut() {
                remap_binding(binding, map)?;
            }
        }
        LayoutNodeKind::Foreground(content) => {
            if let Some(binding) = content.binding.as_mut() {
                remap_binding(binding, map)?;
            }
        }
        _ => {}
    }
    for child in &mut node.children {
        remap_layout_node(child, map)?;
    }
    Ok(())
}

fn remap_pending(
    pending: &mut PendingPhoto,
    map: &BTreeMap<(String, String, u64), PhotoMapEntry>,
    selected_photo: &BTreeMap<String, PhotoMapEntry>,
) -> Result<(), ServiceError> {
    let content = pending.content_id.to_ascii_lowercase();
    let mut entry = map
        .iter()
        .find(|((cid, variant, rev), _)| {
            *cid == content
                && variant == &pending.variant_id
                && *rev == pending.source_revision.max(pending.revision)
        })
        .map(|(_, entry)| entry);
    if entry.is_none() {
        entry = map
            .iter()
            .find(|((cid, _, rev), _)| {
                *cid == content && *rev == pending.source_revision.max(pending.revision)
            })
            .map(|(_, entry)| entry);
    }
    if entry.is_none() {
        entry = selected_photo.get(&content);
    }
    let entry = entry.ok_or_else(|| fault("selective.remap_missing"))?;
    pending.variant_id = entry.target_variant_id.clone();
    pending.revision = entry.target_revision;
    pending.source_revision = entry.target_revision;
    pending.verified = true;
    pending.unavailable_reason.clear();
    Ok(())
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub fn execute_commit(
    service: &crate::EditorService,
    archive: &Archive,
    workspace: &Path,
    candidate: &DependencyCandidate,
    verification: &SelectiveVerification,
    plan: &SelectivePlan,
    op_id: &str,
    plan_digest: &str,
) -> Result<SelectiveRestoreResult, ServiceError> {
    if plan.verification.blocked_item_ids.iter().any(|id| {
        plan.items
            .iter()
            .any(|item| item.item_id == *id && item.action != PlanAction::Skip)
    }) || plan
        .items
        .iter()
        .any(|item| item.action == PlanAction::Blocked)
    {
        return Err(ServiceError::Stale("selective.plan_blocked"));
    }
    let active_items: Vec<&super::plan::ItemPlan> = plan
        .items
        .iter()
        .filter(|item| !matches!(item.action, PlanAction::Skip | PlanAction::Blocked))
        .collect();
    if active_items.is_empty() {
        return Err(fault("selective.nothing_to_restore"));
    }
    let target_db_path = workspace.join(archive::DB_FILE_NAME);
    let target_generation = {
        let conn = archive
            .connection()
            .map_err(|_| fault("selective.target_busy"))?;
        archive::selective_store::library_generation(&conn)
            .map_err(|_| fault("selective.target_generation"))?
    };
    // 重复确认：按操作 ID 返回原回执。
    {
        let conn = archive
            .connection()
            .map_err(|_| fault("selective.target_busy"))?;
        let existing: Option<String> = conn
            .query_row(
                "SELECT result_json FROM selective_restore_receipt WHERE op_id = ?1",
                params![op_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| fault("selective.receipt_probe"))?;
        if let Some(json) = existing
            && let Ok(result) = serde_json::from_str::<SelectiveRestoreResult>(&json)
        {
            return Ok(result);
        }
    }
    let mut luts: BTreeMap<(String, String), LutPlanEntry> = BTreeMap::new();
    let ops = build_file_ops(candidate, verification, plan, workspace, &mut luts)?;
    let protected_identities: Vec<String> = verification
        .dependencies
        .iter()
        .filter(|dep| {
            dep.availability == super::deps::DependencyAvailability::Verified
                && matches!(
                    dep.kind,
                    DependencyKind::Lut
                        | DependencyKind::CompositionAsset
                        | DependencyKind::VersionSnapshot
                        | DependencyKind::GenerativeObject
                )
        })
        .map(|dep| dep.identity.clone())
        .collect();
    let _protection = service
        .protect_resource_identities(op_id, "selective_restore", protected_identities)
        .map_err(|_| fault("selective.resource_retired"))?;
    let mut intent = publish_ops(
        workspace,
        &candidate.candidate_id,
        op_id,
        plan_digest,
        &target_generation,
        &target_db_path,
        &ops,
    )?;

    // 候选快照只读附加到目标连接，用于事务内读取文档与复制档库对象。
    let staged_text = candidate.staged_snapshot.to_string_lossy().to_string();
    let mut guard = archive
        .connection()
        .map_err(|_| fault("selective.target_busy"))?;
    guard
        .execute("ATTACH DATABASE ?1 AS cand", params![staged_text])
        .map_err(|_| fault("selective.candidate_attach"))?;
    let result = (|| -> Result<SelectiveRestoreResult, ServiceError> {
        let tx = guard
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(|_| fault("selective.tx_begin"))?;
        let existing: Option<String> = tx
            .query_row(
                "SELECT result_json FROM selective_restore_receipt WHERE op_id = ?1",
                params![op_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(|_| fault("selective.receipt_probe"))?;
        if let Some(json) = existing
            && let Ok(result) = serde_json::from_str::<SelectiveRestoreResult>(&json)
        {
            tx.commit().map_err(|_| fault("selective.tx_commit"))?;
            return Ok(result);
        }
        let current_generation = archive::selective_store::library_generation(&tx)
            .map_err(|_| fault("selective.target_generation"))?;
        if current_generation != target_generation {
            return Err(ServiceError::Stale("selective.target_changed"));
        }
        let now = now_seconds();
        // 1) 新增受管 LUT 登记。
        for ((identity, interpretation), lut) in &luts {
            let _ = identity;
            let _ = interpretation;
            tx.execute(
                "INSERT INTO main.local_lut
                   (asset_id, name, content_sha256, interpretation, size_bytes, location, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    lut.asset_id,
                    lut.name,
                    lut.content_sha256,
                    lut.interpretation,
                    i64::try_from(lut.size_bytes).unwrap_or(i64::MAX),
                    lut.location,
                    now
                ],
            )
            .map_err(|_| fault("selective.lut_insert"))?;
        }
        // 2) 逐项复制引用的档库对象（带归属，保持原 object_id）。
        for dep in &verification.dependencies {
            let Some(table) = dep.kind.archive_table() else {
                continue;
            };
            if dep.availability != super::deps::DependencyAvailability::Verified {
                continue;
            }
            let referenced = dep.referenced_by.iter().any(|reference| {
                active_items
                    .iter()
                    .any(|item| item.item_id == reference.item_id)
            });
            if !referenced {
                continue;
            }
            let sql = format!(
                "INSERT OR IGNORE INTO main.{table} SELECT * FROM cand.{table} WHERE object_id = ?1"
            );
            tx.execute(&sql, params![dep.identity])
                .map_err(|_| fault("selective.object_copy"))?;
        }
        // 3) 需要恢复（或作为依赖附带）的照片修订。
        let mut photo_inputs: Vec<&super::plan::PhotoInputPlan> = Vec::new();
        for item in &active_items {
            for input in &plan.photo_inputs {
                if input.item_ids.iter().any(|id| id == &item.item_id)
                    && !photo_inputs
                        .iter()
                        .any(|existing| std::ptr::eq(*existing, input))
                {
                    photo_inputs.push(input);
                }
            }
        }
        let mut map: BTreeMap<(String, String, u64), PhotoMapEntry> = BTreeMap::new();
        let mut selected_photo_map: BTreeMap<String, PhotoMapEntry> = BTreeMap::new();
        for input in &photo_inputs {
            let content = input.content_id.to_ascii_lowercase();
            let (document, versions) =
                load_photo_document(&tx, &input.variant_id, &content, input.revision)?;
            let digest = doc_digest(&document);
            if matches!(input.action, PlanAction::Reuse | PlanAction::Skip) {
                if input.action == PlanAction::Reuse {
                    let target_variant = input
                        .target_variant_id
                        .clone()
                        .ok_or_else(|| fault("selective.remap_missing"))?;
                    let target_revision = input.target_revision.unwrap_or(0);

                    let entry = PhotoMapEntry {
                        target_variant_id: target_variant.clone(),
                        target_revision,
                        document_digest: digest,
                    };
                    // 目标已有确认文档若缺则补齐；只按新键插入，不覆盖既有内容。
                    let document_json = serde_json::to_string(&document)
                        .map_err(|_| fault("selective.document_encode"))?;
                    tx.execute(
                        "INSERT OR IGNORE INTO main.layout_confirmed_document
                           (content_id, variant_id, revision, document_schema, document, created_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![
                            content,
                            target_variant,
                            i64::try_from(target_revision).unwrap_or(i64::MAX),
                            i64::from(document.schema),
                            document_json,
                            now
                        ],
                    )
                    .map_err(|_| fault("selective.confirmed_insert"))?;
                    map.insert(
                        (content.clone(), input.variant_id.clone(), input.revision),
                        entry.clone(),
                    );
                    selected_photo_map.insert(content, entry);
                }
                continue;
            }
            let target_path_text = target_path_for_original(
                &plan.resources,
                &content,
                &input.source_path,
                &input.source_path,
            );
            let target_path = PathBuf::from(&target_path_text);
            let path_bytes = target_path.as_os_str().as_bytes().to_vec();
            let existing_source: Option<(i64, String)> = tx
                .query_row(
                    "SELECT source_id, current_variant_id FROM main.photo_source
                      WHERE source_path = ?1 AND source_sha256 = ?2 COLLATE NOCASE",
                    params![path_bytes.as_slice(), content],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional()
                .map_err(|_| fault("selective.source_probe"))?;
            let new_source = existing_source.is_none();
            let source_id = if let Some((id, _)) = existing_source {
                id
            } else {
                tx.execute(
                    "INSERT INTO main.photo_source (source_path, source_sha256, current_variant_id)
                     VALUES (?1, ?2, '')",
                    params![path_bytes.as_slice(), content],
                )
                .map_err(|_| fault("selective.source_insert"))?;
                tx.last_insert_rowid()
            };
            let desired_name = input
                .target_name
                .clone()
                .or_else(|| input.display_name.clone())
                .unwrap_or_else(|| "默认方案".to_string());
            let name = conflict_variant_name(&tx, &target_path, &content, &desired_name)?;
            let variant_id = crate::backup::flow::new_id("v");
            let token = crate::backup::flow::new_id("r");
            let document_json =
                serde_json::to_string(&document).map_err(|_| fault("selective.document_encode"))?;
            let versions_json =
                serde_json::to_string(&versions).map_err(|_| fault("selective.versions_encode"))?;
            tx.execute(
                "INSERT INTO main.photo_edit
                   (source_id, source_path, source_sha256, variant_id, variant_name, revision,
                    revision_token, document_schema, image_versions, document, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8, ?9, ?10)",
                params![
                    source_id,
                    path_bytes.as_slice(),
                    content,
                    variant_id,
                    name,
                    token,
                    i64::from(document.schema),
                    versions_json,
                    document_json,
                    now
                ],
            )
            .map_err(|_| fault("selective.photo_insert"))?;
            let _photo_id = tx.last_insert_rowid();
            tx.execute(
                "INSERT OR REPLACE INTO main.edit_step
                   (step_id, variant_id, ordinal, revision, document_schema, image_versions,
                    document, content_key, created_at)
                 VALUES ('s0', ?1, 0, 1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    variant_id,
                    i64::from(document.schema),
                    versions_json,
                    document_json,
                    document.content_key(),
                    now
                ],
            )
            .map_err(|_| fault("selective.history_insert"))?;
            tx.execute(
                "INSERT OR REPLACE INTO main.history_position
                   (variant_id, current_step_id, undo_stack, redo_stack, next_step, revision,
                    revision_token, updated_at)
                 VALUES (?1, 's0', '[]', '[]', 1, 1, ?2, ?3)",
                params![variant_id, token, now],
            )
            .map_err(|_| fault("selective.history_position"))?;
            if new_source {
                tx.execute(
                    "UPDATE main.photo_source SET current_variant_id = ?1 WHERE source_id = ?2",
                    params![variant_id, source_id],
                )
                .map_err(|_| fault("selective.source_pointer"))?;
            }
            tx.execute(
                "INSERT OR IGNORE INTO main.layout_confirmed_document
                   (content_id, variant_id, revision, document_schema, document, created_at)
                 VALUES (?1, ?2, 1, ?3, ?4, ?5)",
                params![
                    content,
                    variant_id,
                    i64::from(document.schema),
                    document_json,
                    now
                ],
            )
            .map_err(|_| fault("selective.confirmed_insert"))?;
            let entry = PhotoMapEntry {
                target_variant_id: variant_id,
                target_revision: 1,
                document_digest: digest,
            };
            map.insert(
                (content.clone(), input.variant_id.clone(), input.revision),
                entry.clone(),
            );
            selected_photo_map.insert(content, entry);
        }
        // 4) 排版作品：重绑画框/前景/待放照片后写入新副本。
        let mut item_targets: BTreeMap<String, (String, Option<String>, u64)> = BTreeMap::new();
        for item in &active_items {
            if item.item_kind != "layout" {
                continue;
            }
            if item.action == PlanAction::Reuse {
                let target_id = item
                    .target_resource
                    .as_deref()
                    .and_then(|resource| resource.strip_prefix("layout:"))
                    .map(|rest| rest.split('@').next().unwrap_or(rest).to_string())
                    .unwrap_or_default();
                let rev = item.target_revision.unwrap_or(0);
                item_targets.insert(item.item_id.clone(), (target_id.clone(), None, rev));
                continue;
            }
            let asset_id = item.item_id.trim_start_matches("layout:");
            let text: String = tx
                .query_row(
                    "SELECT document FROM cand.layout_asset WHERE asset_id = ?1 AND kind = 'work'",
                    params![asset_id],
                    |row| row.get(0),
                )
                .optional()
                .map_err(|_| fault("selective.candidate_read"))?
                .ok_or_else(|| fault("selective.candidate_read"))?;
            let mut document = serde_json::from_str::<LayoutDocument>(&text)
                .map_err(|_| fault("selective.layout_decode"))?;
            remap_layout_node(&mut document.root, &map)?;
            for pending in &mut document.pending {
                remap_pending(pending, &map, &selected_photo_map)?;
            }
            let new_asset_id = crate::backup::flow::new_id("la");
            let token = crate::backup::flow::new_id("l");
            let display_name = item
                .target_name
                .clone()
                .unwrap_or_else(|| item.display_name.clone());
            let document_json =
                serde_json::to_string(&document).map_err(|_| fault("selective.layout_encode"))?;
            let content_key = document.identity();
            tx.execute(
                "INSERT INTO main.layout_asset
                   (asset_id, kind, display_name, revision, revision_token, document_schema,
                    engine, document, content_key, view_state, created_at, updated_at)
                 VALUES (?1, 'work', ?2, 1, ?3, ?4, ?5, ?6, ?7, '', ?8, ?8)",
                params![
                    new_asset_id,
                    display_name,
                    token,
                    i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION),
                    lumicraft_core::LAYOUT_ENGINE_VERSION,
                    document_json,
                    content_key,
                    now
                ],
            )
            .map_err(|_| fault("selective.layout_insert"))?;
            tx.execute(
                "INSERT INTO main.layout_step
                   (step_id, asset_id, ordinal, revision, document_schema, engine, document,
                    content_key, created_at)
                 VALUES ('s0', ?1, 0, 1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    new_asset_id,
                    i64::from(lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION),
                    lumicraft_core::LAYOUT_ENGINE_VERSION,
                    document_json,
                    content_key,
                    now
                ],
            )
            .map_err(|_| fault("selective.layout_step"))?;
            tx.execute(
                "INSERT INTO main.layout_position
                   (asset_id, current_step_id, undo_stack, redo_stack, next_step, revision, updated_at)
                 VALUES (?1, 's0', '[]', '[]', 1, 1, ?2)",
                params![new_asset_id, now],
            )
            .map_err(|_| fault("selective.layout_position"))?;
            item_targets.insert(item.item_id.clone(), (new_asset_id, None, 1));
        }
        // 5) 结果条目与回执。
        let mut result_items = Vec::new();
        for item in &plan.items {
            if item.action == PlanAction::Skip {
                result_items.push(RestoreResultItem {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    action: "skip".to_string(),
                    status: "skipped".to_string(),
                    target_id: String::new(),
                    target_variant_id: None,
                    target_revision: None,
                    reason: Some("user_skip".to_string()),
                });
                continue;
            }
            if item.item_kind == "layout" {
                let (target_id, _, revision) = item_targets
                    .get(&item.item_id)
                    .cloned()
                    .ok_or_else(|| fault("selective.result_missing"))?;
                result_items.push(RestoreResultItem {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    action: action_text(item.action),
                    status: if item.action == PlanAction::Reuse {
                        "reused".to_string()
                    } else {
                        "added".to_string()
                    },
                    target_id,
                    target_variant_id: None,
                    target_revision: Some(revision),
                    reason: item.reason.clone(),
                });
            } else {
                let input = plan
                    .photo_inputs
                    .iter()
                    .find(|input| input.item_ids.iter().any(|id| id == &item.item_id))
                    .ok_or_else(|| fault("selective.result_missing"))?;
                let content = input.content_id.to_ascii_lowercase();
                let entry = map
                    .get(&(content.clone(), input.variant_id.clone(), input.revision))
                    .or_else(|| selected_photo_map.get(&content))
                    .ok_or_else(|| fault("selective.result_missing"))?;
                result_items.push(RestoreResultItem {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    action: action_text(item.action),
                    status: if item.action == PlanAction::Reuse {
                        "reused".to_string()
                    } else {
                        "added".to_string()
                    },
                    target_id: entry.target_variant_id.clone(),
                    target_variant_id: Some(entry.target_variant_id.clone()),
                    target_revision: Some(entry.target_revision),
                    reason: item.reason.clone(),
                });
            }
        }
        let result = SelectiveRestoreResult {
            op_id: op_id.to_string(),
            candidate_id: candidate.candidate_id.clone(),
            target_generation: target_generation.clone(),
            plan_digest: plan_digest.to_string(),
            created_at: now,
            items: result_items,
        };
        let result_json =
            serde_json::to_string(&result).map_err(|_| fault("selective.result_encode"))?;
        tx.execute(
            "INSERT INTO main.selective_restore_receipt
               (op_id, candidate_id, target_generation, plan_digest, status, result_json, created_at)
             VALUES (?1, ?2, ?3, ?4, 'committed', ?5, ?6)",
            params![
                result.op_id,
                result.candidate_id,
                result.target_generation,
                result.plan_digest,
                result_json,
                now
            ],
        )
        .map_err(|_| fault("selective.receipt_insert"))?;
        tx.commit().map_err(|_| fault("selective.tx_commit"))?;
        Ok(result)
    })();
    let _ = guard.execute("DETACH DATABASE cand", []);
    drop(guard);
    match result {
        Ok(result) => {
            intent.status = "committed".to_string();
            let _ = intent.save(workspace);
            Ok(result)
        }
        Err(error) => {
            if intent.status == "files_published" {
                let _ = intent.save(workspace);
            }
            Err(error)
        }
    }
}

fn action_text(action: PlanAction) -> String {
    match action {
        PlanAction::AddNew => "add_new",
        PlanAction::AddVariant => "add_variant",
        PlanAction::AddCopy => "add_copy",
        PlanAction::Reuse => "reuse",
        PlanAction::Skip => "skip",
        PlanAction::Blocked => "blocked",
    }
    .to_string()
}
