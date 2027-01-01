//! V4-22/任务 6 · 目标库比较与冲突计划。
//!
//! 在只读候选快照与目标档库只读视图上比较所选照片、排版作品与资源：命中同一已有
//! 修订或受管资源时列出实际复用身份；同一原片不同修法挂为新方案；同名异内容或同名
//! 作品给出另名落点并保留跳过选项；同内容不同 LUT 成像解释不合并；同字节独立原片
//! 下的基线/歧义给出明确诊断。计划不写目标档库、受管资源或输出目录。

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use lumicraft_core::{EditDocument, LayoutDocument, LayoutNode, LayoutNodeKind};
use rusqlite::{Connection, OpenFlags, OptionalExtension as _, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::catalog::{photo_display_name, source_display_name};
use super::deps::{
    DependencyAvailability, DependencyCandidate, DependencyKind, DependencySource,
    ResolvedPhotoInput,
};
use super::verify::{SelectiveVerification, SelectiveVerifyReq};
use crate::ServiceError;

/// 目标库比较与冲突计划请求（与逐项核验共用候选、选择与重连输入）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SelectivePlanReq {
    #[serde(default)]
    pub candidate_id: Option<String>,
    pub selected_item_ids: Vec<String>,
    #[serde(default)]
    pub reconnects: Vec<super::verify::SelectiveReconnect>,
    /// 选择跳过确认的项目条目标识。
    #[serde(default)]
    pub skipped_item_ids: Vec<String>,
    /// 为新增/新方案/另名副本指定自定义名称。
    #[serde(default)]
    pub renames: Vec<PlanRename>,
}

/// 条目改名输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlanRename {
    pub item_id: String,
    pub name: String,
}

impl From<&SelectivePlanReq> for SelectiveVerifyReq {
    fn from(req: &SelectivePlanReq) -> Self {
        Self {
            candidate_id: req.candidate_id.clone(),
            selected_item_ids: req.selected_item_ids.clone(),
            reconnects: req.reconnects.clone(),
        }
    }
}

/// 计划动作：新增、挂为新方案、另名副本、复用、跳过或受阻。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanAction {
    AddNew,
    AddVariant,
    AddCopy,
    Reuse,
    Skip,
    Blocked,
}

/// 一条计划诊断（不兼容、歧义、冲突范围等）。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDiagnostic {
    pub code: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// 与目标库已有对象比较的编辑差异摘要（按调整组/版面要素汇总）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditComparison {
    /// `target`：与目标已有对象比较；`no_target`：目标无同源对象；`unreadable`：正文不可读。
    pub basis: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_resource: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_revision: Option<u64>,
    /// 发生变化的调整组/版面要素稳定键；空表示与目标一致。
    pub changed_groups: Vec<String>,
}

/// 所选照片方案或排版作品的目标库比较结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemPlan {
    pub item_id: String,
    pub item_kind: String,
    pub display_name: String,
    pub revision: u64,
    pub action: PlanAction,
    pub options: Vec<PlanAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_resource: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_variant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub edit_comparison: Option<EditComparison>,
}

/// 一个确切照片修订（含被作品附带的修订）的目标库比较结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoInputPlan {
    pub content_id: String,
    pub source_path: String,
    pub variant_id: String,
    pub revision: u64,
    pub document_origin: String,
    pub baseline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub action: PlanAction,
    pub options: Vec<PlanAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_variant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_source_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub item_ids: Vec<String>,
}

/// 一条依赖资源的目标库比较结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourcePlan {
    pub kind: DependencyKind,
    pub identity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interpretation: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    pub action: PlanAction,
    pub options: Vec<PlanAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub landing_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub item_ids: Vec<String>,
}

/// 一次完整计划：目标库信息、逐项处理方式、附带修订、资源落点与诊断。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectivePlan {
    /// 本次计划标识；确认只提交该标识，服务重新核对后使用。
    pub plan_id: String,
    /// 计划内容摘要（不含计划标识），确认时重新核对。
    pub plan_digest: String,
    pub candidate_id: String,
    pub target_library_name: String,
    pub target_library_path: String,
    pub items: Vec<ItemPlan>,
    pub photo_inputs: Vec<PhotoInputPlan>,
    pub resources: Vec<ResourcePlan>,
    pub diagnostics: Vec<PlanDiagnostic>,
    /// 可能移出的现有内容；选择性恢复只新增或连接对象，当前恒为空。
    pub possible_removals: Vec<String>,
    pub verification: SelectiveVerification,
}

struct TargetSource {
    source_id: i64,
    path_text: String,
    sha: String,
}

struct TargetEdit {
    variant_id: String,
    variant_name: String,
    revision: u64,
    path_text: String,
    sha: String,
    digest: Option<String>,
    document: Option<EditDocument>,
}

struct TargetStep {
    variant_id: String,
    revision: u64,
    digest: Option<String>,
}

struct TargetLayout {
    asset_id: String,
    display_name: String,
    revision: u64,
    identity: Option<String>,
    document: Option<LayoutDocument>,
}

struct TargetLut {
    asset_id: String,
    name: String,
    sha: String,
    interpretation: String,
    usable: bool,
}

struct TargetModel {
    sources: Vec<TargetSource>,
    edits: Vec<TargetEdit>,
    steps: Vec<TargetStep>,
    layouts: Vec<TargetLayout>,
    luts: Vec<TargetLut>,
    data_root: PathBuf,
}

fn snapshot_fault() -> ServiceError {
    ServiceError::Fault("selective.plan_snapshot")
}

fn target_fault() -> ServiceError {
    ServiceError::Fault("selective.plan_target")
}

fn display_path(bytes: &[u8]) -> String {
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
        .to_string_lossy()
        .to_string()
}

fn edit_digest(text: &str) -> Option<String> {
    let document = serde_json::from_str::<EditDocument>(text).ok()?;
    Some(lumicraft_core::plan::digest(&document.canonical_parts()))
}

fn file_digest(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = std::io::Read::read(&mut file, &mut buffer).ok()?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut out = String::new();
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    Some(out)
}

impl TargetModel {
    #[allow(clippy::too_many_lines, clippy::collapsible_if)]
    fn open(db_path: &Path, data_root: &Path) -> Result<Self, ServiceError> {
        let mut model = Self {
            sources: Vec::new(),
            edits: Vec::new(),
            steps: Vec::new(),
            layouts: Vec::new(),
            luts: Vec::new(),
            data_root: data_root.to_path_buf(),
        };
        if !db_path.is_file() {
            return Ok(model);
        }
        let conn = Connection::open_with_flags(
            db_path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|_| target_fault())?;
        if let Ok(mut stmt) = conn.prepare(
            "SELECT source_id, source_path, source_sha256 FROM photo_source ORDER BY source_id",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, Option<Vec<u8>>>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            }) {
                for (source_id, path, sha) in rows.flatten() {
                    let path = path.unwrap_or_default();
                    model.sources.push(TargetSource {
                        source_id,
                        path_text: display_path(&path),
                        sha: sha.unwrap_or_default().to_ascii_lowercase(),
                    });
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare(
            "SELECT variant_id, variant_name, revision, source_path, source_sha256, document
               FROM photo_edit ORDER BY photo_id",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<Vec<u8>>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, Option<String>>(5)?,
                ))
            }) {
                for (variant_id, variant_name, revision, path, sha, document) in rows.flatten() {
                    let parsed = document
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<EditDocument>(text).ok());
                    let digest = parsed
                        .as_ref()
                        .map(|doc| lumicraft_core::plan::digest(&doc.canonical_parts()));
                    model.edits.push(TargetEdit {
                        variant_id,
                        variant_name,
                        revision: u64::try_from(revision.max(0)).unwrap_or(0),
                        path_text: display_path(&path.unwrap_or_default()),
                        sha: sha.unwrap_or_default().to_ascii_lowercase(),
                        digest,
                        document: parsed,
                    });
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare("SELECT variant_id, revision, document FROM edit_step") {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, Option<String>>(2)?,
                ))
            }) {
                for (variant_id, revision, document) in rows.flatten() {
                    model.steps.push(TargetStep {
                        variant_id,
                        revision: u64::try_from(revision.max(0)).unwrap_or(0),
                        digest: document.as_deref().and_then(edit_digest),
                    });
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare(
            "SELECT asset_id, display_name, revision, document FROM layout_asset
              WHERE kind = 'work' ORDER BY asset_id",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, Option<String>>(3)?,
                ))
            }) {
                for (asset_id, display_name, revision, document) in rows.flatten() {
                    let parsed = document
                        .as_deref()
                        .and_then(|text| serde_json::from_str::<LayoutDocument>(text).ok());
                    let identity = parsed.as_ref().map(LayoutDocument::identity);
                    model.layouts.push(TargetLayout {
                        asset_id,
                        display_name,
                        revision: u64::try_from(revision.max(0)).unwrap_or(0),
                        identity,
                        document: parsed,
                    });
                }
            }
        }
        if let Ok(mut stmt) = conn.prepare(
            "SELECT asset_id, name, content_sha256, interpretation, location
               FROM local_lut ORDER BY asset_id",
        ) {
            if let Ok(rows) = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            }) {
                for (asset_id, name, sha, interpretation, location) in rows.flatten() {
                    let primary = data_root.join(&location);
                    let fallback = data_root.join("workspace").join(&location);
                    let usable = [primary, fallback].into_iter().any(|path| {
                        file_digest(&path).is_some_and(|digest| digest.eq_ignore_ascii_case(&sha))
                    });
                    model.luts.push(TargetLut {
                        asset_id,
                        name,
                        sha: sha.to_ascii_lowercase(),
                        interpretation: interpretation.to_ascii_lowercase(),
                        usable,
                    });
                }
            }
        }
        Ok(model)
    }

    fn source_paths_with_sha(&self, sha: &str) -> BTreeSet<String> {
        self.edits
            .iter()
            .filter(|edit| edit.sha == sha)
            .map(|edit| edit.path_text.clone())
            .chain(
                self.sources
                    .iter()
                    .filter(|source| source.sha == sha)
                    .map(|source| source.path_text.clone()),
            )
            .collect()
    }

    fn exact_reuse(
        &self,
        input: &ResolvedPhotoInput,
    ) -> Option<(String, u64, Option<String>, i64)> {
        let sha = input.content_id.to_ascii_lowercase();
        // 当前修订命中：采用目标实际方案 ID、修订与名称。
        if let Some(edit) = self.edits.iter().find(|edit| {
            edit.path_text == input.source_path
                && edit.sha == sha
                && edit.revision == input.revision
                && edit.digest.as_deref() == Some(input.document_digest.as_str())
        }) {
            let source_id = self
                .sources
                .iter()
                .find(|source| source.path_text == edit.path_text && source.sha == sha)
                .map_or(0, |source| source.source_id);
            return Some((
                edit.variant_id.clone(),
                edit.revision,
                (!edit.variant_name.is_empty()).then(|| edit.variant_name.clone()),
                source_id,
            ));
        }
        // 精确历史步骤命中：返回该方案在目标库中的实际身份。
        if !input.variant_id.is_empty()
            && let Some(step) = self.steps.iter().find(|step| {
                step.variant_id == input.variant_id
                    && step.revision == input.revision
                    && step.digest.as_deref() == Some(input.document_digest.as_str())
            })
        {
            let name = self
                .edits
                .iter()
                .find(|edit| edit.variant_id == step.variant_id)
                .map(|edit| edit.variant_name.clone())
                .filter(|name| !name.is_empty());
            let source_id = self
                .sources
                .iter()
                .find(|source| source.path_text == input.source_path && source.sha == sha)
                .map_or(0, |source| source.source_id);
            return Some((step.variant_id.clone(), step.revision, name, source_id));
        }
        None
    }

    fn edits_for_binding(&self, path: &str, sha: &str) -> Vec<&TargetEdit> {
        let sha = sha.to_ascii_lowercase();
        self.edits
            .iter()
            .filter(|edit| edit.path_text == path && edit.sha == sha)
            .collect()
    }

    fn has_source_binding(&self, path: &str, sha: &str) -> Option<i64> {
        let sha = sha.to_ascii_lowercase();
        if let Some(edit) = self
            .edits
            .iter()
            .find(|edit| edit.path_text == path && edit.sha == sha)
        {
            let _ = edit;
            if let Some(source) = self
                .sources
                .iter()
                .find(|source| source.path_text == path && source.sha == sha)
            {
                return Some(source.source_id);
            }
        }
        if let Some(source) = self
            .sources
            .iter()
            .find(|source| source.path_text == path && source.sha == sha)
        {
            return Some(source.source_id);
        }
        None
    }

    fn path_occupied_by_other(&self, path: &str, sha: &str) -> bool {
        let sha = sha.to_ascii_lowercase();
        if self
            .edits
            .iter()
            .any(|edit| edit.path_text == path && edit.sha != sha)
            || self
                .sources
                .iter()
                .any(|source| source.path_text == path && source.sha != sha)
        {
            return true;
        }
        if !Path::new(path).exists() {
            return false;
        }
        file_digest(Path::new(path)).is_some_and(|digest| digest != sha)
    }
}

struct CandidateView {
    conn: Connection,
}

impl CandidateView {
    fn open(candidate: &DependencyCandidate) -> Result<Self, ServiceError> {
        let conn = Connection::open_with_flags(
            &candidate.staged_snapshot,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
        )
        .map_err(|_| snapshot_fault())?;
        Ok(Self { conn })
    }

    fn photo(&self, photo_id: i64) -> Option<CandidatePhoto> {
        self.conn
            .query_row(
                "SELECT source_path, source_sha256, variant_id, revision, document
                   FROM photo_edit WHERE photo_id = ?1",
                params![photo_id],
                |row| {
                    Ok((
                        row.get::<_, Option<Vec<u8>>>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
            .map(|row| CandidatePhoto {
                source_path: display_path(&row.0.unwrap_or_default()),
                sha: row.1.unwrap_or_default().to_ascii_lowercase(),
                variant_id: row.2.unwrap_or_default(),
                revision: u64::try_from(row.3.unwrap_or(0).max(0)).unwrap_or(0),
                document: row
                    .4
                    .as_deref()
                    .and_then(|text| serde_json::from_str::<EditDocument>(text).ok()),
            })
    }

    fn layout(&self, asset_id: &str) -> Option<CandidateLayout> {
        self.conn
            .query_row(
                "SELECT display_name, revision, document FROM layout_asset
                  WHERE asset_id = ?1 AND kind = 'work'",
                params![asset_id],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, i64>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()
            .ok()
            .flatten()
            .map(|row| {
                let document = serde_json::from_str::<LayoutDocument>(&row.2).ok();
                CandidateLayout {
                    display_name: row.0,
                    revision: u64::try_from(row.1.max(0)).unwrap_or(0),
                    identity: document.as_ref().map(LayoutDocument::identity),
                    document,
                }
            })
    }

    fn lut_name(&self, sha: &str, interpretation: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT name FROM local_lut
                  WHERE content_sha256 = ?1 COLLATE NOCASE AND interpretation = ?2
                  LIMIT 1",
                params![sha, interpretation],
                |row| row.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    fn variant_name(&self, sha: &str, variant_id: &str) -> Option<String> {
        self.conn
            .query_row(
                "SELECT variant_name FROM photo_edit
                  WHERE source_sha256 = ?1 COLLATE NOCASE AND variant_id = ?2
                  LIMIT 1",
                params![sha, variant_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
    }
}

struct CandidatePhoto {
    source_path: String,
    sha: String,
    variant_id: String,
    revision: u64,
    document: Option<EditDocument>,
}

struct CandidateLayout {
    display_name: String,
    revision: u64,
    identity: Option<String>,
    document: Option<LayoutDocument>,
}

/// 生成目标库比较与冲突计划；不写目标档库、受管资源或输出目录。
///
/// # Errors
///
/// 候选或目标只读视图不可读、所选条目非法或不存在。
#[allow(clippy::too_many_arguments)]
pub fn build_plan(
    candidate: &DependencyCandidate,
    target_db: &Path,
    data_root: &Path,
    target_library_name: &str,
    target_library_path: &str,
    verification: &SelectiveVerification,
    skipped_item_ids: &[String],
    renames: &[PlanRename],
) -> Result<SelectivePlan, ServiceError> {
    let target = TargetModel::open(target_db, data_root)?;
    let candidate_view = CandidateView::open(candidate)?;
    let mut diagnostics: Vec<PlanDiagnostic> = Vec::new();
    let photo_inputs =
        build_photo_input_plans(&candidate_view, &target, verification, &mut diagnostics);
    let mut resources = build_resource_plans(&candidate_view, &target, verification);
    let mut items = build_item_plans(
        &candidate_view,
        &target,
        verification,
        &photo_inputs,
        &diagnostics,
    );
    let mut photo_inputs = photo_inputs;
    apply_overrides(&mut items, &mut photo_inputs, skipped_item_ids, renames);
    resources.sort_by(|left, right| {
        (left.kind, &left.identity, &left.interpretation).cmp(&(
            right.kind,
            &right.identity,
            &right.interpretation,
        ))
    });
    diagnostics.sort();
    diagnostics.dedup();
    Ok(SelectivePlan {
        plan_id: String::new(),
        plan_digest: String::new(),
        candidate_id: candidate.candidate_id.clone(),
        target_library_name: target_library_name.to_string(),
        target_library_path: target_library_path.to_string(),
        items,
        photo_inputs,
        resources,
        diagnostics,
        possible_removals: Vec::new(),
        verification: verification.clone(),
    })
}

fn conflict_free_name(used: &BTreeSet<String>, desired: &str) -> String {
    if !used.contains(desired) {
        return desired.to_string();
    }
    for index in 2..10_000_u32 {
        let candidate = format!("{desired} {index}");
        if !used.contains(&candidate) {
            return candidate;
        }
    }
    desired.to_string()
}

fn conflict_free_path(occupied: &BTreeSet<String>, landing: &str) -> String {
    let path = Path::new(landing);
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return landing.to_string();
    };
    let parent = path.parent().unwrap_or_else(|| Path::new(""));
    let (stem, extension) = match file_name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_string(), format!(".{extension}")),
        _ => (file_name.to_string(), String::new()),
    };
    for index in 1..10_000_u32 {
        let name = format!("{stem}-{index}{extension}");
        let candidate = parent.join(&name).to_string_lossy().to_string();
        if !occupied.contains(&candidate) && !Path::new(&candidate).exists() {
            return candidate;
        }
    }
    landing.to_string()
}

fn referenced_items(input: &ResolvedPhotoInput) -> Vec<String> {
    let mut ids: Vec<String> = input
        .referenced_by
        .iter()
        .map(|reference| reference.item_id.clone())
        .collect();
    ids.sort();
    ids.dedup();
    ids
}

#[allow(clippy::too_many_lines)]
fn build_photo_input_plans(
    candidate: &CandidateView,
    target: &TargetModel,
    verification: &SelectiveVerification,
    diagnostics: &mut Vec<PlanDiagnostic>,
) -> Vec<PhotoInputPlan> {
    verification
        .photo_inputs
        .iter()
        .map(|input| {
            let baseline = input.revision == 0 || input.document_origin == "baseline";
            let item_ids = referenced_items(input);
            let display_name = candidate
                .variant_name(&input.content_id, &input.variant_id)
                .map(|name| photo_display_name(&name, &input.variant_id));
            let sha = input.content_id.to_ascii_lowercase();
            let same_sha_paths = target.source_paths_with_sha(&sha);
            if let Some((target_variant_id, target_revision, target_name, source_id)) =
                target.exact_reuse(input)
            {
                return PhotoInputPlan {
                    content_id: input.content_id.clone(),
                    source_path: input.source_path.clone(),
                    variant_id: input.variant_id.clone(),
                    revision: input.revision,
                    document_origin: input.document_origin.clone(),
                    baseline,
                    display_name,
                    action: PlanAction::Reuse,
                    options: vec![PlanAction::Reuse, PlanAction::Skip],
                    target_variant_id: Some(target_variant_id),
                    target_revision: Some(target_revision),
                    target_name,
                    target_source_id: (source_id > 0).then_some(source_id),
                    reason: Some("existing_revision".to_string()),
                    item_ids,
                };
            }
            if baseline {
                if same_sha_paths.len() > 1 {
                    for reference in &input.referenced_by {
                        diagnostics.push(PlanDiagnostic {
                            code: "ambiguous_baseline_source".to_string(),
                            item_id: Some(reference.item_id.clone()),
                            component: Some(reference.component.clone()),
                            identity: Some(input.content_id.clone()),
                            detail: Some("multiple_target_sources_share_content".to_string()),
                        });
                    }
                    return PhotoInputPlan {
                        content_id: input.content_id.clone(),
                        source_path: input.source_path.clone(),
                        variant_id: input.variant_id.clone(),
                        revision: input.revision,
                        document_origin: input.document_origin.clone(),
                        baseline,
                        display_name,
                        action: PlanAction::Blocked,
                        options: vec![PlanAction::Skip],
                        target_variant_id: None,
                        target_revision: None,
                        target_name: None,
                        target_source_id: None,
                        reason: Some("ambiguous_baseline_source".to_string()),
                        item_ids,
                    };
                }
                if let Some(source) = target.sources.iter().find(|source| source.sha == sha) {
                    let used_names: BTreeSet<String> = target
                        .edits_for_binding(&source.path_text, &sha)
                        .into_iter()
                        .map(|edit| edit.variant_name.clone())
                        .collect();
                    let target_name = conflict_free_name(&used_names, "原片基线");
                    return PhotoInputPlan {
                        content_id: input.content_id.clone(),
                        source_path: source.path_text.clone(),
                        variant_id: input.variant_id.clone(),
                        revision: input.revision,
                        document_origin: input.document_origin.clone(),
                        baseline,
                        display_name,
                        action: PlanAction::AddNew,
                        options: vec![PlanAction::AddNew, PlanAction::Skip],
                        target_variant_id: None,
                        target_revision: Some(0),
                        target_name: Some(target_name),
                        target_source_id: Some(source.source_id),
                        reason: Some("baseline_target_source".to_string()),
                        item_ids,
                    };
                }
                return PhotoInputPlan {
                    content_id: input.content_id.clone(),
                    source_path: input.source_path.clone(),
                    variant_id: input.variant_id.clone(),
                    revision: input.revision,
                    document_origin: input.document_origin.clone(),
                    baseline,
                    display_name,
                    action: PlanAction::AddNew,
                    options: vec![PlanAction::AddNew, PlanAction::Skip],
                    target_variant_id: None,
                    target_revision: Some(0),
                    target_name: Some("原片基线".to_string()),
                    target_source_id: None,
                    reason: Some("baseline_new_source".to_string()),
                    item_ids,
                };
            }

            let edits = target.edits_for_binding(&input.source_path, &sha);
            if !edits.is_empty() {
                let used_names: BTreeSet<String> =
                    edits.iter().map(|edit| edit.variant_name.clone()).collect();
                let desired = display_name
                    .clone()
                    .unwrap_or_else(|| "未命名方案".to_string());
                let target_name = conflict_free_name(&used_names, &desired);
                return PhotoInputPlan {
                    content_id: input.content_id.clone(),
                    source_path: input.source_path.clone(),
                    variant_id: input.variant_id.clone(),
                    revision: input.revision,
                    document_origin: input.document_origin.clone(),
                    baseline,
                    display_name,
                    action: PlanAction::AddVariant,
                    options: vec![PlanAction::AddVariant, PlanAction::Skip],
                    target_variant_id: None,
                    target_revision: None,
                    target_name: Some(target_name),
                    target_source_id: target.has_source_binding(&input.source_path, &sha),
                    reason: Some("same_source_other_edit".to_string()),
                    item_ids,
                };
            }
            let existing_source = target.has_source_binding(&input.source_path, &sha);
            let reason = if existing_source.is_some() {
                "existing_source_new_variant"
            } else if !same_sha_paths.is_empty() {
                "independent_same_bytes_source"
            } else {
                "new_source"
            };
            let used_names: BTreeSet<String> =
                edits.iter().map(|edit| edit.variant_name.clone()).collect();
            let desired = display_name
                .clone()
                .unwrap_or_else(|| "默认方案".to_string());
            PhotoInputPlan {
                content_id: input.content_id.clone(),
                source_path: input.source_path.clone(),
                variant_id: input.variant_id.clone(),
                revision: input.revision,
                document_origin: input.document_origin.clone(),
                baseline,
                display_name,
                action: if existing_source.is_some() {
                    PlanAction::AddVariant
                } else {
                    PlanAction::AddNew
                },
                options: if existing_source.is_some() {
                    vec![PlanAction::AddVariant, PlanAction::Skip]
                } else {
                    vec![PlanAction::AddNew, PlanAction::Skip]
                },
                target_variant_id: None,
                target_revision: None,
                target_name: Some(conflict_free_name(&used_names, &desired)),
                target_source_id: existing_source,
                reason: Some(reason.to_string()),
                item_ids,
            }
        })
        .collect()
}

#[allow(clippy::too_many_lines)]
fn build_item_plans(
    candidate: &CandidateView,
    target: &TargetModel,
    verification: &SelectiveVerification,
    photo_inputs: &[PhotoInputPlan],
    diagnostics: &[PlanDiagnostic],
) -> Vec<ItemPlan> {
    let target_work_names: BTreeSet<String> = target
        .layouts
        .iter()
        .map(|layout| layout.display_name.clone())
        .collect();
    verification
        .items
        .iter()
        .map(|item| {
            let edit_comparison = if item.item_kind == "photo" {
                let photo_id = item
                    .item_id
                    .trim_start_matches("photo:")
                    .parse::<i64>()
                    .unwrap_or(0);
                candidate
                    .photo(photo_id)
                    .map(|photo| photo_comparison(&photo, target))
            } else {
                let asset_id = item.item_id.trim_start_matches("layout:");
                candidate
                    .layout(asset_id)
                    .map(|layout| layout_comparison(&layout, target))
            };
            let ambiguous = diagnostics.iter().any(|diagnostic| {
                diagnostic.item_id.as_deref() == Some(item.item_id.as_str())
                    && diagnostic.code == "ambiguous_baseline_source"
            });
            if item.item_kind == "photo" {
                let photo_id = item
                    .item_id
                    .trim_start_matches("photo:")
                    .parse::<i64>()
                    .unwrap_or(0);
                let photo = candidate.photo(photo_id);
                let input_plan = photo.as_ref().and_then(|photo| {
                    photo_inputs.iter().find(|plan| {
                        plan.content_id == photo.sha
                            && plan.revision == photo.revision
                            && plan.item_ids.iter().any(|id| id == &item.item_id)
                    })
                });
                if ambiguous {
                    return ItemPlan {
                        item_id: item.item_id.clone(),
                        item_kind: item.item_kind.clone(),
                        display_name: item.display_name.clone(),
                        revision: item.revision,
                        action: PlanAction::Blocked,
                        options: vec![PlanAction::Skip],
                        target_name: None,
                        target_resource: None,
                        target_variant_id: None,
                        target_revision: None,
                        reason: Some("ambiguous_baseline_source".to_string()),
                        edit_comparison: edit_comparison.clone(),
                    };
                }
                if let Some(plan) = input_plan {
                    let target_resource = plan.target_variant_id.as_ref().map(|variant| {
                        format!("photo:{variant}@{}", plan.target_revision.unwrap_or(0))
                    });
                    if plan.action == PlanAction::Blocked {
                        return ItemPlan {
                            item_id: item.item_id.clone(),
                            item_kind: item.item_kind.clone(),
                            display_name: item.display_name.clone(),
                            revision: item.revision,
                            action: PlanAction::Blocked,
                            options: vec![PlanAction::Skip],
                            target_name: None,
                            target_resource: None,
                            target_variant_id: None,
                            target_revision: None,
                            reason: plan.reason.clone(),
                            edit_comparison: edit_comparison.clone(),
                        };
                    }
                    return ItemPlan {
                        item_id: item.item_id.clone(),
                        item_kind: item.item_kind.clone(),
                        display_name: item.display_name.clone(),
                        revision: item.revision,
                        action: plan.action,
                        options: plan.options.clone(),
                        target_name: plan.target_name.clone(),
                        target_resource,
                        target_variant_id: plan.target_variant_id.clone(),
                        target_revision: plan.target_revision,
                        reason: plan.reason.clone(),
                        edit_comparison: edit_comparison.clone(),
                    };
                }
                return ItemPlan {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    revision: item.revision,
                    action: PlanAction::AddNew,
                    options: vec![PlanAction::AddNew, PlanAction::Skip],
                    target_name: Some(item.display_name.clone()),
                    target_resource: None,
                    target_variant_id: None,
                    target_revision: None,
                    reason: Some("new_photo".to_string()),
                    edit_comparison: edit_comparison.clone(),
                };
            }
            let asset_id = item.item_id.trim_start_matches("layout:");
            let layout = candidate.layout(asset_id);
            if ambiguous {
                return ItemPlan {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    revision: item.revision,
                    action: PlanAction::Blocked,
                    options: vec![PlanAction::Skip],
                    target_name: None,
                    target_resource: None,
                    target_variant_id: None,
                    target_revision: None,
                    reason: Some("ambiguous_baseline_source".to_string()),
                    edit_comparison: edit_comparison.clone(),
                };
            }
            let Some(layout) = layout else {
                return ItemPlan {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    revision: item.revision,
                    action: PlanAction::AddNew,
                    options: vec![PlanAction::AddNew, PlanAction::Skip],
                    target_name: Some(item.display_name.clone()),
                    target_resource: None,
                    target_variant_id: None,
                    target_revision: None,
                    reason: Some("new_work".to_string()),
                    edit_comparison: edit_comparison.clone(),
                };
            };
            if let Some(same_id) = target.layouts.iter().find(|work| work.asset_id == asset_id) {
                if same_id.revision == layout.revision
                    && same_id.identity == layout.identity
                    && layout.identity.is_some()
                {
                    return ItemPlan {
                        item_id: item.item_id.clone(),
                        item_kind: item.item_kind.clone(),
                        display_name: item.display_name.clone(),
                        revision: item.revision,
                        action: PlanAction::Reuse,
                        options: vec![PlanAction::Reuse, PlanAction::Skip],
                        target_name: Some(same_id.display_name.clone()),
                        target_resource: Some(format!(
                            "layout:{}@{}",
                            same_id.asset_id, same_id.revision
                        )),
                        target_variant_id: None,
                        target_revision: Some(same_id.revision),
                        reason: Some("existing_work_revision".to_string()),
                        edit_comparison: edit_comparison.clone(),
                    };
                }
                let target_name = conflict_free_name(&target_work_names, &layout.display_name);
                return ItemPlan {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    revision: item.revision,
                    action: PlanAction::AddCopy,
                    options: vec![PlanAction::AddCopy, PlanAction::Skip],
                    target_name: Some(target_name),
                    target_resource: None,
                    target_variant_id: None,
                    target_revision: None,
                    reason: Some("same_work_other_revision".to_string()),
                    edit_comparison: edit_comparison.clone(),
                };
            }
            let same_name: Vec<&TargetLayout> = target
                .layouts
                .iter()
                .filter(|work| work.display_name == layout.display_name)
                .collect();
            if !same_name.is_empty() {
                if let Some(exact) = same_name.iter().find(|work| {
                    work.revision == layout.revision
                        && work.identity == layout.identity
                        && layout.identity.is_some()
                }) {
                    return ItemPlan {
                        item_id: item.item_id.clone(),
                        item_kind: item.item_kind.clone(),
                        display_name: item.display_name.clone(),
                        revision: item.revision,
                        action: PlanAction::Reuse,
                        options: vec![PlanAction::Reuse, PlanAction::Skip],
                        target_name: Some(exact.display_name.clone()),
                        target_resource: Some(format!(
                            "layout:{}@{}",
                            exact.asset_id, exact.revision
                        )),
                        target_variant_id: None,
                        target_revision: Some(exact.revision),
                        reason: Some("existing_work_revision".to_string()),
                        edit_comparison: edit_comparison.clone(),
                    };
                }
                let target_name = conflict_free_name(&target_work_names, &layout.display_name);
                return ItemPlan {
                    item_id: item.item_id.clone(),
                    item_kind: item.item_kind.clone(),
                    display_name: item.display_name.clone(),
                    revision: item.revision,
                    action: PlanAction::AddCopy,
                    options: vec![PlanAction::AddCopy, PlanAction::Skip],
                    target_name: Some(target_name),
                    target_resource: None,
                    target_variant_id: None,
                    target_revision: None,
                    reason: Some("same_name".to_string()),
                    edit_comparison: edit_comparison.clone(),
                };
            }
            ItemPlan {
                item_id: item.item_id.clone(),
                item_kind: item.item_kind.clone(),
                display_name: item.display_name.clone(),
                revision: item.revision,
                action: PlanAction::AddNew,
                options: vec![PlanAction::AddNew, PlanAction::Skip],
                target_name: Some(layout.display_name),
                target_resource: None,
                target_variant_id: None,
                target_revision: None,
                reason: Some("new_work".to_string()),
                edit_comparison: edit_comparison.clone(),
            }
        })
        .collect()
}

#[allow(clippy::too_many_lines)]
fn build_resource_plans(
    candidate: &CandidateView,
    target: &TargetModel,
    verification: &SelectiveVerification,
) -> Vec<ResourcePlan> {
    verification
        .dependencies
        .iter()
        .map(|dependency| {
            let mut item_ids: Vec<String> = dependency
                .referenced_by
                .iter()
                .map(|reference| reference.item_id.clone())
                .collect();
            item_ids.sort();
            item_ids.dedup();
            match dependency.kind {
                DependencyKind::Original => {
                    let landing = dependency
                        .verified_path
                        .clone()
                        .or_else(|| dependency.location_hint.clone());
                    let Some(landing) = landing else {
                        return ResourcePlan {
                            kind: dependency.kind,
                            identity: dependency.identity.clone(),
                            content_id: dependency.content_id.clone(),
                            interpretation: dependency.interpretation.clone(),
                            display_name: dependency.display_name.clone(),
                            action: PlanAction::Blocked,
                            options: vec![PlanAction::Skip],
                            target_identity: None,
                            target_name: dependency.display_name.clone(),
                            landing_path: None,
                            reason: Some("original_offline".to_string()),
                            item_ids,
                        };
                    };
                    if let Some(source_id) =
                        target.has_source_binding(&landing, &dependency.identity)
                    {
                        return ResourcePlan {
                            kind: dependency.kind,
                            identity: dependency.identity.clone(),
                            content_id: dependency.content_id.clone(),
                            interpretation: dependency.interpretation.clone(),
                            display_name: dependency.display_name.clone(),
                            action: PlanAction::Reuse,
                            options: vec![PlanAction::Reuse, PlanAction::Skip],
                            target_identity: Some(format!("photo_source:{source_id}")),
                            target_name: dependency.display_name.clone(),
                            landing_path: Some(landing),
                            reason: Some("existing_source".to_string()),
                            item_ids,
                        };
                    }
                    if target.path_occupied_by_other(&landing, &dependency.identity) {
                        if dependency.source == DependencySource::External {
                            return ResourcePlan {
                                kind: dependency.kind,
                                identity: dependency.identity.clone(),
                                content_id: dependency.content_id.clone(),
                                interpretation: dependency.interpretation.clone(),
                                display_name: dependency.display_name.clone(),
                                action: PlanAction::Blocked,
                                options: vec![PlanAction::Skip],
                                target_identity: None,
                                target_name: dependency.display_name.clone(),
                                landing_path: Some(landing),
                                reason: Some("original_path_occupied".to_string()),
                                item_ids,
                            };
                        }
                        let occupied: BTreeSet<String> = target
                            .sources
                            .iter()
                            .map(|source| source.path_text.clone())
                            .chain(target.edits.iter().map(|edit| edit.path_text.clone()))
                            .collect();
                        let alternative = conflict_free_path(&occupied, &landing);
                        let display_name = Path::new(&alternative)
                            .file_name()
                            .map(|name| name.to_string_lossy().to_string());
                        return ResourcePlan {
                            kind: dependency.kind,
                            identity: dependency.identity.clone(),
                            content_id: dependency.content_id.clone(),
                            interpretation: dependency.interpretation.clone(),
                            display_name: dependency.display_name.clone(),
                            action: PlanAction::AddCopy,
                            options: vec![PlanAction::AddCopy, PlanAction::Skip],
                            target_identity: None,
                            target_name: display_name,
                            landing_path: Some(alternative),
                            reason: Some("same_name_other_content".to_string()),
                            item_ids,
                        };
                    }
                    let display_name = dependency
                        .display_name
                        .clone()
                        .or_else(|| Some(source_display_name(landing.as_bytes())));
                    ResourcePlan {
                        kind: dependency.kind,
                        identity: dependency.identity.clone(),
                        content_id: dependency.content_id.clone(),
                        interpretation: dependency.interpretation.clone(),
                        display_name,
                        action: PlanAction::AddNew,
                        options: vec![PlanAction::AddNew, PlanAction::Skip],
                        target_identity: None,
                        target_name: dependency.display_name.clone(),
                        landing_path: Some(landing),
                        reason: Some("new_source".to_string()),
                        item_ids,
                    }
                }
                DependencyKind::Lut => {
                    let sha = dependency.identity.to_ascii_lowercase();
                    let interpretation = dependency
                        .interpretation
                        .clone()
                        .unwrap_or_default()
                        .to_ascii_lowercase();
                    let exact = target.luts.iter().find(|lut| {
                        lut.sha == sha && lut.interpretation == interpretation && lut.usable
                    });
                    let display_name = dependency.display_name.clone().or_else(|| {
                        candidate.lut_name(
                            &dependency.identity,
                            dependency.interpretation.as_deref().unwrap_or(""),
                        )
                    });
                    if let Some(lut) = exact {
                        return ResourcePlan {
                            kind: dependency.kind,
                            identity: dependency.identity.clone(),
                            content_id: dependency.content_id.clone(),
                            interpretation: dependency.interpretation.clone(),
                            display_name: display_name.clone(),
                            action: PlanAction::Reuse,
                            options: vec![PlanAction::Reuse, PlanAction::Skip],
                            target_identity: Some(lut.asset_id.clone()),
                            target_name: Some(lut.name.clone()),
                            landing_path: None,
                            reason: Some("existing_lut".to_string()),
                            item_ids,
                        };
                    }
                    let same_content_other_interpretation = target
                        .luts
                        .iter()
                        .any(|lut| lut.sha == sha && lut.interpretation != interpretation);
                    let name_taken = display_name
                        .as_deref()
                        .is_some_and(|name| target.luts.iter().any(|lut| lut.name == name));
                    let target_name = display_name.as_ref().map(|name| {
                        if name_taken {
                            let used: BTreeSet<String> =
                                target.luts.iter().map(|lut| lut.name.clone()).collect();
                            conflict_free_name(&used, name)
                        } else {
                            name.clone()
                        }
                    });
                    let reason = if same_content_other_interpretation {
                        "different_interpretation"
                    } else if name_taken {
                        "same_name_other_content"
                    } else {
                        "new_lut"
                    };
                    ResourcePlan {
                        kind: dependency.kind,
                        identity: dependency.identity.clone(),
                        content_id: dependency.content_id.clone(),
                        interpretation: dependency.interpretation.clone(),
                        display_name,
                        action: PlanAction::AddNew,
                        options: vec![PlanAction::AddNew, PlanAction::Skip],
                        target_identity: None,
                        target_name,
                        landing_path: None,
                        reason: Some(reason.to_string()),
                        item_ids,
                    }
                }
                DependencyKind::CompositionAsset => {
                    let prefix: String = dependency.identity.chars().take(24).collect();
                    let path = target
                        .data_root
                        .join("composition-assets")
                        .join(format!("{prefix}.png"));
                    let path_text = path.to_string_lossy().to_string();
                    if path.is_file() {
                        let raw = std::fs::read(&path).ok();
                        let matches = raw.as_deref().is_some_and(|raw| {
                            let legacy = crate::composition_asset::decode_content_id(raw);
                            let complete = crate::composition_asset::decode_managed_content_id(raw);
                            legacy
                                .iter()
                                .chain(complete.iter())
                                .any(|id| id.eq_ignore_ascii_case(&dependency.identity))
                        });
                        if matches {
                            return ResourcePlan {
                                kind: dependency.kind,
                                identity: dependency.identity.clone(),
                                content_id: dependency.content_id.clone(),
                                interpretation: dependency.interpretation.clone(),
                                display_name: dependency.display_name.clone(),
                                action: PlanAction::Reuse,
                                options: vec![PlanAction::Reuse, PlanAction::Skip],
                                target_identity: Some(format!("composition_asset:{prefix}")),
                                target_name: None,
                                landing_path: Some(path_text),
                                reason: Some("existing_asset".to_string()),
                                item_ids,
                            };
                        }
                        let occupied: BTreeSet<String> = [path_text.clone()].into_iter().collect();
                        let alternative = conflict_free_path(&occupied, &path_text);
                        return ResourcePlan {
                            kind: dependency.kind,
                            identity: dependency.identity.clone(),
                            content_id: dependency.content_id.clone(),
                            interpretation: dependency.interpretation.clone(),
                            display_name: dependency.display_name.clone(),
                            action: PlanAction::AddCopy,
                            options: vec![PlanAction::AddCopy, PlanAction::Skip],
                            target_identity: None,
                            target_name: None,
                            landing_path: Some(alternative),
                            reason: Some("same_name_other_content".to_string()),
                            item_ids,
                        };
                    }
                    ResourcePlan {
                        kind: dependency.kind,
                        identity: dependency.identity.clone(),
                        content_id: dependency.content_id.clone(),
                        interpretation: dependency.interpretation.clone(),
                        display_name: dependency.display_name.clone(),
                        action: PlanAction::AddNew,
                        options: vec![PlanAction::AddNew, PlanAction::Skip],
                        target_identity: None,
                        target_name: None,
                        landing_path: Some(path_text),
                        reason: Some("new_asset".to_string()),
                        item_ids,
                    }
                }
                DependencyKind::VersionSnapshot => {
                    let object = dependency.location_hint.clone().unwrap_or_default();
                    let path = target
                        .data_root
                        .join("version-snapshots")
                        .join(format!("{object}.bin"));
                    let path_text = path.to_string_lossy().to_string();
                    if path.is_file() {
                        let matches = std::fs::read(&path).is_ok_and(|raw| {
                            crate::version_snapshot::snapshot_bytes_match_identity(
                                &raw,
                                &dependency.identity,
                            )
                        });
                        if matches {
                            return ResourcePlan {
                                kind: dependency.kind,
                                identity: dependency.identity.clone(),
                                content_id: dependency.content_id.clone(),
                                interpretation: dependency.interpretation.clone(),
                                display_name: dependency.display_name.clone(),
                                action: PlanAction::Reuse,
                                options: vec![PlanAction::Reuse, PlanAction::Skip],
                                target_identity: Some(format!("version_snapshot:{object}")),
                                target_name: None,
                                landing_path: Some(path_text),
                                reason: Some("existing_snapshot".to_string()),
                                item_ids,
                            };
                        }
                        let occupied: BTreeSet<String> = [path_text.clone()].into_iter().collect();
                        let alternative = conflict_free_path(&occupied, &path_text);
                        return ResourcePlan {
                            kind: dependency.kind,
                            identity: dependency.identity.clone(),
                            content_id: dependency.content_id.clone(),
                            interpretation: dependency.interpretation.clone(),
                            display_name: dependency.display_name.clone(),
                            action: PlanAction::AddCopy,
                            options: vec![PlanAction::AddCopy, PlanAction::Skip],
                            target_identity: None,
                            target_name: None,
                            landing_path: Some(alternative),
                            reason: Some("same_name_other_content".to_string()),
                            item_ids,
                        };
                    }
                    ResourcePlan {
                        kind: dependency.kind,
                        identity: dependency.identity.clone(),
                        content_id: dependency.content_id.clone(),
                        interpretation: dependency.interpretation.clone(),
                        display_name: dependency.display_name.clone(),
                        action: PlanAction::AddNew,
                        options: vec![PlanAction::AddNew, PlanAction::Skip],
                        target_identity: None,
                        target_name: None,
                        landing_path: Some(path_text),
                        reason: Some("new_snapshot".to_string()),
                        item_ids,
                    }
                }
                DependencyKind::Font | DependencyKind::Model => {
                    let usable = dependency.availability == DependencyAvailability::Verified;
                    ResourcePlan {
                        kind: dependency.kind,
                        identity: dependency.identity.clone(),
                        content_id: dependency.content_id.clone(),
                        interpretation: dependency.interpretation.clone(),
                        display_name: dependency.display_name.clone(),
                        action: if usable {
                            PlanAction::Reuse
                        } else {
                            PlanAction::Blocked
                        },
                        options: vec![PlanAction::Skip],
                        target_identity: None,
                        target_name: None,
                        landing_path: None,
                        reason: Some(if usable {
                            "local_environment".to_string()
                        } else {
                            dependency
                                .reason
                                .clone()
                                .unwrap_or_else(|| "dependency_unverified".to_string())
                        }),
                        item_ids,
                    }
                }
                _ => {
                    let reuse = dependency.target_present;
                    let table = dependency.kind.archive_table().unwrap_or("object");
                    ResourcePlan {
                        kind: dependency.kind,
                        identity: dependency.identity.clone(),
                        content_id: dependency.content_id.clone(),
                        interpretation: dependency.interpretation.clone(),
                        display_name: dependency.display_name.clone(),
                        action: if reuse {
                            PlanAction::Reuse
                        } else {
                            PlanAction::AddNew
                        },
                        options: vec![PlanAction::AddNew, PlanAction::Skip],
                        target_identity: reuse.then(|| format!("{table}:{}", dependency.identity)),
                        target_name: None,
                        landing_path: None,
                        reason: Some(if reuse {
                            "existing_object".to_string()
                        } else {
                            "new_object".to_string()
                        }),
                        item_ids,
                    }
                }
            }
        })
        .collect()
}

fn apply_overrides(
    items: &mut [ItemPlan],
    photo_inputs: &mut [PhotoInputPlan],
    skipped_item_ids: &[String],
    renames: &[PlanRename],
) {
    for item in items {
        if skipped_item_ids
            .iter()
            .any(|skipped| skipped == &item.item_id)
        {
            item.action = PlanAction::Skip;
            item.reason = Some("user_skip".to_string());
        }
        if let Some(rename) = renames
            .iter()
            .rev()
            .find(|rename| rename.item_id == item.item_id)
            && matches!(
                item.action,
                PlanAction::AddNew | PlanAction::AddVariant | PlanAction::AddCopy
            )
        {
            item.target_name = Some(rename.name.clone());
            if item.item_kind == "photo" {
                for input in photo_inputs.iter_mut() {
                    if input.item_ids.iter().any(|id| id == &item.item_id)
                        && matches!(
                            input.action,
                            PlanAction::AddNew | PlanAction::AddVariant | PlanAction::AddCopy
                        )
                    {
                        input.target_name = Some(rename.name.clone());
                    }
                }
            }
        }
    }
}

fn photo_comparison(candidate: &CandidatePhoto, target: &TargetModel) -> EditComparison {
    let Some(candidate_doc) = candidate.document.as_ref() else {
        return EditComparison {
            basis: "unreadable".to_string(),
            target_resource: None,
            target_revision: None,
            changed_groups: Vec::new(),
        };
    };
    let target_edit = target
        .edits
        .iter()
        .filter(|edit| edit.path_text == candidate.source_path && edit.sha == candidate.sha)
        .max_by_key(|edit| (edit.variant_id == candidate.variant_id, edit.revision));
    let Some(target_edit) = target_edit else {
        return EditComparison {
            basis: "no_target".to_string(),
            target_resource: None,
            target_revision: None,
            changed_groups: Vec::new(),
        };
    };
    let Some(target_doc) = target_edit.document.as_ref() else {
        return EditComparison {
            basis: "unreadable".to_string(),
            target_resource: Some(target_edit.variant_id.clone()),
            target_revision: Some(target_edit.revision),
            changed_groups: Vec::new(),
        };
    };
    EditComparison {
        basis: "target".to_string(),
        target_resource: Some(target_edit.variant_id.clone()),
        target_revision: Some(target_edit.revision),
        changed_groups: compare_edit_documents(candidate_doc, target_doc),
    }
}

fn compare_edit_documents(candidate: &EditDocument, target: &EditDocument) -> Vec<String> {
    let mut groups = Vec::new();
    if candidate.global != target.global {
        groups.push("global".to_string());
    }
    if candidate.crop != target.crop
        || candidate.framing != target.framing
        || candidate.frame_extras != target.frame_extras
    {
        groups.push("crop_framing".to_string());
    }
    if candidate.local_regions != target.local_regions {
        groups.push("local_regions".to_string());
    }
    if candidate.repair_spots != target.repair_spots
        || candidate.sampled_repairs != target.sampled_repairs
        || candidate.manual_masks != target.manual_masks
    {
        groups.push("repair".to_string());
    }
    if candidate.curves != target.curves
        || candidate.color_mix != target.color_mix
        || candidate.light_color != target.light_color
        || candidate.creative_style != target.creative_style
        || candidate.film_style != target.film_style
    {
        groups.push("color".to_string());
    }
    if candidate.local_lut != target.local_lut || candidate.lut_stack != target.lut_stack {
        groups.push("lut".to_string());
    }
    if candidate.skin != target.skin
        || candidate.warp != target.warp
        || candidate.makeup != target.makeup
        || candidate.portrait != target.portrait
        || candidate.refine != target.refine
    {
        groups.push("portrait".to_string());
    }
    if candidate.composition != target.composition
        || candidate.layer_composition != target.layer_composition
    {
        groups.push("composition".to_string());
    }
    if candidate.lens_blur != target.lens_blur || candidate.photo_blur != target.photo_blur {
        groups.push("lens_blur".to_string());
    }
    if candidate.generative != target.generative {
        groups.push("generative".to_string());
    }
    if candidate.input_profile != target.input_profile
        || candidate.raw_develop != target.raw_develop
        || candidate.hdr != target.hdr
    {
        groups.push("input_raw_hdr".to_string());
    }
    groups
}

fn layout_comparison(candidate: &CandidateLayout, target: &TargetModel) -> EditComparison {
    let Some(candidate_doc) = candidate.document.as_ref() else {
        return EditComparison {
            basis: "unreadable".to_string(),
            target_resource: None,
            target_revision: None,
            changed_groups: Vec::new(),
        };
    };
    let target_layout = target
        .layouts
        .iter()
        .find(|work| {
            work.display_name == candidate.display_name
                || work.asset_id == candidate.identity.clone().unwrap_or_default()
        })
        .or_else(|| {
            target
                .layouts
                .iter()
                .find(|work| work.identity == candidate.identity)
        });
    let Some(target_layout) = target_layout else {
        return EditComparison {
            basis: "no_target".to_string(),
            target_resource: None,
            target_revision: None,
            changed_groups: Vec::new(),
        };
    };
    let Some(target_doc) = target_layout.document.as_ref() else {
        return EditComparison {
            basis: "unreadable".to_string(),
            target_resource: Some(target_layout.asset_id.clone()),
            target_revision: Some(target_layout.revision),
            changed_groups: Vec::new(),
        };
    };
    EditComparison {
        basis: "target".to_string(),
        target_resource: Some(target_layout.asset_id.clone()),
        target_revision: Some(target_layout.revision),
        changed_groups: compare_layout_documents(candidate_doc, target_doc),
    }
}

fn compare_layout_documents(candidate: &LayoutDocument, target: &LayoutDocument) -> Vec<String> {
    let mut groups = Vec::new();
    let background =
        |document: &LayoutDocument| serde_json::to_string(&document.background).unwrap_or_default();
    if candidate.canvas_width != target.canvas_width
        || candidate.canvas_height != target.canvas_height
        || candidate.margin != target.margin
        || candidate.gutter != target.gutter
        || background(candidate) != background(target)
    {
        groups.push("canvas".to_string());
    }
    if layout_photo_fingerprint(candidate) != layout_photo_fingerprint(target) {
        groups.push("photos".to_string());
    }
    if layout_text_fingerprint(candidate) != layout_text_fingerprint(target) {
        groups.push("text".to_string());
    }
    if candidate.identity() != target.identity() {
        groups.push("objects".to_string());
    }
    groups
}

fn layout_photo_fingerprint(document: &LayoutDocument) -> Vec<String> {
    fn walk(node: &LayoutNode, out: &mut Vec<String>) {
        match &node.kind {
            LayoutNodeKind::Frame {
                binding: Some(binding),
                ..
            } => {
                out.push(format!(
                    "frame:{}:{}:{}:{}",
                    node.node_id, binding.content_id, binding.variant_id, binding.revision
                ));
            }
            LayoutNodeKind::Foreground(lumicraft_core::ForegroundContent {
                binding: Some(binding),
                ..
            }) => {
                out.push(format!(
                    "fg:{}:{}:{}:{}",
                    node.node_id, binding.content_id, binding.variant_id, binding.revision
                ));
            }
            _ => {}
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(&document.root, &mut out);
    for pending in &document.pending {
        out.push(format!(
            "pending:{}:{}:{}:{}",
            pending.identity_key(),
            pending.content_id,
            pending.variant_id,
            pending.source_revision
        ));
    }
    out.sort();
    out
}

fn layout_text_fingerprint(document: &LayoutDocument) -> Vec<String> {
    fn walk(node: &LayoutNode, out: &mut Vec<String>) {
        match &node.kind {
            LayoutNodeKind::Text(text) => out.extend(text.canonical()),
            LayoutNodeKind::Caption(caption) => {
                out.extend(
                    caption
                        .canonical()
                        .into_iter()
                        .map(|part| format!("node:{}:{}", node.node_id, part)),
                );
            }
            _ => {}
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(&document.root, &mut out);
    out.sort();
    out
}

/// 服务在生成计划时登记的确认凭据；确认只提交计划标识并重新核对。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanTicket {
    pub plan_id: String,
    pub candidate_id: String,
    pub request: SelectivePlanReq,
    pub digest: String,
    pub op_id: String,
    pub target_generation: String,
}
