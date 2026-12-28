//! Service-owned export confirmation and on-demand row previews.

use std::fmt::Write as _;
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
use crate::budget::{BudgetKind, ResourceBudget};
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
    /// V4-11：同一计划的签名，用于关联变化行基线。
    signature: String,
    /// V4-11：预检时绑定的目标目录身份；接纳时复核同路径未被替换。
    target_dir_identity: Option<String>,
}

/// V4-11：一行上次预检的身份快照，供同计划再次预检时标出变化。
#[derive(Debug, Clone)]
pub(crate) struct ReviewBaselineRow {
    photo_id: String,
    file_name: String,
    dimensions: Option<(u32, u32)>,
    reason: Option<String>,
    revision: Option<u64>,
    revision_token: Option<String>,
    variant_id: Option<String>,
    kind: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ReviewBaseline {
    rows: Vec<ReviewBaselineRow>,
}

/// V4-11：按确认标识查询的接纳状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportAcceptStateView {
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub batch_id: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_id: Option<String>,
}

#[derive(Debug, Clone)]
pub(crate) enum AcceptRecordState {
    Accepting,
    NotAccepted,
    Accepted {
        batch_id: u64,
        queue_id: Option<String>,
        batch: crate::batch_export::ExportBatch,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct AcceptRecord {
    pub(crate) state: AcceptRecordState,
}

impl From<&ExportReviewRow> for ReviewBaselineRow {
    fn from(row: &ExportReviewRow) -> Self {
        Self {
            photo_id: row.photo_id.clone(),
            file_name: row.file_name.clone(),
            dimensions: row.dimensions,
            reason: row.reason.clone(),
            revision: row.revision,
            revision_token: row.revision_token.clone(),
            variant_id: row.variant_id.clone(),
            kind: row.kind.clone(),
        }
    }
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

/// V4-11：成片预览回执身份。前端据此丢弃晚帧并发现行版本推进。
/// V4-12/8：补充裁后画幅、构图身份与 100% 实际区域，供定位框、精确坐标与观察点承接。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportPreviewIdentity {
    pub row_key: String,
    pub photo_id: String,
    pub binding_sha256: String,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    pub format: &'static str,
    pub size: String,
    pub dimensions: (u32, u32),
    /// 裁后（含扩展）全幅尺寸；改变输出尺寸时按它与目标输出映射观察点。
    pub crop_dimensions: (u32, u32),
    /// 与修图几何回执同口径的构图身份；用于核对行修订推进后能否承接取景。
    pub composition_id: String,
    pub view: &'static str,
    /// 100% 区域视图实际求值区域 [x,y,w,h]（服务夹紧/限宽后的边界）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<[u32; 4]>,
    /// V4-12/9：发起预览时的显示代次，供前端拒收旧屏幕环境晚到的回执。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_generation: Option<u64>,
    pub clip: bool,
}

pub struct ExportPreview {
    pub pixels: Srgb8,
    pub dimensions: (u32, u32),
    pub color: OutputColor,
    pub edr_pixels: Option<crate::edr_view::EdrPixels>,
    pub identity: ExportPreviewIdentity,
    /// V4-12/10–11：按需导出目标曝光/色域诊断与只读取样。
    pub diagnostics: Option<crate::diagnostics::DiagnosticMask>,
    pub target_stats: Option<crate::diagnostics::TargetStats>,
    pub sample: Option<crate::diagnostics::TargetSample>,
}

/// 已解析的一行：会话、文档、修订与来源绑定/版本身份。
struct ResolvedRow {
    session: Arc<Session>,
    document: EditDocument,
    revision: u64,
    revision_token: Option<String>,
    binding: SourceBinding,
    variant_id: Option<String>,
}

struct ManifestLookup {
    row: ManifestRow,
    binding: SourceBinding,
    photo_set: Option<(String, u64)>,
}

#[derive(serde::Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PreviewView {
    #[serde(default)]
    pub clip: bool,
    /// 显式区域 [x,y,w,h]（输出像素）：拖框、键盘与精确坐标输入使用。
    pub region: Option<[u32; 4]>,
    /// V4-12/8：裁后归一化观察点 [u,v]（0..1，未量化）；服务按实际输出尺寸映射后居中。
    pub focus: Option<[f64; 2]>,
    /// V4-12/8：100% 视口物理像素宽高；服务据此取区域并夹紧。
    pub viewport: Option<[u32; 2]>,
    /// V4-12/9：显示环境代次（回执原样回传，供导出预览接纳键核对）。
    pub display_generation: Option<u64>,
    /// V4-12/10：导出目标曝光/色域警示开关（默认关闭，不改变成片输出）。
    #[serde(default)]
    pub diagnose_exposure: bool,
    #[serde(default)]
    pub diagnose_gamut: bool,
    /// V4-12/11：按需只读取样坐标（当前预览图像像素，0 基）。
    pub sample: Option<[u32; 2]>,
    pub edr_headroom: Option<f32>,
}

fn clamp_preview_region(region: [u32; 4], extent: (u32, u32)) -> [u32; 4] {
    let width = region[2].min(extent.0).clamp(1, 1200);
    let height = region[3].min(extent.1).clamp(1, 1200);
    let x = region[0].min(extent.0.saturating_sub(width));
    let y = region[1].min(extent.1.saturating_sub(height));
    [x, y, width, height]
}

/// 将裁后归一化观察点按输出像素格映射，仅对区域边界取整并夹紧。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "归一化观察点已夹在 [0,1]，结果再钳进输出像素范围"
)]
fn focus_preview_region(focus: [f64; 2], viewport: [u32; 2], extent: (u32, u32)) -> [u32; 4] {
    let u = if focus[0].is_finite() {
        focus[0].clamp(0.0, 1.0)
    } else {
        0.5
    };
    let v = if focus[1].is_finite() {
        focus[1].clamp(0.0, 1.0)
    } else {
        0.5
    };
    let width = viewport[0].max(1).min(extent.0).clamp(1, 1200);
    let height = viewport[1].max(1).min(extent.1).clamp(1, 1200);
    let center_x = u * f64::from(extent.0);
    let center_y = v * f64::from(extent.1);
    let max_x = f64::from(extent.0.saturating_sub(width));
    let max_y = f64::from(extent.1.saturating_sub(height));
    let left = (center_x - f64::from(width) / 2.0)
        .round()
        .clamp(0.0, max_x) as u32;
    let top = (center_y - f64::from(height) / 2.0)
        .round()
        .clamp(0.0, max_y) as u32;
    [left, top, width, height]
}

fn preview_composition_id(
    snapshot: &lumicraft_core::ImagingSnapshot,
    source: &crate::SourceRef,
) -> Result<String, ServiceError> {
    let (width, height) = source.effective_size;
    let extent = lumicraft_core::Extent::new(width, height);
    let extras = snapshot.frame_extras.clone();
    let geometry = if snapshot.crop.is_some() {
        lumicraft_core::FrameGeometry::new_extras(extent, snapshot.framing, snapshot.crop, extras)
    } else {
        lumicraft_core::FrameGeometry::grid_of_extras(extent, snapshot.framing, extras)
    }
    .map_err(ServiceError::Document)?;
    Ok(geometry.composition_id())
}

pub(crate) struct PreviewFinish<'a> {
    pub output: &'a FrozenOutput,
    pub view: PreviewView,
    pub edr_pixels: &'a mut Option<crate::edr_view::EdrPixels>,
    pub diagnostics: &'a mut Option<crate::diagnostics::DiagnosticMask>,
    pub target_stats: &'a mut Option<crate::diagnostics::TargetStats>,
    pub sample: &'a mut Option<crate::diagnostics::TargetSample>,
}

fn scope_signature(scope: &ExportScope) -> String {
    match scope {
        ExportScope::Current => "current".to_string(),
        ExportScope::Selected { selected_ids } => format!("selected:{}", selected_ids.join(",")),
        ExportScope::All => "all".to_string(),
        ExportScope::Stars => "stars".to_string(),
        ExportScope::Culling {
            ordered_ids,
            binding_generation,
        } => format!("culling:{binding_generation}:{}", ordered_ids.join(",")),
        ExportScope::PhotoSet { set_id, revision } => format!("photoSet:{set_id}:{revision}"),
    }
}

fn plan_signature(
    req: &BatchExportRequest,
    output: &OutputOptions,
    named_set: Option<&NamedExportSet>,
) -> String {
    let encode = serde_json::to_string(&output.encode).unwrap_or_default();
    let privacy = req
        .privacy
        .as_ref()
        .map(|privacy| {
            privacy
                .keep
                .iter()
                .map(|tag| tag.as_str())
                .collect::<Vec<_>>()
                .join(",")
        })
        .unwrap_or_default();
    let mut signature = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{:?}|{privacy}|{encode}|{:?}|{}",
        req.workspace_id,
        req.current_photo_id,
        req.activation_id,
        req.base_revision,
        scope_signature(&req.scope),
        req.format.as_str(),
        req.size.spec_string(),
        req.target_dir.to_string_lossy(),
        req.naming,
        output.watermark,
        output.sharpen,
    );
    if let Some(named) = named_set {
        let _ = write!(signature, "|set:{}:{}", named.set_id, named.revision);
    }
    signature
}

fn classify_row_change(
    previous: &ReviewBaselineRow,
    row: &ExportReviewRow,
) -> (bool, Option<String>) {
    if previous.revision != row.revision
        || previous.revision_token != row.revision_token
        || previous.variant_id != row.variant_id
    {
        return (true, Some("revision".to_string()));
    }
    if previous.reason != row.reason {
        let is_conflict =
            |reason: &Option<String>| reason.as_deref() == Some("export.target_exists");
        let change = if is_conflict(&row.reason) && previous.reason.is_none() {
            "conflict"
        } else if is_conflict(&previous.reason) && row.reason.is_none() {
            "conflict_cleared"
        } else {
            "reason"
        };
        return (true, Some(change.to_string()));
    }
    if previous.file_name != row.file_name {
        return (true, Some("name".to_string()));
    }
    if previous.dimensions != row.dimensions {
        return (true, Some("size".to_string()));
    }
    if previous.kind != row.kind {
        return (true, Some("kind".to_string()));
    }
    (false, None)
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
        let signature = plan_signature(req, options, named_set);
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
        let target_dir_identity = Some(
            crate::directory_identity(&req.target_dir)
                .map_err(|_| ServiceError::Fault("target_directory"))?
                .1,
        );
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
                    |(session, document, revision, binding, token)| {
                        let variant_id = set
                            .members
                            .iter()
                            .find(|member| member.member_id == entry.photo_id)
                            .map(|member| member.variant_id.clone())
                            .filter(|id| !id.is_empty());
                        ResolvedRow {
                            session,
                            document,
                            revision,
                            revision_token: token,
                            binding,
                            variant_id,
                        }
                    },
                )
            } else {
                self.export_row(req.manifest_id, &entry.photo_id, req.base_revision)
            }
            .and_then(|row| {
                let session = &row.session;
                let document = &row.document;
                let revision = row.revision;
                let token = row.revision_token.clone();
                let snapshot =
                    lumicraft_io::snapshot_with_document(session.source(), document, revision);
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
                self.check_export_dependencies(session.source(), document, &snapshot)?;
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
        // V4-11：同一份计划再次预检时，相对上次展示计划标出变化行。
        {
            let mut baselines = lock(&self.review_baselines)?;
            if let Some(previous) = baselines.get(&signature) {
                for row in &mut rows {
                    if let Some(prev) = previous
                        .rows
                        .iter()
                        .find(|candidate| candidate.photo_id == row.photo_id)
                    {
                        let (changed, change) = classify_row_change(prev, row);
                        row.changed = changed;
                        row.change = change;
                    } else {
                        row.changed = true;
                        row.change = Some("added".to_string());
                    }
                }
            }
            baselines.insert(
                signature.clone(),
                ReviewBaseline {
                    rows: rows.iter().map(ReviewBaselineRow::from).collect(),
                },
            );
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
            signature,
            target_dir_identity,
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
        self.accept_output_review_excluding(req, id, &[])
    }

    /// V4-11：接纳已核对计划；`excluded` 只允许已标为变化且仍有效的行，其余行保留原序位、
    /// 文件名与编号。成功后清掉该计划的变化基线。
    ///
    /// # Errors
    ///
    /// 确认标识或请求不符、排除项非法、已确认行变化或批次无法持久接纳。
    pub fn accept_output_review_excluding(
        &self,
        req: &BatchExportRequest,
        id: u64,
        excluded: &[String],
    ) -> Result<BatchStart, ServiceError> {
        let review = {
            let mut state = lock(&self.output_review)?;
            let Some(prepared) = state
                .1
                .as_ref()
                .filter(|review| review.id == id && review.request == *req)
            else {
                return Err(ServiceError::Stale("export.review"));
            };
            if matches!(req.scope, ExportScope::Current) && !excluded.is_empty() {
                return Err(ServiceError::Stale("export.review"));
            }
            if let Some(expected) = prepared.target_dir_identity.as_deref() {
                let current = crate::directory_identity(&prepared.request.target_dir)
                    .ok()
                    .map(|(_, identity)| identity);
                if current.as_deref() != Some(expected) {
                    return Err(ServiceError::Stale("export.directory_changed"));
                }
            }
            if excluded.iter().any(|key| {
                prepared
                    .rows
                    .iter()
                    .find(|row| row.photo_id == *key)
                    .is_none_or(|row| !row.changed)
            }) {
                return Err(ServiceError::Stale("export.review"));
            }
            state.1.take().ok_or(ServiceError::Stale("export.review"))?
        };
        self.perform_review_accept(review, req, excluded)
    }

    /// V4-11：桌面接纳入口。以预检确认标识记录在办／未接纳／已接纳并关联队列身份；
    /// 重复请求或回执失联后的查询读取同一条记录，只持久接纳一次。
    ///
    /// # Errors
    ///
    /// 确认标识已在接纳中、请求不符、排除项非法、目录换绑或批次无法接纳。
    #[allow(clippy::too_many_lines)]
    pub fn accept_output_review_tracked(
        &self,
        req: &BatchExportRequest,
        id: u64,
        excluded: &[String],
    ) -> Result<(BatchStart, bool), ServiceError> {
        if let Ok(log) = self.accept_log.lock()
            && let Some(record) = log.get(&id)
        {
            match &record.state {
                AcceptRecordState::Accepted { batch, .. } => {
                    return Ok((BatchStart::Accepted(batch.clone()), false));
                }
                AcceptRecordState::Accepting => {
                    return Err(ServiceError::Busy("export.accepting"));
                }
                AcceptRecordState::NotAccepted => {}
            }
        }
        let review = {
            let mut state = lock(&self.output_review)?;
            let Some(prepared) = state
                .1
                .as_ref()
                .filter(|review| review.id == id && review.request == *req)
            else {
                return Err(ServiceError::Stale("export.review"));
            };
            let dir_rejected = prepared
                .target_dir_identity
                .as_deref()
                .is_some_and(|expected| {
                    let current = crate::directory_identity(&prepared.request.target_dir)
                        .ok()
                        .map(|(_, identity)| identity);
                    current.as_deref() != Some(expected)
                });
            let excluded_rejected = (matches!(req.scope, ExportScope::Current)
                && !excluded.is_empty())
                || excluded.iter().any(|key| {
                    prepared
                        .rows
                        .iter()
                        .find(|row| row.photo_id == *key)
                        .is_none_or(|row| !row.changed)
                });
            if dir_rejected || excluded_rejected {
                if let Ok(mut log) = self.accept_log.lock() {
                    log.insert(
                        id,
                        AcceptRecord {
                            state: AcceptRecordState::NotAccepted,
                        },
                    );
                }
                return Err(if dir_rejected {
                    ServiceError::Stale("export.directory_changed")
                } else {
                    ServiceError::Stale("export.review")
                });
            }
            if let Ok(mut log) = self.accept_log.lock() {
                log.insert(
                    id,
                    AcceptRecord {
                        state: AcceptRecordState::Accepting,
                    },
                );
            }
            state.1.take().ok_or(ServiceError::Stale("export.review"))?
        };
        let result = self.perform_review_accept(review, req, excluded);
        match result {
            Ok(BatchStart::Accepted(batch)) => {
                let queue_id = self.active_queue_id_for(batch.id);
                if let Ok(mut log) = self.accept_log.lock() {
                    log.insert(
                        id,
                        AcceptRecord {
                            state: AcceptRecordState::Accepted {
                                batch_id: batch.id,
                                queue_id,
                                batch: batch.clone(),
                            },
                        },
                    );
                }
                Ok((BatchStart::Accepted(batch), true))
            }
            Ok(BatchStart::Busy) => {
                if let Ok(mut log) = self.accept_log.lock() {
                    log.insert(
                        id,
                        AcceptRecord {
                            state: AcceptRecordState::NotAccepted,
                        },
                    );
                }
                Ok((BatchStart::Busy, false))
            }
            Err(error) => {
                if let Ok(mut log) = self.accept_log.lock() {
                    log.insert(
                        id,
                        AcceptRecord {
                            state: AcceptRecordState::NotAccepted,
                        },
                    );
                }
                Err(error)
            }
        }
    }

    /// V4-11：按确认标识查询接纳状态；未记录返回 `None`。
    #[must_use]
    pub fn export_accept_state(&self, review_id: u64) -> Option<ExportAcceptStateView> {
        let log = self.accept_log.lock().ok()?;
        let record = log.get(&review_id)?;
        Some(match &record.state {
            AcceptRecordState::Accepting => ExportAcceptStateView {
                state: "accepting",
                batch_id: None,
                queue_id: None,
            },
            AcceptRecordState::NotAccepted => ExportAcceptStateView {
                state: "notAccepted",
                batch_id: None,
                queue_id: None,
            },
            AcceptRecordState::Accepted {
                batch_id, queue_id, ..
            } => ExportAcceptStateView {
                state: "accepted",
                batch_id: Some(*batch_id),
                queue_id: queue_id.clone(),
            },
        })
    }

    fn active_queue_id_for(&self, batch_id: u64) -> Option<String> {
        self.batch.lock().ok().and_then(|slot| {
            slot.as_ref()
                .filter(|active| active.id == batch_id)
                .and_then(|active| active.queue_id.clone())
        })
    }

    fn perform_review_accept(
        &self,
        review: PreparedExport,
        req: &BatchExportRequest,
        excluded: &[String],
    ) -> Result<BatchStart, ServiceError> {
        let id = review.id;
        let result = if let Some(named) = &review.named_set {
            self.begin_named_output(req, named, &review.output, &review.rows, excluded)
        } else {
            self.export_begin_inner(req, Some(&review.output), Some(&review.rows), excluded)
        };
        if matches!(&result, Ok(BatchStart::Accepted(_))) {
            if let Ok(mut baselines) = self.review_baselines.lock() {
                baselines.remove(&review.signature);
            }
        } else {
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

    pub(crate) fn export_set_row(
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
        excluded: &[String],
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
            if excluded.contains(&row.photo_id) {
                continue;
            }
            if let Some(reason) = &row.reason {
                let mut ticket = failed_ticket(
                    &Self::set_workspace_entry(member),
                    req,
                    row.file_name.clone(),
                    reason.clone(),
                );
                ticket.preflight_skip = true;
                tickets.push(ticket);
                continue;
            }
            let (session, document, revision, binding, token) = self
                .export_set_row(&set, &row.photo_id)
                .map_err(|_| ServiceError::Stale("export.review_changed"))?;
            let mut snapshot =
                lumicraft_io::snapshot_with_document(session.source(), &document, revision);
            crate::stamp_blur_interpretation(&mut snapshot);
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
                    state: match &ticket.prepare_failure {
                        Some(reason) if ticket.preflight_skip => BatchItemState::Skipped {
                            reason: reason.clone(),
                        },
                        Some(reason) => BatchItemState::Failed {
                            reason: reason.clone(),
                            retryable: false,
                            attempt: 0,
                        },
                        None => BatchItemState::Pending,
                    },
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
        // FIX10：图层树依赖与接纳/重试同口径解析，缺件行在复核时即标出原因。
        let _layer_tree = self.resolve_export_layer_tree(&snapshot, source.effective_size)?;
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
    ) -> Result<ResolvedRow, ServiceError> {
        let manifest_row = self.manifest_lookup(manifest_id, photo_id, base_revision)?;
        {
            let state = lock(&self.state)?;
            if state
                .workspace
                .as_ref()
                .and_then(|group| group.current.as_deref())
                == Some(photo_id)
                && manifest_row
                    .as_ref()
                    .is_none_or(|lookup| lookup.row.kind == "currentConfirmed")
            {
                let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
                if ledger.has_draft() || ledger.revision() != base_revision {
                    return Err(ServiceError::Stale("export.current"));
                }
                let session = state.session.clone().ok_or(ServiceError::NoSession)?;
                let binding = state
                    .binding
                    .clone()
                    .ok_or(ServiceError::Fault("archive.detached"))?;
                return Ok(ResolvedRow {
                    session,
                    document: ledger.confirmed().clone(),
                    revision: ledger.revision(),
                    revision_token: state.variant.as_ref().map(|v| v.revision_token.clone()),
                    binding,
                    variant_id: state.variant.as_ref().map(|v| v.variant_id.clone()),
                });
            }
        }
        let ManifestLookup {
            row,
            binding,
            photo_set,
        } = manifest_row.ok_or(ServiceError::Stale("manifest.row"))?;
        if let Some(photo_set) = photo_set {
            return self.resolve_photo_set_row(photo_set, &row, photo_id);
        }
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
        Ok(ResolvedRow {
            session: prepared.session,
            document,
            revision: row.revision,
            revision_token: row.revision_token.clone(),
            binding,
            variant_id: row.variant_id.clone(),
        })
    }

    fn manifest_lookup(
        &self,
        manifest_id: Option<u64>,
        photo_id: &str,
        base_revision: u64,
    ) -> Result<Option<ManifestLookup>, ServiceError> {
        let Some(id) = manifest_id else {
            return Ok(None);
        };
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
        let row = manifest.rows[index].clone();
        let binding =
            guard
                .bindings
                .get(index)
                .and_then(Clone::clone)
                .ok_or(ServiceError::Fault(
                    row.reason.unwrap_or("source.unavailable"),
                ))?;
        let photo_set = if manifest.source == "photoSet" {
            manifest
                .photo_set_id
                .clone()
                .zip(manifest.photo_set_revision)
        } else {
            None
        };
        Ok(Some(ManifestLookup {
            row,
            binding,
            photo_set,
        }))
    }

    fn resolve_photo_set_row(
        &self,
        photo_set: (String, u64),
        row: &ManifestRow,
        photo_id: &str,
    ) -> Result<ResolvedRow, ServiceError> {
        let (set_id, revision) = photo_set;
        let set = self.export_set(&NamedExportSet { set_id, revision })?;
        let (session, document, revision, binding, revision_token) =
            self.export_set_row(&set, photo_id)?;
        Ok(ResolvedRow {
            session,
            document,
            revision,
            revision_token,
            binding,
            variant_id: row.variant_id.clone(),
        })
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
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)]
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
        let row = if let Some(named) = named_set {
            let set = self.export_set(named)?;
            let (session, document, revision, binding, token) =
                self.export_set_row(&set, photo_id)?;
            let variant_id = set
                .members
                .iter()
                .find(|member| member.member_id == photo_id)
                .map(|member| member.variant_id.clone())
                .filter(|id| !id.is_empty());
            ResolvedRow {
                session,
                document,
                revision,
                revision_token: token,
                binding,
                variant_id,
            }
        } else {
            self.export_row(manifest_id, photo_id, revision)?
        };
        let ResolvedRow {
            session,
            document,
            revision,
            revision_token,
            binding,
            variant_id,
        } = row;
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
        let (_, crop_dimensions) =
            OutputSize::Original.resolve(&snapshot, session.source(), OutputFormat::Png)?;
        let composition_id = preview_composition_id(&snapshot, session.source())?;
        // V4-12/8：100% 局部可由显式区域或裁后归一化观察点 + 物理视口解析；服务返回实际边界。
        let mut view = view;
        let actual_region = if let Some(region) = view.region {
            Some(clamp_preview_region(region, extent))
        } else if let (Some(focus), Some(viewport)) = (view.focus, view.viewport) {
            Some(focus_preview_region(focus, viewport, extent))
        } else {
            None
        };
        view.region = actual_region;
        if actual_region.is_some() {
            // 整幅精确求值前核对完整成本：超硬上限时不进入上游渲染，保留真实定位供适窗回退。
            let output_bytes = ResourceBudget::estimate_work_bytes(extent.0, extent.1)?;
            let crop_bytes =
                ResourceBudget::estimate_work_bytes(crop_dimensions.0, crop_dimensions.1)?;
            if output_bytes.max(crop_bytes) > self.budget.limit(BudgetKind::Work) {
                return Err(ServiceError::BudgetOverLimit("preview_region"));
            }
        }
        let target = if actual_region.is_some() {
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
                RenderTarget::Scaled {
                    region: PixelRegion {
                        x: 0,
                        y: 0,
                        width: crop_dimensions.0,
                        height: crop_dimensions.1,
                    },
                    width: fitted.0,
                    height: fitted.1,
                }
            }
        };
        let identity = ExportPreviewIdentity {
            row_key: photo_id.to_string(),
            photo_id: photo_id.to_string(),
            binding_sha256: binding.sha256.clone(),
            revision,
            revision_token,
            variant_id,
            format: format.as_str(),
            size: size.spec_string(),
            dimensions: extent,
            crop_dimensions,
            composition_id,
            view: if actual_region.is_some() {
                "region"
            } else {
                "fit"
            },
            region: actual_region,
            display_generation: view.display_generation,
            clip: view.clip,
        };
        let mut edr_pixels = None;
        let mut diagnostics = None;
        let mut target_stats = None;
        let mut sample = None;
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
                edr_pixels: &mut edr_pixels,
                diagnostics: &mut diagnostics,
                target_stats: &mut target_stats,
                sample: &mut sample,
            }),
        )?;
        Ok(ExportPreview {
            pixels,
            dimensions: extent,
            color: output.encode.color,
            edr_pixels,
            identity,
            diagnostics,
            target_stats,
            sample,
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
    let selection = crate::diagnostics::DiagnosticSelection {
        exposure: finish.view.diagnose_exposure,
        gamut: finish.view.diagnose_gamut,
    };
    let diagnostics = finish.output.finish_diagnosed(
        &mut image,
        actual,
        0,
        target,
        Some(&spec),
        selection,
        finish.view.region,
    )?;
    *finish.diagnostics = diagnostics;
    if let Some([x, y, width, height]) = finish.view.region {
        image = lumicraft_core::execute(
            &image,
            &RenderTarget::Region(PixelRegion {
                x,
                y,
                width,
                height,
            }),
            1200 * 1200,
        )?;
    }
    // V4-12/10–11：目标统计/取样在目标映射、铺底与水印之后、显示变换与编码之前、
    // HDR 的 EDR / SDR 模拟分流之前取得，两种观看方式读同一目标。
    if selection.any() || finish.view.sample.is_some() {
        *finish.target_stats = Some(crate::diagnostics::target_stats(
            &image,
            format,
            spec.color,
            spec.background,
        ));
        if let Some([sx, sy]) = finish.view.sample {
            *finish.sample = crate::diagnostics::target_sample(
                &image,
                format,
                spec.color,
                spec.background,
                sx,
                sy,
            );
        }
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
