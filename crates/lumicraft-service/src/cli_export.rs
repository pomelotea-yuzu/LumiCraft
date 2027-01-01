//! V4-23 · CLI 共用的行计划、只读快照装配与冻结出片执行。
//!
//! 与桌面 [`crate::EditorService`] 共用核心快照、配方编译、执行器、编码与 `Staged` 发布原语；
//! 不接可写档库、不启动保存线程、不写桌面发布日志。重资源按行申领并在行末释放。

#![allow(
    clippy::missing_errors_doc,
    reason = "本模块作为服务库内部能力使用，错误码通过 CliFailure 暴露"
)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::BufReader;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lumicraft_core::{
    EditDocument, LOCAL_LUT_INTERPRETATION, LocalLutRef, LutCube, RenderPlan, RenderTarget,
    VerifiedLut, spec_for_str,
};
use lumicraft_io::dir_fs::DirHandle;
use lumicraft_io::{
    CubeLimits, CubeReader, EncodeSpec, Faults, Limits, OutcomeJournal, ReadOnlyInput, Staged,
    VerifiedBytes, check_dimension, inspect, working_with_axes,
};
use serde::Serialize;
use sha2::Digest as _;

use crate::archive::PresetRecord;
use crate::archive::{Lookup, interpret_record_variant};
use crate::batch_export::{OutputSize, safe_stem};
use crate::budget::{BudgetConfig, BudgetKind, ResourceBudget};
use crate::cli_archive::{ReadOnlyArchive, ResolvedSelector};
use crate::export::OutputFormat;
use crate::patch::{
    self, AdjustmentPatch, LutPatch, LutSequenceItem, LutSequencePatch, PatchValue,
};

/// 外部 `.cube` 文件在本次运行内的只读绑定（不写档库、不导入资源）。
#[derive(Debug, Clone)]
pub struct ExternalLut {
    pub path: PathBuf,
    pub digest: String,
    pub cube: Arc<LutCube>,
    pub interpretation: String,
}

impl ExternalLut {
    /// 用桌面同一套 3D `.cube` 解析、限额与规范表身份读取外部文件。
    pub fn load(path: &Path) -> Result<Self, CliFailure> {
        let file = std::fs::File::open(path).map_err(|_| {
            CliFailure::new(
                "lut.unreadable",
                format!("LUT 文件无法读取: {}", path.display()),
                false,
            )
        })?;
        let mut reader = CubeReader::new(BufReader::new(file), CubeLimits::default());
        let header = reader
            .read_header()
            .map_err(|e| CliFailure::new("lut.invalid", format!("LUT 文件头无效: {e}"), false))?;
        let mut samples = Vec::with_capacity(
            lumicraft_io::cube_sample_count(header.size)
                .ok_or_else(|| CliFailure::new("lut.invalid", "LUT 维长超出限额".into(), false))?,
        );
        reader
            .read_samples(&header, &mut samples)
            .map_err(|e| CliFailure::new("lut.invalid", format!("LUT 样点无效: {e}"), false))?;
        let cube = Arc::new(
            LutCube::new(header.size, Arc::from(samples))
                .map_err(|_| CliFailure::new("lut.invalid", "LUT 规范表构造失败".into(), false))?,
        );
        let mut hasher = sha2::Sha256::new();
        cube.write_canonical(&mut |chunk| hasher.update(chunk));
        let digest = hex_digest(hasher.finalize());
        Ok(Self {
            path: path.to_path_buf(),
            digest,
            cube,
            interpretation: LOCAL_LUT_INTERPRETATION.to_owned(),
        })
    }

    #[must_use]
    pub fn verified(&self) -> Option<VerifiedLut> {
        VerifiedLut::new(
            Arc::clone(&self.cube),
            self.digest.clone(),
            self.interpretation.clone(),
            None,
        )
        .ok()
    }
}

#[derive(Debug, Clone)]
pub struct CliFailure {
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
}

impl CliFailure {
    #[must_use]
    pub const fn new(code: &'static str, message: String, retryable: bool) -> Self {
        Self {
            code,
            message,
            retryable,
        }
    }
}

impl fmt::Display for CliFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({})", self.message, self.code)
    }
}

impl std::error::Error for CliFailure {}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliReason {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl From<&CliFailure> for CliReason {
    fn from(value: &CliFailure) -> Self {
        Self {
            code: value.code.to_owned(),
            message: value.message.clone(),
            retryable: value.retryable,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RowState {
    Ready,
    Blocked,
    Published,
    Failed,
    NotAttempted,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveKey {
    pub key: String,
    pub requested: Option<f32>,
    pub effective: Option<f32>,
    pub source: String,
    pub reset: bool,
    pub active: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliPlanRow {
    pub index: usize,
    pub selector: String,
    pub state: RowState,
    pub source_path: Option<String>,
    pub source_kind: Option<String>,
    pub variant_id: Option<String>,
    pub revision: Option<u64>,
    pub revision_token: Option<String>,
    pub target: Option<String>,
    pub dimensions: Option<(u32, u32)>,
    pub imaging_id: Option<String>,
    pub plan_id: Option<String>,
    pub effective_keys: Vec<EffectiveKey>,
    pub overridden_luts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<CliReason>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliOutcomeRow {
    pub state: RowState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir_identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<CliReason>,
}

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliSummary {
    pub ready: usize,
    pub blocked: usize,
    pub published: usize,
    pub failed: usize,
    pub not_attempted: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliBatchResult {
    pub rows: Vec<CliPlanRow>,
    pub outcomes: Vec<CliOutcomeRow>,
    pub summary: CliSummary,
    pub dir_identity: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global_error: Option<CliReason>,
}

#[derive(Debug, Clone)]
pub enum CliInputSource {
    File(PathBuf),
    Saved(ResolvedSelector),
    /// 选择器解析失败，按该行阻断处理而不终止其它独立行。
    Blocked(CliFailure),
}

#[derive(Debug, Clone)]
pub struct CliInputItem {
    pub selector: String,
    pub source: CliInputSource,
}

#[derive(Debug)]
pub struct CliExportRequest {
    pub out_dir: PathBuf,
    pub format: OutputFormat,
    pub long_edge: Option<u32>,
    pub preset: Option<PresetRecord>,
    pub external_lut: Option<ExternalLut>,
    pub set: BTreeMap<String, PatchValue>,
    pub sources: BTreeMap<String, String>,
    pub items: Vec<CliInputItem>,
    pub archive: Option<ReadOnlyArchive>,
}

pub struct PreparedRow {
    pub plan: CliPlanRow,
    /// 预检时绑定的目标目录句柄；执行阶段复用同一句柄而非重新按路径打开。
    dir: Option<Arc<DirHandle>>,
    /// 执行时按确切身份重读源、重算快照，不复用预检的重资源。
    saved: Option<ResolvedSelector>,
    source_path: PathBuf,
    expected_identity: String,
    document: EditDocument,
    revision: u64,
    target: RenderTarget,
    local_luts: Vec<VerifiedLut>,
}

fn budget() -> ResourceBudget {
    ResourceBudget::new(BudgetConfig::default())
}

fn limits(config: &BudgetConfig) -> Limits {
    Limits {
        max_source_bytes: config.max_source_bytes,
        max_pixels: config.max_pixels,
        ..Limits::default()
    }
}

fn hex_digest(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.as_ref().len() * 2);
    for byte in bytes.as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// CLI 只写入显式选定的外部目录，拒绝已知的 `LumiCraft` 受管数据目录及其后代。
fn managed_dir_reason(out_dir: &Path, archive: Option<&ReadOnlyArchive>) -> Option<CliFailure> {
    let canonical = out_dir
        .canonicalize()
        .unwrap_or_else(|_| out_dir.to_path_buf());
    if let Some(archive) = archive {
        let workspace = archive.db_path().parent().unwrap_or(Path::new("."));
        let workspace = workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_path_buf());
        if canonical.starts_with(&workspace) {
            return Some(CliFailure::new(
                "output.managed_dir",
                "输出目录不能位于 LumiCraft 档库工作区内".into(),
                false,
            ));
        }
    }
    if canonical.join(crate::archive::DB_FILE_NAME).exists() {
        return Some(CliFailure::new(
            "output.managed_dir",
            "输出目录是 LumiCraft 受管档库目录".into(),
            false,
        ));
    }
    if let Some(home) = std::env::var_os("HOME") {
        let app_support = Path::new(&home).join("Library/Application Support/LumiCraft");
        if canonical.starts_with(&app_support) {
            return Some(CliFailure::new(
                "output.managed_dir",
                "输出目录位于 LumiCraft 应用受管数据目录内".into(),
                false,
            ));
        }
    }
    None
}

fn read_source(
    path: &Path,
    config: &BudgetConfig,
) -> Result<(lumicraft_io::SourceRef, VerifiedBytes), CliFailure> {
    let input = ReadOnlyInput::open(path, config.max_source_bytes).map_err(|e| {
        CliFailure::new(
            "source.unreadable",
            format!("原片无法读取 {}: {e}", path.display()),
            true,
        )
    })?;
    let verified = VerifiedBytes::establish(input);
    let source = inspect(&verified, &limits(config)).map_err(|e| {
        CliFailure::new(
            "source.unrecognized",
            format!("原片无法识别 {}: {e}", path.display()),
            false,
        )
    })?;
    Ok((source, verified))
}

fn source_path_of(item: &CliInputItem) -> Result<PathBuf, CliFailure> {
    match &item.source {
        CliInputSource::File(path) => Ok(path.clone()),
        CliInputSource::Saved(resolved) => {
            if std::str::from_utf8(&resolved.source_path_bytes).is_err() {
                return Err(CliFailure::new(
                    "source.path_not_utf8",
                    format!("已保存原片路径无法表示为 UTF-8: {}", item.selector),
                    false,
                ));
            }
            Ok(PathBuf::from(std::ffi::OsStr::from_bytes(
                &resolved.source_path_bytes,
            )))
        }
        CliInputSource::Blocked(failure) => Err(failure.clone()),
    }
}

fn baseline_patch_from_set(set: &BTreeMap<String, PatchValue>) -> AdjustmentPatch {
    let mut patch = AdjustmentPatch::default_for_v4();
    patch.format_version = patch::PATCH_FORMAT_VERSION;
    patch.entries.clone_from(set);
    patch
}

fn external_lut_patch(lut: &ExternalLut) -> AdjustmentPatch {
    let mut patch = AdjustmentPatch::default_for_v4();
    patch.format_version = patch::PATCH_FORMAT_VERSION_V7;
    patch.local_lut = Some(LutPatch::Sequence(LutSequencePatch {
        items: vec![LutSequenceItem {
            content_sha256: lut.digest.clone(),
            interpretation: lut.interpretation.clone(),
            strength_percent: 100,
            enabled: true,
        }],
        skipped_masked: 0,
    }));
    patch
}

fn strip_lut(patch: &AdjustmentPatch) -> AdjustmentPatch {
    let mut copy = patch.clone();
    copy.local_lut = None;
    copy
}

fn effective_lut_refs(doc: &EditDocument) -> Vec<LocalLutRef> {
    let mut refs = Vec::new();
    if let Some(stack) = doc.lut_stack.as_ref() {
        for item in &stack.entries {
            if item.enabled && item.strength_percent > 0 {
                refs.push(LocalLutRef {
                    content_sha256: item.content_sha256.clone(),
                    interpretation: item.interpretation.clone(),
                    strength_percent: item.strength_percent,
                    mask_id: None,
                });
            }
        }
    } else if let Some(reference) = doc.local_lut.as_ref()
        && reference.is_effective()
    {
        refs.push(reference.clone());
    }
    refs
}

#[allow(
    clippy::too_many_lines,
    reason = "逐行预检按固定顺序展开输入、预设、参数、尺寸和冲突"
)]
fn prepare_row(
    item: &CliInputItem,
    index: usize,
    request: &CliExportRequest,
    config: &BudgetConfig,
    dir: &DirHandle,
    used_names: &mut BTreeSet<String>,
) -> PreparedRow {
    let blocked = |failure: CliFailure| PreparedRow {
        plan: CliPlanRow {
            index,
            selector: item.selector.clone(),
            state: RowState::Blocked,
            source_path: None,
            source_kind: None,
            variant_id: None,
            revision: None,
            revision_token: None,
            target: None,
            dimensions: None,
            imaging_id: None,
            plan_id: None,
            effective_keys: Vec::new(),
            overridden_luts: Vec::new(),
            reason: Some(CliReason::from(&failure)),
        },
        dir: None,
        saved: None,
        source_path: PathBuf::new(),
        expected_identity: String::new(),
        document: EditDocument::baseline(),
        revision: 0,
        target: RenderTarget::Full,
        local_luts: Vec::new(),
    };
    if let CliInputSource::Blocked(failure) = &item.source {
        return blocked(failure.clone());
    }
    let path = match source_path_of(item) {
        Ok(path) => path,
        Err(failure) => return blocked(failure),
    };
    let (source, _bytes) = match read_source(&path, config) {
        Ok(pair) => pair,
        Err(failure) => return blocked(failure),
    };
    let saved = match &item.source {
        CliInputSource::File(_) | CliInputSource::Blocked(_) => None,
        CliInputSource::Saved(resolved) => {
            if !resolved
                .source_sha256
                .eq_ignore_ascii_case(&source.identity.as_hex())
            {
                return blocked(CliFailure::new(
                    "source.changed",
                    format!("原片内容相对已保存版本发生变化: {}", item.selector),
                    false,
                ));
            }
            Some(resolved.clone())
        }
    };
    let revision = saved.as_ref().map_or(0, |s| s.revision);
    let mut document = EditDocument::baseline();
    if let Some(resolved) = &saved {
        let lookup = interpret_record_variant(
            resolved.source_id,
            i64::try_from(resolved.revision).unwrap_or(i64::MAX),
            resolved.document_schema,
            &resolved.image_versions,
            &resolved.document,
            &resolved.variant_id,
            &resolved.variant_name,
            &resolved.revision_token,
            source.source_kind(),
            source.effective_size,
            &|reason| Lookup::Incompatible(reason),
        );
        match lookup {
            Lookup::Matched(record) => document = record.document,
            Lookup::SourceChanged { .. } => {
                return blocked(CliFailure::new(
                    "source.changed",
                    format!("原片已替换: {}", item.selector),
                    false,
                ));
            }
            Lookup::Incompatible(reason) => {
                return blocked(CliFailure::new(
                    "archive.incompatible",
                    format!(
                        "已保存文档无法解释 ({}): {}",
                        reason.stable_code(),
                        item.selector
                    ),
                    false,
                ));
            }
            Lookup::Clean => {
                return blocked(CliFailure::new(
                    "archive.row_missing",
                    format!("已保存修订不存在: {}", item.selector),
                    false,
                ));
            }
        }
    }
    let extent = source.effective_size;
    let preset_patch = match request
        .preset
        .as_ref()
        .map(crate::trial::project_default_preset)
    {
        Some(Ok(projected)) => Some(projected),
        Some(Err(error)) => {
            return blocked(CliFailure::new(
                "preset.incompatible",
                format!("预设无法应用到该行: {error}"),
                false,
            ));
        }
        None => None,
    };
    if request.external_lut.is_none()
        && preset_patch
            .as_ref()
            .is_some_and(|p| matches!(p.local_lut, Some(LutPatch::Set(_))))
        && effective_lut_refs(&document).len() > 1
    {
        return blocked(CliFailure::new(
            "lut.group_confirm_required",
            "旧预设的单条 LUT 与基线多条 LUT 冲突；请显式传 --lut 确认整组替换，或改用带明确序列的预设".into(),
            false,
        ));
    }
    let confirm_replace = request.external_lut.is_some();
    // 先确定整组文件 LUT 覆盖，再应用预设其它项与显式参数，最后核验实际生效的 LUT。
    let mut effects = Vec::new();
    if let Some(lut) = &request.external_lut {
        document = match crate::style_preflight::merge_effective_lut(
            &document,
            &external_lut_patch(lut),
            &document,
            source.source_kind(),
            extent,
            true,
        ) {
            Ok(outcome) => outcome.document,
            Err(error) => {
                return blocked(CliFailure::new(
                    "lut.invalid",
                    format!("外部 LUT 无法应用: {error}"),
                    false,
                ));
            }
        };
    }
    if let Some(preset) = &preset_patch {
        match crate::style_preflight::merge_effective_lut(
            &document,
            &strip_lut(preset),
            &document,
            source.source_kind(),
            extent,
            confirm_replace,
        ) {
            Ok(outcome) => {
                effects.extend(outcome.effects.into_iter().map(|effect| {
                    (
                        effect.clone(),
                        "preset".to_owned(),
                        preset.entries.get(&effect.key).cloned(),
                    )
                }));
                document = outcome.document;
            }
            Err(error) => {
                let code = if matches!(
                    error,
                    crate::error::ServiceError::Patch(patch::PatchError::LutGroupConfirmRequired)
                ) {
                    "lut.group_confirm_required"
                } else {
                    "patch.incompatible"
                };
                return blocked(CliFailure::new(
                    code,
                    format!("预设补丁不适用: {error}"),
                    false,
                ));
            }
        }
    }
    if !request.set.is_empty() {
        let set_patch = baseline_patch_from_set(&request.set);
        match crate::style_preflight::merge_effective_lut(
            &document,
            &set_patch,
            &document,
            source.source_kind(),
            extent,
            confirm_replace,
        ) {
            Ok(outcome) => {
                effects.extend(outcome.effects.into_iter().map(|effect| {
                    let origin = request
                        .sources
                        .get(&format!("set.{}", effect.key))
                        .cloned()
                        .unwrap_or_else(|| "terminal".into());
                    (
                        effect.clone(),
                        origin,
                        set_patch.entries.get(&effect.key).cloned(),
                    )
                }));
                document = outcome.document;
            }
            Err(error) => {
                return blocked(CliFailure::new(
                    "patch.incompatible",
                    format!("显式参数不适用: {error}"),
                    false,
                ));
            }
        }
    }
    let mut local_luts = Vec::new();
    let mut overridden_luts = Vec::new();
    if let Some(lut) = &request.external_lut {
        overridden_luts.push(format!(
            "外部文件 LUT {} ({}) 100% 整组替换",
            lut.path.to_string_lossy(),
            lut.digest
        ));
        if let Some(verified) = lut.verified() {
            local_luts.push(verified);
        }
    } else {
        for reference in effective_lut_refs(&document) {
            let found = request
                .archive
                .as_ref()
                .and_then(|archive| archive.load_lut(&reference).transpose())
                .transpose();
            match found {
                Ok(Some(verified)) => local_luts.push(verified),
                Ok(None) | Err(_) => {
                    return blocked(CliFailure::new(
                        "lut.missing",
                        format!("已保存 LUT 缺件: {}", reference.content_sha256),
                        true,
                    ));
                }
            }
        }
    }
    let snapshot =
        match crate::batch_export::accept::snapshot_for_document(&source, &document, revision) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return blocked(CliFailure::new(
                    "snapshot.invalid",
                    format!("快照构造失败: {error}"),
                    false,
                ));
            }
        };
    let size = request
        .long_edge
        .map_or(OutputSize::Original, OutputSize::MaxLongEdge);
    let (target, dimensions) = match size.resolve(&snapshot, &source, request.format) {
        Ok(pair) => pair,
        Err(error) => {
            return blocked(CliFailure::new(
                "size.invalid",
                format!("输出尺寸不可解析: {error}"),
                false,
            ));
        }
    };
    let plan = match RenderPlan::compile_with_local_lut(
        &snapshot,
        target,
        &[],
        Some(local_luts.as_slice()),
    ) {
        Ok(plan) => plan,
        Err(error) => {
            return blocked(CliFailure::new(
                "plan.incompatible",
                format!("执行计划无法编译（含可能缺件的受管附件）: {error}"),
                false,
            ));
        }
    };
    let ext = if request.format == OutputFormat::Png {
        "png"
    } else {
        "jpg"
    };
    let stem = path
        .file_stem()
        .map_or_else(|| "export".to_owned(), |s| s.to_string_lossy().to_string());
    let file_name = format!("{}.{ext}", safe_stem(&stem));
    if !used_names.insert(file_name.clone()) {
        return blocked(CliFailure::new(
            "output.batch_collision",
            format!("批内多行计划写至同一文件名: {file_name}"),
            false,
        ));
    }
    match dir.exists(&file_name) {
        Ok(false) => {}
        _ => {
            return blocked(CliFailure::new(
                "output.target_exists",
                format!("目标文件已存在: {file_name}"),
                false,
            ));
        }
    }
    let effective_keys = effective_keys(request, &document, source.source_kind(), &effects);
    let plan_row = CliPlanRow {
        index,
        selector: saved
            .as_ref()
            .map_or_else(|| item.selector.clone(), |s| s.selector.clone()),
        state: RowState::Ready,
        source_path: Some(path.to_string_lossy().to_string()),
        source_kind: Some(format!("{:?}", source.source_kind())),
        variant_id: saved.as_ref().map(|s| s.variant_id.clone()),
        revision: saved.as_ref().map(|s| s.revision),
        revision_token: saved.as_ref().map(|s| s.revision_token.clone()),
        target: Some(file_name),
        dimensions: Some(dimensions),
        imaging_id: Some(plan.imaging_id.clone()),
        plan_id: Some(plan.plan_id.clone()),
        effective_keys,
        overridden_luts,
        reason: None,
    };
    PreparedRow {
        plan: plan_row,
        dir: None,
        saved,
        source_path: path,
        expected_identity: source.identity.as_hex(),
        document,
        revision,
        target,
        local_luts,
    }
}

type KeyEffect = (
    crate::style_preflight::EffectRow,
    String,
    Option<PatchValue>,
);

fn effective_keys(
    _request: &CliExportRequest,
    document: &EditDocument,
    kind: lumicraft_core::SourceKind,
    effects: &[KeyEffect],
) -> Vec<EffectiveKey> {
    use crate::style_preflight::EffectKind;

    let mut by_key: BTreeMap<String, EffectiveKey> = BTreeMap::new();
    for (effect, source, requested_value) in effects {
        let spec = spec_for_str(&effect.key);
        let requested = requested_value.as_ref().and_then(|value| match value {
            PatchValue::Set(lumicraft_core::ParamValue::F32(v)) => Some(*v),
            _ => None,
        });
        let effective = spec.map(|s| document.global.f32(&s.key));
        let applies = spec.is_none_or(|s| {
            s.applies_to == lumicraft_core::Applicability::AllSources
                || kind == lumicraft_core::SourceKind::Raw
        });
        let reset = effect.kind == EffectKind::Reset;
        let active = applies && effect.kind == EffectKind::Changed;
        let note = if applies {
            match effect.kind {
                EffectKind::SkippedPaused => Some(format!(
                    "skippedPaused:{}",
                    effect.group.unwrap_or("unknown")
                )),
                EffectKind::InactiveByMono => Some("inactiveByMono".to_owned()),
                EffectKind::Reset => Some("effect.reset".to_owned()),
                EffectKind::Changed => None,
            }
        } else {
            Some("param.unsupported_for_source".to_owned())
        };
        by_key.insert(
            effect.key.clone(),
            EffectiveKey {
                key: effect.key.clone(),
                requested,
                effective,
                source: source.clone(),
                reset,
                active,
                note,
            },
        );
    }
    by_key.into_values().collect()
}

/// 生成独立、可解析的执行前行计划；不创建文件或触发档库写流程。
///
/// # Errors
///
/// 输出目录被替换为受管目录或目录句柄不可用时返回全局失败。
pub fn plan_rows(request: &CliExportRequest) -> Result<Vec<PreparedRow>, CliFailure> {
    if let Some(failure) = managed_dir_reason(&request.out_dir, request.archive.as_ref()) {
        return Err(failure);
    }
    let dir =
        Arc::new(DirHandle::open(&request.out_dir).map_err(|_| {
            CliFailure::new("output.dir_unavailable", "输出目录不可用".into(), true)
        })?);
    let config = budget();
    let mut used_names = BTreeSet::new();
    let mut rows: Vec<PreparedRow> = request
        .items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            prepare_row(item, index, request, config.config(), &dir, &mut used_names)
        })
        .collect();
    for row in &mut rows {
        row.dir = Some(Arc::clone(&dir));
    }
    Ok(rows)
}

/// 执行一行：按冻结身份重读源与文档、编译、执行、编码并经同一目录句柄独占发布。
#[allow(
    clippy::too_many_lines,
    reason = "单行出片按冻结重验、显影、执行、编码和发布顺序展开"
)]
fn execute_row(
    row: &PreparedRow,
    request: &CliExportRequest,
    dir: &Arc<DirHandle>,
    dir_identity: &str,
) -> CliOutcomeRow {
    let config = budget();
    let Some(file_name) = row.plan.target.as_deref() else {
        return CliOutcomeRow {
            state: RowState::Failed,
            published: None,
            published_bytes: None,
            dir_identity: None,
            reason: row.plan.reason.clone(),
        };
    };
    let fail = |failure: CliFailure| CliOutcomeRow {
        state: RowState::Failed,
        published: None,
        published_bytes: None,
        dir_identity: None,
        reason: Some(CliReason::from(&failure)),
    };
    // 同一档库实例内按已固定令牌重读确切文档，防止预检与执行间整库替换。
    if let Some(saved) = &row.saved {
        let Some(archive) = &request.archive else {
            return fail(CliFailure::new(
                "archive.changed",
                "档库句柄已丢失".into(),
                true,
            ));
        };
        if let Err(error) = archive.ensure_identity() {
            return fail(CliFailure::new(
                "archive.changed",
                format!("预检后档库实例已变化: {error}"),
                true,
            ));
        }
        match archive.freeze(std::slice::from_ref(saved)) {
            Ok(frozen)
                if frozen.len() == 1 && frozen[0].frozen.revision_token == saved.revision_token => {
            }
            _ => {
                return fail(CliFailure::new(
                    "variant.stale",
                    format!("已固定修订已更替: {}", saved.selector),
                    false,
                ));
            }
        }
    }
    if !dir.still_resolves() || dir.identity().as_string() != dir_identity {
        return fail(CliFailure::new(
            "output.dir_changed",
            "输出目录已变化，停止向该路径发布".into(),
            true,
        ));
    }
    if dir.exists(file_name).unwrap_or(true) {
        return fail(CliFailure::new(
            "output.target_exists",
            format!("目标文件已存在: {file_name}"),
            false,
        ));
    }
    let (source, bytes) = match read_source(&row.source_path, config.config()) {
        Ok(pair) => pair,
        Err(failure) => return fail(failure),
    };
    if source.identity.as_hex() != row.expected_identity {
        return fail(CliFailure::new(
            "source.changed",
            "原片内容在预检后发生变化".into(),
            false,
        ));
    }
    let snapshot = match crate::batch_export::accept::snapshot_for_document(
        &source,
        &row.document,
        row.revision,
    ) {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return fail(CliFailure::new(
                "snapshot.invalid",
                format!("快照重读失败: {error}"),
                false,
            ));
        }
    };
    let plan = match RenderPlan::compile_with_local_lut(
        &snapshot,
        row.target,
        &[],
        Some(row.local_luts.as_slice()),
    ) {
        Ok(plan) if plan.plan_id == row.plan.plan_id.as_deref().unwrap_or_default() => plan,
        Ok(_) => {
            return fail(CliFailure::new(
                "plan.changed",
                "执行计划身份变化".into(),
                false,
            ));
        }
        Err(error) => {
            return fail(CliFailure::new(
                "plan.incompatible",
                format!("执行计划编译失败: {error}"),
                false,
            ));
        }
    };
    let upstream = plan.develop_inputs();
    let exposure = match lumicraft_io::exposure_plan(&source, upstream.exposure_ev) {
        Ok(exposure) => exposure,
        Err(error) => {
            return fail(CliFailure::new(
                "exposure.invalid",
                error.to_string(),
                false,
            ));
        }
    };
    let axes = match source.source_kind() {
        lumicraft_core::SourceKind::Raw => lumicraft_io::RawAxes {
            temperature_offset: upstream.temperature,
            tint_offset: upstream.tint,
            develop: crate::raw_develop_spec(&source, &plan),
        },
        lumicraft_core::SourceKind::Ordinary => lumicraft_io::RawAxes::default(),
    };
    let _work_lease = match config.try_acquire(
        BudgetKind::Work,
        ResourceBudget::estimate_work_bytes(source.effective_size.0, source.effective_size.1)
            .unwrap_or(u64::MAX),
    ) {
        Ok(lease) => lease,
        Err(error) => return fail(CliFailure::new("budget.work", error.to_string(), true)),
    };
    let working =
        match working_with_axes(&source, &bytes, &limits(config.config()), &exposure, axes) {
            Ok(working) => working,
            Err(error) => return fail(CliFailure::new("decode.failed", error.to_string(), false)),
        };
    let frame = match lumicraft_core::execute_plan(&plan, &working, config.config().max_pixels) {
        Ok(frame) => frame,
        Err(error) => return fail(CliFailure::new("exec.failed", error.to_string(), false)),
    };
    let (alpha, background) = if request.format == OutputFormat::Png {
        (
            lumicraft_io::AlphaHandling::Keep,
            lumicraft_io::Background::KeepAlpha,
        )
    } else {
        (
            lumicraft_io::AlphaHandling::FlattenOnLinearWhite,
            lumicraft_io::Background::LinearWhite,
        )
    };
    let pixels = lumicraft_io::to_srgb8(&frame, alpha);
    let encoded = match lumicraft_io::encode_8bit(
        &pixels,
        &EncodeSpec {
            format: request.format.encode_format(),
            depth: lumicraft_io::ColorDepth::Eight,
            color: lumicraft_io::OutputColor::Srgb,
            background,
            quality: lumicraft_io::JPEG_QUALITY,
            compression: lumicraft_io::PNG_ZLIB_LEVEL,
        },
    ) {
        Ok(encoded) => encoded,
        Err(error) => return fail(CliFailure::new("encode.failed", error.to_string(), true)),
    };
    if let Err(error) = check_dimension(
        request.format.encode_format(),
        (pixels.width, pixels.height),
    ) {
        return fail(CliFailure::new("size.invalid", format!("{error:?}"), false));
    }
    let _encode_lease = match config.try_acquire(
        BudgetKind::Encode,
        u64::try_from(encoded.len()).unwrap_or(u64::MAX),
    ) {
        Ok(lease) => lease,
        Err(error) => return fail(CliFailure::new("budget.encode", error.to_string(), true)),
    };
    let mut staged = match Staged::stage_in_handle(Arc::clone(dir), file_name, "cli") {
        Ok(staged) => staged,
        Err(error) => {
            return fail(CliFailure::new(
                "publish.stage_failed",
                error.to_string(),
                true,
            ));
        }
    };
    if let Err(error) = staged.write(&encoded, &Faults::None) {
        return fail(CliFailure::new(
            "publish.write_failed",
            error.to_string(),
            true,
        ));
    }
    let mut journal = OutcomeJournal::new();
    let bytes = match staged.publish(&Faults::None, &mut journal) {
        Ok(bytes) => bytes,
        Err(error) => return fail(CliFailure::new("publish.failed", error.to_string(), true)),
    };
    CliOutcomeRow {
        state: RowState::Published,
        published: Some(dir.path().join(file_name).to_string_lossy().to_string()),
        published_bytes: Some(bytes),
        dir_identity: Some(dir.identity().as_string()),
        reason: None,
    }
}

/// 执行预检后的行计划；共享发布保护限定到同一目录句柄。
///
/// # Errors
///
/// 输出目录不可用或属于受管目录。
pub fn execute_rows(
    request: &CliExportRequest,
    prepared: Vec<PreparedRow>,
) -> Result<CliBatchResult, CliFailure> {
    let Some(dir) = prepared.first().and_then(|row| row.dir.clone()) else {
        return Ok(CliBatchResult {
            rows: Vec::new(),
            outcomes: Vec::new(),
            summary: CliSummary::default(),
            dir_identity: None,
            global_error: None,
        });
    };
    let dir_identity = dir.identity().as_string();
    let mut rows = Vec::with_capacity(prepared.len());
    let mut outcomes = Vec::with_capacity(prepared.len());
    let mut summary = CliSummary::default();
    let mut global_error = None;
    for item in prepared {
        if item.plan.state == RowState::Blocked {
            summary.blocked += 1;
            outcomes.push(CliOutcomeRow {
                state: RowState::NotAttempted,
                published: None,
                published_bytes: None,
                dir_identity: None,
                reason: item.plan.reason.clone(),
            });
            rows.push(item.plan);
            continue;
        }
        if global_error.is_some() {
            summary.not_attempted += 1;
            outcomes.push(CliOutcomeRow {
                state: RowState::NotAttempted,
                published: None,
                published_bytes: None,
                dir_identity: None,
                reason: None,
            });
            rows.push(item.plan);
            continue;
        }
        if !dir.still_resolves() || dir.identity().as_string() != dir_identity {
            global_error = Some(CliReason::from(&CliFailure::new(
                "output.dir_changed",
                "输出目录在批次执行期间被替换；不会向替代目录写出".into(),
                true,
            )));
            summary.not_attempted += 1;
            outcomes.push(CliOutcomeRow {
                state: RowState::NotAttempted,
                published: None,
                published_bytes: None,
                dir_identity: None,
                reason: None,
            });
            rows.push(item.plan);
            continue;
        }
        let outcome = execute_row(&item, request, &dir, &dir_identity);
        match outcome.state {
            RowState::Published => summary.published += 1,
            _ => summary.failed += 1,
        }
        outcomes.push(outcome);
        rows.push(item.plan);
    }
    Ok(CliBatchResult {
        rows,
        outcomes,
        summary,
        dir_identity: Some(dir_identity),
        global_error,
    })
}
