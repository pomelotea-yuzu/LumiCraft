//! V3-23 · 排版作品的服务编排。
//!
//! 作品生命周期（新建／列表／打开／提交一步／视图状态／删除）走独立存档
//! （见 [`crate::archive::layout`]），与照片编辑的会话账本彼此独立。工作区切换、
//! 缩放、选择是视图状态，不产生修订。
//!
//! 固定照片来源（设计 §2）：从当前已确认修法解析确切内容身份、方案/修订、
//! 裁后尺寸、输入解释与成像依赖，冻结成 [`PhotoBinding`]。来源随后改版、删版或
//! 同名异图都不改变已放入排版的那份；换片是显式的一步，可撤销。

#![allow(clippy::too_many_lines)]

use std::io::Read as _;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    EditDocument, FrameFraming, FrameTransform, LayoutDocument, LayoutNode, LayoutNodeKind,
    PendingPhoto, PhotoBinding, ROOT_NODE_ID,
};

use crate::archive::{
    Archive, LayoutAssetEntry, LayoutAssetKind, LayoutHistorySnapshot, LayoutNavigate,
    SourceBinding,
};
use crate::error::ServiceError;

use crate::EditorService;

/// V4-03：排版写入把真实修订冲突与存档 I/O 失败分开，后者保留原始存档错误以便重试。
fn layout_archive_error(error: crate::archive::ArchiveError) -> ServiceError {
    match error {
        crate::archive::ArchiveError::Rejected
        | crate::archive::ArchiveError::Write("layout_commit_stale" | "layout_nav_stale") => {
            ServiceError::Stale("layout.stale_revision")
        }
        other => ServiceError::Archive(other),
    }
}

fn walk_badge_rows(
    node: &LayoutNode,
    provider: &crate::composition_asset::LocalFileCompositionProvider,
    rows: &mut Vec<serde_json::Value>,
) {
    use crate::compositing::CompositionAssetProvider as _;
    if let LayoutNodeKind::Badge(badge) = &node.kind {
        let asset = &badge.asset;
        let reason = match provider.load(0, &asset.content_id, &asset.builtin, &asset.locator) {
            Ok(raw)
                if raw.width == asset.width
                    && raw.height == asset.height
                    && raw.interpretation == asset.interpretation
                    && raw.operator_version == asset.operator_version =>
            {
                String::new()
            }
            Ok(_) => "layout.badge_mismatch".to_string(),
            Err(error) => match error {
                ServiceError::External(ref code) if code.contains("content_mismatch") => {
                    "layout.badge_mismatch".to_string()
                }
                _ => "layout.badge_missing".to_string(),
            },
        };
        rows.push(serde_json::json!({
            "nodeId": node.node_id,
            "name": node.name,
            "resolvable": reason.is_empty(),
            "reason": reason,
        }));
    }
    for child in &node.children {
        walk_badge_rows(child, provider, rows);
    }
}

/// 按节点 ID 在排版树内定位节点（只读）。
fn find_layout_node(node: &LayoutNode, id: u64) -> Option<&LayoutNode> {
    if node.node_id == id {
        return Some(node);
    }
    for child in &node.children {
        if let Some(found) = find_layout_node(child, id) {
            return Some(found);
        }
    }
    None
}

/// 稳定作品 ID：时间纳秒 + 单调序列，只增不复用。
pub fn new_layout_asset_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("la{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

/// V4-19 任务4 · 原片基线文档：HDR 源带初始分支，其余用普通基线。
fn baseline_document_for(prepared: &crate::PreparedSource) -> EditDocument {
    match &prepared.session.source().hdr {
        Some(info) if info.expandable => EditDocument::baseline_for_hdr(info.branch, info.sdr_base),
        _ => EditDocument::baseline(),
    }
}

/// 收集整棵树内已绑定画框的诊断行（nodeId、名称与绑定 JSON）。
fn collect_frame_bindings(node: &LayoutNode, out: &mut Vec<serde_json::Value>) {
    if let LayoutNodeKind::Frame {
        binding: Some(binding),
        ..
    } = &node.kind
    {
        out.push(serde_json::json!({
            "nodeId": node.node_id,
            "name": node.name,
            "binding": {
                "contentId": binding.content_id,
                "variantId": binding.variant_id,
                "revision": binding.revision,
                "cropWidth": binding.crop_width,
                "cropHeight": binding.crop_height,
                "inputInterpretation": binding.input_interpretation,
                "imagingDeps": binding.imaging_deps,
            },
        }));
    }
    for child in &node.children {
        collect_frame_bindings(child, out);
    }
}

/// 按 nodeId 找节点（只读）。
fn find_node_ref(root: &LayoutNode, id: u64) -> Option<&LayoutNode> {
    if root.node_id == id {
        return Some(root);
    }
    for child in &root.children {
        if let Some(found) = find_node_ref(child, id) {
            return Some(found);
        }
    }
    None
}

/// V4-19 任务5 · 与整幅预检同口径的来源定位：版本身份优先，摘要唯一路径回退。
pub(crate) fn resolve_source_for_binding(
    archive: &Archive,
    binding: &PhotoBinding,
) -> Result<SourceBinding, ServiceError> {
    if !binding.variant_id.is_empty()
        && let Some(source) = archive
            .binding_for_variant(&binding.variant_id, &binding.content_id)
            .map_err(|_| ServiceError::Fault("layout.archive"))?
    {
        return Ok(source);
    }
    archive
        .binding_by_sha(&binding.content_id)
        .map_err(|_| ServiceError::Fault("layout.archive"))?
        .ok_or(ServiceError::Fault("layout.source_unverified"))
}

/// 候选路径字节核验：与目标内容身份一致才接受重连。
pub(crate) fn verify_relink_candidate(
    service: &EditorService,
    candidate_path: &std::path::Path,
    content_id: &str,
) -> Result<SourceBinding, ServiceError> {
    let max_bytes = service.budget.config().max_source_bytes;
    if !candidate_path.is_file() {
        return Err(ServiceError::Fault("layout.source_missing"));
    }
    if let Some(size) = std::fs::metadata(candidate_path).ok().map(|m| m.len())
        && size > max_bytes
    {
        return Err(ServiceError::Stale("layout.relink_mismatch"));
    }
    // 直接按字节摘要核对候选身份：同一份字节才允许接回（同名错件拒绝）。
    let sha = crate::backup::file_sha256(candidate_path)
        .map_err(|_| ServiceError::Fault("layout.source_missing"))?;
    if !sha.eq_ignore_ascii_case(content_id) {
        return Err(ServiceError::Stale("layout.relink_mismatch"));
    }
    let canonical = candidate_path
        .canonicalize()
        .map_err(|_| ServiceError::Fault("layout.source_missing"))?;
    Ok(SourceBinding::new(canonical, sha))
}

/// 已放框绑定核验：来源定位 + 字节核验，返回确认的来源路径。
/// 与待放解析共用多候选口径（活动工作区 → 档库版本身份 → 摘要唯一回退）。
fn verify_frame_binding(
    service: &EditorService,
    _archive: &Archive,
    binding: &PhotoBinding,
) -> Result<SourceBinding, ServiceError> {
    let source = service.resolve_source_multi(&binding.content_id, &binding.variant_id)?;
    let prepared = match service.prepare_source_expected(&source.canonical_path, Some(&source)) {
        Ok(prepared) => prepared,
        Err(ServiceError::Io(ref e)) if e.code() == lumicraft_io::IoErrorCode::NotFound => {
            return Err(ServiceError::Fault("layout.source_missing"));
        }
        Err(ServiceError::Fault("source.identity_mismatch")) => {
            return Err(ServiceError::Fault("layout.source_replaced"));
        }
        Err(e) => return Err(e),
    };
    let extent = prepared.info.effective_size;
    if !binding.input_interpretation.is_empty()
        && binding.input_interpretation != format!("{}:{}", extent.0, extent.1)
    {
        return Err(ServiceError::Fault("layout.source_changed"));
    }
    Ok(source)
}

/// 按冻结照片绑定取回该修订的确认文档（当前头或该方案持久历史步骤）。
///
/// 优先读取入版时保存的共享确认文档（含未编辑基线，且不随来源改版/删版变化）；
/// 否则按冻结行与持久历史精确取回带入时的修订。单放、网格填格与整幅装配共用。
///
/// # Errors
/// 修订缺失、来源不兼容或已改版时返回稳定诊断码。
pub(crate) fn load_frozen_binding_document(
    archive: &Archive,
    source: &SourceBinding,
    binding: &PhotoBinding,
    kind: lumicraft_core::SourceKind,
    extent: (u32, u32),
) -> Result<EditDocument, ServiceError> {
    use crate::archive::Lookup;
    if let Some(document) = archive
        .load_layout_confirmed_document(&binding.content_id, &binding.variant_id, binding.revision)
        .map_err(|_| ServiceError::Fault("layout.archive"))?
    {
        return Ok(document);
    }
    let rows = archive
        .frozen_rows(std::slice::from_ref(&source.canonical_path))
        .map_err(|_| ServiceError::Fault("layout.archive"))?;
    let variant = (!binding.variant_id.is_empty()).then_some(binding.variant_id.as_str());
    match Archive::lookup_frozen_variant(&rows, source, variant, kind, extent) {
        Lookup::Matched(record) => {
            if record.revision == binding.revision {
                return Ok(record.document);
            }
            if let Ok(Some(history)) = archive.load_history(source, &record.variant_id) {
                let found = std::iter::once(&history.current)
                    .chain(history.undo.iter())
                    .chain(history.redo.iter())
                    .find(|step| step.revision == binding.revision);
                if let Some(step) = found {
                    return Ok(step.document.clone());
                }
            }
            Err(ServiceError::Fault("layout.revision_missing"))
        }
        Lookup::Incompatible(_) => Err(ServiceError::Fault("layout.binding_incompatible")),
        Lookup::SourceChanged { .. } => Err(ServiceError::Fault("layout.source_changed")),
        Lookup::Clean => Err(ServiceError::Fault("layout.source_unavailable")),
    }
}

/// 一棵树里下一个可用的稳定节点 ID：现有最大 ID + 1。
fn next_node_id(doc: &LayoutDocument) -> u64 {
    fn walk(node: &LayoutNode, max: &mut u64) {
        *max = (*max).max(node.node_id);
        for child in &node.children {
            walk(child, max);
        }
    }
    let mut max = ROOT_NODE_ID;
    walk(&doc.root, &mut max);
    max + 1
}

/// 打开一件作品时返回给服务的完整快照。
#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOpen {
    pub asset_id: String,
    pub display_name: String,
    pub revision: u64,
    pub document: LayoutDocument,
    pub view_state: String,
    pub history: Option<LayoutHistorySnapshot>,
}

/// V4-20 · 另存模板预览：派生文档与清单，附作品/目标模板修订供界面核对。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplatePreview {
    #[serde(flatten)]
    pub derivation: lumicraft_core::TemplateDerivation,
    pub work_revision: u64,
    pub template_id: String,
    pub template_revision: u64,
}

/// V4-20 · 旧模板清理预览：清理后的可复用文档与修订身份。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateCleanupPreview {
    #[serde(flatten)]
    pub derivation: lumicraft_core::TemplateDerivation,
    pub template_id: String,
    pub template_revision: u64,
    /// 模板是否仍含具体照片引用（需要清理后才可建作/套版）。
    pub needs_cleanup: bool,
    pub in_place: bool,
}

impl EditorService {
    fn layout_archive(&self) -> Result<std::sync::Arc<crate::archive::Archive>, ServiceError> {
        self.archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))
    }

    /// 新建空白排版作品：一笔事务落记录、起始步骤与位置。
    ///
    /// # Errors
    /// 存档未接入、画布尺寸非法或写盘失败时返回稳定错误。
    pub fn layout_create_blank(
        &self,
        canvas_width: u32,
        canvas_height: u32,
        display_name: &str,
    ) -> Result<LayoutOpen, ServiceError> {
        let archive = self.layout_archive()?;
        let asset_id = new_layout_asset_id();
        let document = LayoutDocument::blank(canvas_width, canvas_height);
        archive
            .create_layout_asset(
                &asset_id,
                LayoutAssetKind::Work,
                display_name,
                &document,
                "",
            )
            .map_err(|_| ServiceError::Fault("layout.create"))?;
        Ok(LayoutOpen {
            asset_id,
            display_name: display_name.to_string(),
            revision: 1,
            document,
            view_state: String::new(),
            history: None,
        })
    }

    /// 从已保存的模板新建独立作品：模板里的空框、样式与留用内容原样带入，
    /// 作品此后独立编辑，模板后续改动不影响它。
    ///
    /// # Errors
    /// 模板不存在、存档失败或文档非法时返回稳定错误。
    pub fn layout_create_from_template(
        &self,
        template_id: &str,
        display_name: &str,
    ) -> Result<LayoutOpen, ServiceError> {
        self.create_work_from_template(template_id, None, display_name)
    }

    /// V4-20 · 按已确认模板修订建作：卡片展示的修订在确认前被更新则拒绝，刷新后重新确认。
    ///
    /// # Errors
    /// 模板不存在、类型不符、修订过期、旧模板仍含照片引用或写盘失败时返回稳定错误。
    pub fn layout_create_from_template_checked(
        &self,
        template_id: &str,
        expected_revision: u64,
        display_name: &str,
    ) -> Result<LayoutOpen, ServiceError> {
        self.create_work_from_template(template_id, Some(expected_revision), display_name)
    }

    fn create_work_from_template(
        &self,
        template_id: &str,
        expected_revision: Option<u64>,
        display_name: &str,
    ) -> Result<LayoutOpen, ServiceError> {
        let archive = self.layout_archive()?;
        let template = archive
            .load_layout_asset(template_id)
            .map_err(|_| ServiceError::Fault("layout.template_load"))?
            .ok_or(ServiceError::Fault("layout.template_missing"))?;
        if template.kind != LayoutAssetKind::Template {
            return Err(ServiceError::Fault("layout.not_template"));
        }
        if let Some(expected) = expected_revision
            && template.revision != expected
        {
            return Err(ServiceError::Stale("layout.template_changed"));
        }
        // V4-20：旧模板仍含具体照片引用时先清理，再允许从它建作或套版。
        if lumicraft_core::template_has_photo_refs(&template.document) {
            return Err(ServiceError::Fault("layout.template_needs_cleanup"));
        }
        let asset_id = new_layout_asset_id();
        let document = template.document;
        archive
            .create_layout_asset(
                &asset_id,
                LayoutAssetKind::Work,
                display_name,
                &document,
                "",
            )
            .map_err(|_| ServiceError::Fault("layout.create_from_template"))?;
        Ok(LayoutOpen {
            asset_id,
            display_name: display_name.to_string(),
            revision: 1,
            document,
            view_state: String::new(),
            history: None,
        })
    }

    /// 从随包内置模板新建独立作品：空框版式原样带入，示例素材不进新作。
    ///
    /// # Errors
    /// 模板 ID 未知、存档未接入或写盘失败时返回稳定错误。
    pub fn layout_create_from_builtin(
        &self,
        template_id: &str,
        display_name: &str,
    ) -> Result<LayoutOpen, ServiceError> {
        let document = crate::layout_builtin::builtin_template_document(template_id)
            .ok_or(ServiceError::Fault("layout.builtin_template_missing"))?;
        let archive = self.layout_archive()?;
        let asset_id = new_layout_asset_id();
        archive
            .create_layout_asset(
                &asset_id,
                LayoutAssetKind::Work,
                display_name,
                &document,
                "",
            )
            .map_err(|_| ServiceError::Fault("layout.create_from_builtin"))?;
        Ok(LayoutOpen {
            asset_id,
            display_name: display_name.to_string(),
            revision: 1,
            document,
            view_state: String::new(),
            history: None,
        })
    }

    /// 随包内置模板卡（离线可选；示例小图路径相对正式前端）。
    #[must_use]
    pub fn layout_builtin_cards() -> Vec<crate::layout_builtin::BuiltinTemplateCard> {
        crate::layout_builtin::builtin_template_cards()
    }

    /// 列出作品或模板（不读文档正文）。
    ///
    /// # Errors
    /// 存档查询失败时返回稳定错误。
    pub fn layout_list(
        &self,
        kind: LayoutAssetKind,
    ) -> Result<Vec<LayoutAssetEntry>, ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .list_layout_assets(kind)
            .map_err(|_| ServiceError::Fault("layout.list"))
    }

    /// 打开作品：读回文档、视图状态与可恢复历史；不产生修订。
    ///
    /// # Errors
    /// 作品不存在、文档损坏或存档失败时返回稳定错误。
    pub fn layout_open(&self, asset_id: &str) -> Result<LayoutOpen, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let history = archive
            .load_layout_history(asset_id)
            .map_err(|_| ServiceError::Fault("layout.history"))?;
        Ok(LayoutOpen {
            asset_id: record.asset_id,
            display_name: record.display_name,
            revision: record.revision,
            document: record.document,
            view_state: record.view_state,
            history,
        })
    }

    /// 一步确认：条件写当前修订并追加历史。迟到写按修订拒绝，不覆盖新画面。
    ///
    /// # Errors
    /// 修订过期、文档非法或写盘失败时返回稳定错误；调用方可据此重新读取。
    pub fn layout_commit_step(
        &self,
        asset_id: &str,
        expected_revision: u64,
        display_name: &str,
        document: &LayoutDocument,
        view_state: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                document,
                view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 首建网格：按行列/边距/间距把待放栏分格，未核验项留空框。
    ///
    /// `bindings` 与作品待放栏逐项对应；已核验且能解析确切修订的项给出 `Some`，
    /// 未核验/失联给出 `None` 并在 `reasons` 标明稳定原因。一次确认，整文档校验。
    ///
    /// # Errors
    /// 作品不存在、几何非法、待放栏与绑定不匹配、修订过期或写盘失败时返回稳定错误。
    #[allow(clippy::too_many_arguments)]
    pub fn layout_build_grid(
        &self,
        asset_id: &str,
        expected_revision: u64,
        spec: &lumicraft_core::GridSpec,
        bindings: &[Option<PhotoBinding>],
        reasons: &[String],
        display_name: &str,
    ) -> Result<lumicraft_core::GridBuildReport, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let report = lumicraft_core::build_grid(&mut document, spec, bindings, reasons)
            .map_err(|_| ServiceError::Fault("layout.build_grid"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok(report)
    }

    /// 从档库解析待放栏每条的确切绑定并首建网格（一次确认）。
    ///
    /// 逐条按稳定身份从档库定位来源、取冻结确认文档，未验/失联的项记为
    /// 留空并给出稳定原因；随后走 [`Self::layout_build_grid`] 的分格逻辑。
    ///
    /// # Errors
    /// 作品不存在、几何非法、修订过期或写盘失败时返回稳定错误。
    pub fn layout_build_grid_from_source(
        &self,
        asset_id: &str,
        expected_revision: u64,
        spec: &lumicraft_core::GridSpec,
        display_name: &str,
    ) -> Result<lumicraft_core::GridBuildReport, ServiceError> {
        let (bindings, reasons) = self.resolve_pending_bindings(asset_id)?;
        self.layout_build_grid(
            asset_id,
            expected_revision,
            spec,
            &bindings,
            &reasons,
            display_name,
        )
    }

    /// V4-19 任务4/5 · 待放栏逐条解析诊断（只读，不写盘）。
    ///
    /// 返回与待放栏等长的列表：每项给出可否解析、确切绑定（可解析时）与稳定原因
    /// （失联 `layout.source_missing`、同名错件 `layout.source_replaced`、
    /// 未验 `pending.unverified` 等）。待放栏逐项状态与已放框核验共用此口径。
    ///
    /// # Errors
    /// 作品不存在时返回稳定错误。
    pub fn layout_pending_resolution(
        &self,
        asset_id: &str,
    ) -> Result<Vec<serde_json::Value>, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let pending = record.document.pending.clone();
        let mut rows = Vec::with_capacity(pending.len());
        for photo in &pending {
            if !photo.verified {
                rows.push(serde_json::json!({
                    "itemId": photo.item_id,
                    "contentId": photo.content_id,
                    "resolvable": false,
                    "reason": if photo.unavailable_reason.is_empty() {
                        "pending.unverified".to_string()
                    } else {
                        photo.unavailable_reason.clone()
                    },
                }));
                continue;
            }
            match self.resolve_pending_entry(&archive, photo) {
                Ok(binding) => rows.push(serde_json::json!({
                    "itemId": photo.item_id,
                    "contentId": photo.content_id,
                    "resolvable": true,
                    "reason": "",
                    "binding": {
                        "contentId": binding.content_id,
                        "variantId": binding.variant_id,
                        "revision": binding.revision,
                        "cropWidth": binding.crop_width,
                        "cropHeight": binding.crop_height,
                    },
                })),
                Err(e) => rows.push(serde_json::json!({
                    "itemId": photo.item_id,
                    "contentId": photo.content_id,
                    "resolvable": false,
                    "reason": e.stable_code(),
                })),
            }
        }
        Ok(rows)
    }

    /// V4-19 任务5 · 已放框逐个核验（只读）：可否解析、来源路径与稳定失联原因。
    ///
    /// 与整幅预检共用同一解析口径（版本身份优先，摘要唯一路径回退）；字节核验
    /// 失败区分失联与同名错件。待放栏诊断见 [`Self::layout_pending_resolution`]。
    ///
    /// # Errors
    /// 作品不存在时返回稳定错误。
    pub fn layout_frame_resolution(
        &self,
        asset_id: &str,
    ) -> Result<Vec<serde_json::Value>, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut rows = Vec::new();
        collect_frame_bindings(&record.document.root, &mut rows);
        for row in &mut rows {
            let binding = row["binding"].as_object().cloned().unwrap_or_default();
            let probe = PhotoBinding {
                content_id: binding
                    .get("contentId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                variant_id: binding
                    .get("variantId")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                revision: binding
                    .get("revision")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0),
                crop_width: u32::try_from(
                    binding
                        .get("cropWidth")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(1),
                )
                .unwrap_or(1),
                crop_height: u32::try_from(
                    binding
                        .get("cropHeight")
                        .and_then(serde_json::Value::as_u64)
                        .unwrap_or(1),
                )
                .unwrap_or(1),
                input_interpretation: binding
                    .get("inputInterpretation")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                imaging_deps: binding
                    .get("imagingDeps")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            };
            match verify_frame_binding(self, &archive, &probe) {
                Ok(source) => {
                    row["resolvable"] = serde_json::Value::Bool(true);
                    row["source"] =
                        serde_json::Value::String(source.canonical_path.display().to_string());
                }
                Err(e) => {
                    row["resolvable"] = serde_json::Value::Bool(false);
                    row["reason"] = serde_json::Value::String(e.stable_code());
                }
            }
        }
        Ok(rows)
    }

    /// V4-19 任务5 · 核验重连：把同一内容身份的来源迁到候选路径（修法不变）。
    ///
    /// 候选字节先按绑定内容身份核验；通过后把档案里旧路径的来源行迁到新路径。
    /// 待放条目（`node_id` 为 `None` 时按 `pending_index`）与已放框（`node_id`）
    /// 共用本入口。文档无变化，不产生修订。
    ///
    /// # Errors
    /// 作品不存在、目标条目/框不存在、候选缺失或字节身份不符、档案拒绝迁移时
    /// 返回稳定错误。
    pub fn layout_relink_source(
        &self,
        asset_id: &str,
        pending_index: Option<usize>,
        node_id: Option<u64>,
        candidate_path: &std::path::Path,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        // 目标内容身份与旧档案路径：待放条目或已放框绑定。
        let (content_id, variant_id) = if let Some(index) = pending_index {
            let photo = record
                .document
                .pending
                .get(index)
                .ok_or(ServiceError::Fault("layout.pending_index"))?;
            (photo.content_id.clone(), photo.variant_id.clone())
        } else {
            let node_id = node_id.ok_or(ServiceError::Fault("layout.relink_target"))?;
            find_node_ref(&record.document.root, node_id)
                .and_then(|n| match &n.kind {
                    LayoutNodeKind::Frame {
                        binding: Some(b), ..
                    } => Some((b.content_id.clone(), b.variant_id.clone())),
                    _ => None,
                })
                .ok_or(ServiceError::Fault("layout.relink_target"))?
        };
        // 旧路径来自档案记录（文件可以已不在）；候选字节按内容身份核验。
        let old_source = resolve_source_for_binding(
            &archive,
            &PhotoBinding {
                content_id: content_id.clone(),
                variant_id,
                revision: 0,
                crop_width: 1,
                crop_height: 1,
                input_interpretation: String::new(),
                imaging_deps: String::new(),
            },
        )?;
        let candidate = verify_relink_candidate(self, candidate_path, &content_id)?;
        archive
            .rebind_source_path(&old_source, &candidate)
            .map_err(|_| ServiceError::Fault("layout.relink_rejected"))?;
        Ok(record.revision)
    }

    /// V4-19 任务5 · 显式换片：把待放条目改绑另一张已确认照片（一步确认）。
    ///
    /// 只有这个显式动作能另绑内容；其余解析路径都保持带入时的条目身份。
    /// `binding` 来自当前修图会话的冻结绑定（`prod_layout_freeze_current`）。
    ///
    /// # Errors
    /// 作品不存在、待放栏越界、绑定非法或修订过期时返回稳定错误。
    pub fn layout_replace_pending(
        &self,
        asset_id: &str,
        expected_revision: u64,
        pending_index: usize,
        binding: &PhotoBinding,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let photo = document
            .pending
            .get_mut(pending_index)
            .ok_or(ServiceError::Fault("layout.pending_index"))?;
        photo.content_id.clone_from(&binding.content_id);
        photo.variant_id.clone_from(&binding.variant_id);
        photo.revision = binding.revision;
        photo.source_revision = binding.revision;
        photo.verified = true;
        photo.unavailable_reason = String::new();
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.pending_invalid"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-19 任务6 · 「放入照片」自动落位（一次确认）：优先填指定空框，
    /// 其次对象顺序第一个空框，无空框时错开新建框。指定的框已有内容时返回
    /// `layout.frame_occupied`，由界面走预览换片（[`Self::layout_replace_frame_from_pending`]）。
    ///
    /// `pending_index` 缺省取第一条可解析的待放项；单项失联不阻塞（返回该项的
    /// 稳定原因供界面提示，其余项可继续）。
    ///
    /// # Errors
    /// 作品不存在、无可用待放项、指定的框已占用、来源失联或修订过期时返回稳定错误。
    pub fn layout_place_auto(
        &self,
        asset_id: &str,
        expected_revision: u64,
        pending_index: Option<usize>,
        preferred: Option<u64>,
        display_name: &str,
    ) -> Result<lumicraft_core::PlaceAutoReport, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let index = if let Some(index) = pending_index {
            index
        } else {
            let pending = record.document.pending.clone();
            let mut chosen = None;
            for (index, photo) in pending.iter().enumerate() {
                if photo.verified && self.resolve_pending_entry(&archive, photo).is_ok() {
                    chosen = Some(index);
                    break;
                }
            }
            chosen.ok_or(ServiceError::Fault("layout.pending_unresolvable"))?
        };
        let photo = record
            .document
            .pending
            .get(index)
            .ok_or(ServiceError::Fault("layout.pending_index"))?
            .clone();
        if !photo.verified {
            return Err(ServiceError::Fault("pending.unverified"));
        }
        let binding = self.resolve_pending_entry(&archive, &photo)?;
        let mut document = record.document;
        let report = lumicraft_core::place_pending_auto(&mut document, index, preferred, binding)
            .map_err(|e| match e {
            lumicraft_core::LayoutDocumentError::FrameOccupied => {
                ServiceError::Fault("layout.frame_occupied")
            }
            _ => ServiceError::Fault("layout.place_auto"),
        })?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok(report)
    }

    /// V4-19 任务6 · 指定框预览换片（一步确认）：把待放栏条目放入指定框，
    /// 保留外框变换、边框样式与布局蒙版，只换内容绑定。空框直接放入。
    ///
    /// # Errors
    /// 作品不存在、待放栏越界、节点不存在、来源失联或修订过期时返回稳定错误。
    pub fn layout_replace_frame_from_pending(
        &self,
        asset_id: &str,
        expected_revision: u64,
        pending_index: usize,
        node_id: u64,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let photo = record
            .document
            .pending
            .get(pending_index)
            .ok_or(ServiceError::Fault("layout.pending_index"))?
            .clone();
        if !photo.verified {
            return Err(ServiceError::Fault("pending.unverified"));
        }
        let binding = self.resolve_pending_entry(&archive, &photo)?;
        let mut document = record.document;
        lumicraft_core::replace_frame_from_pending(&mut document, pending_index, node_id, binding)
            .map_err(|_| ServiceError::Fault("layout.replace_pending"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-19 任务9 · 编辑文字节点（内容/样式/位置），一次确认。
    ///
    /// # Errors
    /// 作品不存在、节点非文字、文档非法或修订过期时返回稳定错误。
    pub fn layout_edit_text(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        edit: &lumicraft_core::TextEdit,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::edit_text_node(&mut document, node_id, edit)
            .map_err(|_| ServiceError::Fault("layout.text_edit"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-19 任务9 · 编辑形状节点（种类/填充/描边/位置/显隐），一次确认。
    ///
    /// # Errors
    /// 作品不存在、节点非形状、文档非法或修订过期时返回稳定错误。
    pub fn layout_edit_shape(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        edit: &lumicraft_core::ShapeEdit,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::edit_shape_node(&mut document, node_id, edit)
            .map_err(|_| ServiceError::Fault("layout.shape_edit"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-19 任务9 · 加入基础装饰形状（矩形/椭圆/线条），一次确认。
    ///
    /// # Errors
    /// 作品不存在、形状内容非法或修订过期时返回稳定错误。
    #[allow(
        clippy::too_many_arguments,
        reason = "形状外观参数一次性下发，拆结构体反而让命令层多一次转写"
    )]
    pub fn layout_add_shape(
        &self,
        asset_id: &str,
        expected_revision: u64,
        kind: lumicraft_core::ShapeKind,
        transform: lumicraft_core::FrameTransform,
        fill: Option<lumicraft_core::LinearRgb>,
        stroke: Option<lumicraft_core::LinearRgb>,
        stroke_permille: u16,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let node_id = lumicraft_core::add_shape(
            &mut document,
            kind,
            transform,
            fill,
            stroke,
            stroke_permille,
            "",
        )
        .map_err(|_| ServiceError::Fault("layout.shape_add"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok((revision, node_id))
    }

    /// V4-20 任务1 · 从指定来源框加入拍摄信息题签（默认字段与文字默认样式），一次确认。
    ///
    /// # Errors
    /// 作品不存在、来源不是画框、文档非法或修订过期时返回稳定错误。
    pub fn layout_add_caption(
        &self,
        asset_id: &str,
        expected_revision: u64,
        source_frame_id: u64,
        transform: lumicraft_core::FrameTransform,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let node_id = lumicraft_core::add_caption(&mut document, source_frame_id, transform, "")
            .map_err(|_| ServiceError::Fault("layout.caption_add"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok((revision, node_id))
    }

    /// V4-20 任务1 · 编辑题签节点（来源框/字段/样式/缺失策略/位置），一次确认。
    ///
    /// # Errors
    /// 作品不存在、节点非题签、文档非法或修订过期时返回稳定错误。
    pub fn layout_edit_caption(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        edit: &lumicraft_core::CaptionEdit,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::edit_caption_node(&mut document, node_id, edit)
            .map_err(|_| ServiceError::Fault("layout.caption_edit"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 逐条把作品待放栏解析为确切绑定：已验且能取到确认文档的给出 `Some`，
    /// 未验/失联/无确认文档的给出 `None` 与稳定原因。返回与待放栏等长的两列。
    fn resolve_pending_bindings(
        &self,
        asset_id: &str,
    ) -> Result<(Vec<Option<PhotoBinding>>, Vec<String>), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let pending = record.document.pending.clone();
        let mut bindings = Vec::with_capacity(pending.len());
        let mut reasons = Vec::with_capacity(pending.len());
        for photo in &pending {
            if !photo.verified {
                bindings.push(None);
                reasons.push(if photo.unavailable_reason.is_empty() {
                    "pending.unverified".to_string()
                } else {
                    photo.unavailable_reason.clone()
                });
                continue;
            }
            match self.resolve_pending_entry(&archive, photo) {
                Ok(binding) => {
                    bindings.push(Some(binding));
                    reasons.push(String::new());
                }
                Err(e) => {
                    bindings.push(None);
                    reasons.push(e.stable_code());
                }
            }
        }
        Ok((bindings, reasons))
    }

    /// V4-19 任务4 · 按待放项稳定身份从档库解析来源与确切修法（单放与网格共用）。
    ///
    /// 口径（设计 §2、审阅修正 1）：
    /// - 版本身份（`variant_id` + 内容摘要）优先定位来源文件——两处同字节文件
    ///   仍各自定位；无版本身份的旧条目回退按摘要唯一路径。
    /// - 来源路径后核验实际字节：失联与同名错件分别给出稳定原因。
    /// - 修法按带入时冻结的 `source_revision` 精确取回（共享确认文档或持久历史）；
    ///   0 表示旧档未记录或原片基线，回退当前确认或基线解释。
    /// - 结果连同确认文档一并持久保存，后续重开与来源改版都可重查。
    pub(crate) fn resolve_pending_entry(
        &self,
        archive: &std::sync::Arc<Archive>,
        photo: &PendingPhoto,
    ) -> Result<PhotoBinding, ServiceError> {
        // V4-19 走查修正：解析走多候选口径（活动工作区 → 档库版本身份 → 摘要唯一
        // 回退），逐候选字节核验、首个通过者胜出；失败诊断与已放框核验共用。
        let source = self.resolve_source_multi(&photo.content_id, &photo.variant_id)?;
        let prepared = self.prepare_source_expected(&source.canonical_path, Some(&source))?;
        let extent = prepared.info.effective_size;
        let kind = prepared.info.source_kind;
        // 修法修订：V4-09 起的条目按带入时冻结的确切修订；旧档未记录（0）按存档
        // 当前确认解释，无编辑行时为原片基线（修订保持 0，重开仍可按 0 取回基线）。
        let revision = if photo.source_revision > 0 {
            photo.source_revision
        } else {
            archive
                .stored_revision(&source)
                .map_err(|_| ServiceError::Fault("layout.revision"))?
                .unwrap_or(0)
        };
        let probe = PhotoBinding {
            content_id: photo.content_id.clone(),
            variant_id: photo.variant_id.clone(),
            revision,
            crop_width: 1,
            crop_height: 1,
            input_interpretation: String::new(),
            imaging_deps: String::new(),
        };
        let document = match load_frozen_binding_document(archive, &source, &probe, kind, extent) {
            Ok(document) => document,
            Err(_) if photo.source_revision == 0 || revision == 0 => {
                // 原片基线：原片最初没有编辑档，按确认的原片解释冻结（HDR 源带初始分支）。
                baseline_document_for(&prepared)
            }
            Err(_) => return Err(ServiceError::Fault("layout.no_confirmed_document")),
        };
        document
            .validate(extent, kind)
            .map_err(|_| ServiceError::Fault("layout.confirmed_invalid"))?;
        let (crop_width, crop_height) = effective_crop_size(&document, extent);
        let binding = PhotoBinding {
            content_id: photo.content_id.clone(),
            variant_id: photo.variant_id.clone(),
            revision,
            crop_width,
            crop_height,
            input_interpretation: format!("{}:{}", extent.0, extent.1),
            imaging_deps: lumicraft_core::plan::digest(&document.canonical_parts()),
        };
        // 持久保存共享确认文档：重开与来源改版后仍可按冻结修订取回。
        let _ = archive.store_layout_confirmed_document(
            &binding.content_id,
            &binding.variant_id,
            binding.revision,
            &document,
        );
        Ok(binding)
    }

    /// 重排选中画框：按中心纵坐标、横坐标、稳定层序依次落到给定槽位。
    ///
    /// # Errors
    /// 作品不存在、目标非画框/锁定、槽位不匹配、修订过期或写盘失败时返回稳定错误。
    pub fn layout_rearrange_frames(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_ids: &[u64],
        slot_transforms: &[lumicraft_core::FrameTransform],
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::rearrange_frames(&mut document, node_ids, slot_transforms)
            .map_err(|_| ServiceError::Fault("layout.rearrange"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 从空框恢复原绑定：按待放项稳定身份匹配，填回并消费待放项。
    ///
    /// # Errors
    /// 作品不存在、待放项未找到、框已占用、修订过期或写盘失败时返回稳定错误。
    pub fn layout_restore_empty_frame(
        &self,
        asset_id: &str,
        expected_revision: u64,
        frame_id: u64,
        pending_identity: &str,
        binding: PhotoBinding,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::restore_empty_frame(&mut document, frame_id, pending_identity, binding)
            .map_err(|_| ServiceError::Fault("layout.restore_frame"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-20 任务8 · 列出来源框可用的蒙版候选（只读，不写盘）。
    ///
    /// 按选中画框绑定的**确切照片修法**计算：已确认主体覆盖按同一内容身份、显影键
    /// 与源网格筛选；另列出该修法确认文档里的离线手绘蒙版。候选带覆盖预览、
    /// 裁后坐标包围盒与跟随来源框的初始位置，并附作品修订与绑定摘要供丢弃过期候选。
    ///
    /// # Errors
    /// 作品或画框不存在、画框未绑定、绑定与确认文档网格不一致或存档读取失败时返回稳定错误。
    pub fn layout_foreground_candidates(
        &self,
        asset_id: &str,
        frame_id: u64,
    ) -> Result<crate::layout_foreground::ForegroundCandidateList, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let frame = find_layout_node(&record.document.root, frame_id)
            .ok_or(ServiceError::Fault("layout.frame_not_found"))?;
        let lumicraft_core::LayoutNodeKind::Frame {
            framing,
            border,
            binding: Some(binding),
            ..
        } = &frame.kind
        else {
            return Err(ServiceError::Fault("layout.frame_unbound"));
        };
        crate::layout_foreground::candidate_list(
            self,
            &archive,
            asset_id,
            record.revision,
            frame_id,
            binding,
            &frame.transform,
            *framing,
            border.inner_pad_permille,
        )
    }

    /// V4-20 任务8 · 从来源框采用已核验蒙版生成跨格前景（一次确认）。
    ///
    /// 接纳时核对作品修订、源框仍绑定同一照片修法、覆盖引用对应当前修法下可解释的
    /// 候选（已确认主体覆盖或离线手绘蒙版）及网格；过期或不可解释的引用一律拒绝，
    /// 不留下半成品修订。
    ///
    /// # Errors
    /// 作品不存在、修订过期、源框非画框或绑定已变、覆盖无法核验、文档非法或写盘失败时返回稳定错误。
    #[allow(clippy::too_many_arguments)]
    pub fn layout_adopt_foreground(
        &self,
        asset_id: &str,
        expected_revision: u64,
        source_frame_id: u64,
        binding: PhotoBinding,
        mask: lumicraft_core::LayoutMaskRef,
        shadow: Option<lumicraft_core::LayoutShadow>,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        if record.revision != expected_revision {
            return Err(ServiceError::Stale("layout.stale_revision"));
        }
        let frame_binding = {
            let frame = find_layout_node(&record.document.root, source_frame_id)
                .ok_or(ServiceError::Fault("layout.frame_not_found"))?;
            let lumicraft_core::LayoutNodeKind::Frame {
                binding: Some(actual),
                ..
            } = &frame.kind
            else {
                return Err(ServiceError::Fault("layout.frame_unbound"));
            };
            actual.clone()
        };
        if frame_binding != binding {
            return Err(ServiceError::Fault("layout.frame_binding_changed"));
        }
        if !mask.is_filled() || !mask.enabled {
            return Err(ServiceError::Fault("layout.mask_unverified"));
        }
        crate::layout_foreground::verify_adoption(self, &archive, &binding, &mask)?;
        let mut document = record.document;
        let node_id = lumicraft_core::adopt_foreground(
            &mut document,
            source_frame_id,
            binding,
            mask,
            shadow,
            display_name,
        )
        .map_err(|_| ServiceError::Fault("layout.adopt_foreground"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok((revision, node_id))
    }

    /// V4-20 任务9 · 编辑跨格前景（独立变换、投影、显隐与锁定），一次确认。
    ///
    /// # Errors
    /// 作品不存在、节点非前景、参数越界、投影同时给出与清除、修订过期或写盘失败时返回稳定错误。
    pub fn layout_edit_foreground_node(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        edit: &lumicraft_core::ForegroundEdit,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::edit_foreground_node(&mut document, node_id, edit)
            .map_err(|_| ServiceError::Fault("layout.edit_foreground"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-20 任务10 · 可见跨格前景的覆盖叠加预览：按采用时的取景换算到可见内框，
    /// 供画布切片检查看主体覆盖与切线交叠（隐藏前景不参与）。
    ///
    /// # Errors
    /// 作品不存在、前景覆盖失联或无法核验、存档读取失败时返回稳定错误。
    pub fn layout_foreground_overlays(
        &self,
        asset_id: &str,
    ) -> Result<Vec<crate::layout_export_flow::ForegroundCoverageOverlay>, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        crate::layout_foreground::overlays(self, &archive, &record.document)
    }

    /// V4-20 任务8 · 逐个核验作品里的跨格前景：覆盖对象与映射是否仍可解释。
    ///
    /// 旧引用无法核验来源修订或映射时给出对应层与稳定原因，供界面提示重新选择覆盖。
    ///
    /// # Errors
    /// 作品不存在或存档读取失败时返回稳定错误；失联项体现在返回行里。
    pub fn layout_foreground_diagnostics(
        &self,
        asset_id: &str,
    ) -> Result<Vec<crate::layout_foreground::ForegroundDiagnostic>, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        Ok(crate::layout_foreground::diagnostics(
            self,
            &archive,
            &record.document,
        ))
    }

    /// 独立编辑前景的外框变换（移动/缩放/旋转/翻转），一次确认。
    ///
    /// # Errors
    /// 作品不存在、节点非前景、变换越界、修订过期或写盘失败时返回稳定错误。
    pub fn layout_edit_foreground(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        edit: &lumicraft_core::FrameTransformEdit,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::edit_foreground_transform(&mut document, node_id, edit)
            .map_err(|_| ServiceError::Fault("layout.edit_foreground"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 写入切片设置（一步确认）：行列、等分切线与留隙，默认行优先顺序。
    ///
    /// # Errors
    /// 作品不存在、切片几何非法、修订过期或写盘失败时返回稳定错误。
    pub fn layout_set_slices(
        &self,
        asset_id: &str,
        expected_revision: u64,
        rows: u32,
        columns: u32,
        gutter: u32,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let mut settings = lumicraft_core::SliceSettings::grid(rows, columns);
        settings.v_gutters.fill(gutter);
        settings.h_gutters.fill(gutter);
        document.slices = Some(settings);
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.slices_invalid"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-20 任务10 · 应用完整切片设置（切线、裁切、留隙与行列），一步确认。
    ///
    /// 调整既有边界时保留已保存的出片顺序（按网格位置找回同一片）；改变行列数须显式
    /// `renumber=true` 确认按行重新编号，否则拒绝且不改作品。
    ///
    /// # Errors
    /// 作品不存在、改行列未确认重编号、切片设置非法、修订过期或写盘失败时返回稳定错误。
    pub fn layout_set_slice_settings(
        &self,
        asset_id: &str,
        expected_revision: u64,
        mut settings: lumicraft_core::SliceSettings,
        renumber: bool,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        if let Some(current) = document.slices.as_ref() {
            if current.rows != settings.rows || current.columns != settings.columns {
                if !renumber {
                    return Err(ServiceError::Fault("layout.slice_renumber_required"));
                }
                let cells = settings
                    .cell_count()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or(ServiceError::Fault("layout.slices_invalid"))?;
                settings.order = (0..cells).collect();
            } else {
                // 调整既有边界保序：网格位置未变，沿用已保存的手动出片顺序。
                settings.order.clone_from(&current.order);
            }
        }
        document.slices = Some(settings);
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.slices_invalid"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-20 任务10 · 切片预检（只读）：可行返回完整计划；几何冲突返回受影响格/切线位置。
    ///
    /// # Errors
    /// 作品不存在、无切片设置或目标非法时返回稳定错误。
    pub fn layout_slice_preflight(
        &self,
        asset_id: &str,
        long_edge: u32,
        base_name: &str,
    ) -> Result<crate::layout_slice_plan::SlicePreflight, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        crate::layout_slice_plan::build_slice_preflight(&record.document, long_edge, base_name)
            .map_err(|e| ServiceError::Fault(e.stable_code()))
    }

    /// 调整切片出片顺序（一步确认）：`order` 必须是位置索引的一个排列。
    ///
    /// 只改出片顺序，不动几何；重开与续跑沿用保存的顺序。
    ///
    /// # Errors
    /// 作品不存在、无切片设置、顺序非法、修订过期或写盘失败时返回稳定错误。
    pub fn layout_set_slice_order(
        &self,
        asset_id: &str,
        expected_revision: u64,
        order: &[u32],
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let settings = document
            .slices
            .as_mut()
            .ok_or(ServiceError::Fault("layout.no_slices"))?;
        settings.order = order.to_vec();
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.slice_order"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 生成作品的切片出片计划（只读预检，不写盘）。
    ///
    /// # Errors
    /// 作品不存在、无切片设置或几何冲突时返回稳定错误。
    pub fn layout_slice_plan(
        &self,
        asset_id: &str,
        long_edge: u32,
        base_name: &str,
    ) -> Result<crate::layout_slice_plan::SlicePlan, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        crate::layout_slice_plan::build_slice_plan(&record.document, long_edge, base_name)
            .map_err(|e| ServiceError::Fault(e.stable_code()))
    }

    /// 接纳一张排版工作票：冻结场景、校验共享对象已落盘、持久化。
    ///
    /// # Errors
    /// 对象未核验、票非法或写盘失败时返回稳定错误。
    pub fn layout_accept_ticket(
        &self,
        ticket: &crate::layout_ticket::LayoutTicket,
        available: &[String],
    ) -> Result<(), ServiceError> {
        let archive = self.layout_archive()?;
        crate::layout_ticket_flow::accept_layout_ticket(&archive, ticket, available)
    }

    /// 载入一张排版工作票。
    ///
    /// # Errors
    /// 票不存在或写盘损坏时返回稳定错误。
    pub fn layout_load_ticket(
        &self,
        batch_id: &str,
    ) -> Result<crate::layout_ticket::LayoutTicket, ServiceError> {
        let archive = self.layout_archive()?;
        crate::layout_ticket_flow::load_layout_ticket(&archive, batch_id)
    }

    /// 列出未结算的排版工作票（重开续跑入口）。
    ///
    /// # Errors
    /// 存档查询失败时返回稳定错误。
    pub fn layout_unfinished_tickets(
        &self,
    ) -> Result<Vec<crate::layout_ticket::LayoutTicket>, ServiceError> {
        let archive = self.layout_archive()?;
        crate::layout_ticket_flow::unfinished_tickets(&archive)
    }

    /// 推进工作票一行（start/publish/fail/cancel/resume 由 action 指定）。
    ///
    /// # Errors
    /// 票不存在、状态非法或写盘失败时返回稳定错误。
    pub fn layout_advance_ticket(
        &self,
        batch_id: &str,
        action: &str,
        row_id: Option<&str>,
        bytes: u64,
        reason: &str,
    ) -> Result<crate::layout_ticket::LayoutTicket, ServiceError> {
        use crate::layout_ticket_flow as flow;
        let archive = self.layout_archive()?;
        match action {
            "start" => flow::start_row(&archive, batch_id, row_id.unwrap_or(""), None),
            "publish" => flow::finish_row(&archive, batch_id, row_id.unwrap_or(""), bytes, None),
            "fail" => flow::mark_row_failed(&archive, batch_id, row_id.unwrap_or(""), reason, None),
            "cancel" => match row_id {
                Some(id) => flow::cancel_one_row(&archive, batch_id, id),
                None => flow::cancel_all(&archive, batch_id),
            },
            "stop" => flow::stop_resumable_ticket(&archive, batch_id),
            "resume" => flow::resume_ticket(&archive, batch_id),
            _ => Err(ServiceError::Fault("layout_ticket.action")),
        }
    }

    /// 撤销或重做一步：在持久历史栈间移动当前步，返回恢复后的完整作品快照。
    ///
    /// 栈空时返回 `None`（调用方据此禁用按钮）；修订过期按迟到写拒绝。
    ///
    /// # Errors
    /// 作品不存在、修订过期、历史损坏或写盘失败时返回稳定错误。
    pub fn layout_navigate_history(
        &self,
        asset_id: &str,
        expected_revision: u64,
        direction: LayoutNavigate,
    ) -> Result<Option<LayoutOpen>, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let step = archive
            .navigate_layout_history(asset_id, expected_revision, direction)
            .map_err(layout_archive_error)?;
        let Some(step) = step else {
            return Ok(None);
        };
        let history = archive
            .load_layout_history(asset_id)
            .map_err(|_| ServiceError::Fault("layout.history"))?;
        Ok(Some(LayoutOpen {
            asset_id: record.asset_id,
            display_name: record.display_name,
            revision: step.revision,
            document: step.document,
            view_state: record.view_state,
            history,
        }))
    }

    /// 只更新视图状态（选择、视口），不产生修订与历史。
    ///
    /// # Errors
    /// 存档写盘失败时返回稳定错误。
    pub fn layout_touch_view(&self, asset_id: &str, view_state: &str) -> Result<(), ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .touch_layout_view_state(asset_id, view_state)
            .map_err(|_| ServiceError::Fault("layout.touch_view"))
    }

    /// 删除作品或模板；已发布的库外对象由上层保留，不在此清理。
    ///
    /// # Errors
    /// 存档写盘失败时返回稳定错误。
    pub fn layout_delete(&self, asset_id: &str) -> Result<(), ServiceError> {
        let archive = self.layout_archive()?;
        archive
            .delete_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.delete"))
    }

    /// V4-20 · 核对模板保存/预览的来源作品与目标模板修订（变化即拒，保留原模板与选择）。
    fn check_template_targets(
        archive: &Archive,
        work_id: &str,
        expected_work_revision: u64,
        template_id: &str,
        expected_template_revision: u64,
    ) -> Result<
        (
            crate::archive::LayoutAssetRecord,
            Option<crate::archive::LayoutAssetRecord>,
        ),
        ServiceError,
    > {
        let work = archive
            .load_layout_asset(work_id)
            .map_err(|_| ServiceError::Fault("layout.work_load"))?
            .ok_or(ServiceError::Fault("layout.work_missing"))?;
        if work.kind != LayoutAssetKind::Work {
            return Err(ServiceError::Fault("layout.not_work"));
        }
        if work.revision != expected_work_revision {
            return Err(ServiceError::Stale("layout.template_work_changed"));
        }
        let template = if template_id.is_empty() {
            if expected_template_revision != 0 {
                return Err(ServiceError::Stale("layout.template_changed"));
            }
            None
        } else {
            let existing = archive
                .load_layout_asset(template_id)
                .map_err(|_| ServiceError::Fault("layout.template_load"))?
                .ok_or(ServiceError::Fault("layout.template_missing"))?;
            if existing.kind != LayoutAssetKind::Template {
                return Err(ServiceError::Fault("layout.not_template"));
            }
            if existing.revision != expected_template_revision {
                return Err(ServiceError::Stale("layout.template_changed"));
            }
            Some(existing)
        };
        Ok((work, template))
    }

    /// 同一服务端派生入口：派生并校验（预览与确认共用）。
    fn derive_checked_template(
        source: &LayoutDocument,
        options: &lumicraft_core::TemplateSaveOptions,
    ) -> Result<lumicraft_core::TemplateDerivation, ServiceError> {
        let derivation = lumicraft_core::derive_template(source, options);
        derivation
            .document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.template_invalid"))?;
        Ok(derivation)
    }

    /// 另存个人模板（新增或按期望修订更新）：预览与确认共用同一派生入口。
    ///
    /// 更新以目标模板的期望修订追加一步，名称可重命名；来源作品或目标模板在保存前
    /// 变化时按修订拒绝，刷新清单后重新确认；写入失败保留上一份模板。
    ///
    /// # Errors
    /// 作品/模板不存在、类型不符、修订过期、派生非法或写盘失败时返回稳定错误。
    pub fn layout_save_as_template(
        &self,
        work_id: &str,
        expected_work_revision: u64,
        template_id: &str,
        expected_template_revision: u64,
        display_name: &str,
        options: &lumicraft_core::TemplateSaveOptions,
    ) -> Result<(String, lumicraft_core::TemplateDerivation), ServiceError> {
        let archive = self.layout_archive()?;
        let (work, template) = Self::check_template_targets(
            &archive,
            work_id,
            expected_work_revision,
            template_id,
            expected_template_revision,
        )?;
        let derivation = Self::derive_checked_template(&work.document, options)?;
        let id = if template_id.is_empty() {
            new_layout_asset_id()
        } else {
            template_id.to_string()
        };
        if let Some(existing) = template {
            let name = if display_name.trim().is_empty() {
                existing.display_name.as_str()
            } else {
                display_name
            };
            archive
                .commit_layout_step(
                    &id,
                    existing.revision,
                    name,
                    &derivation.document,
                    &existing.view_state,
                )
                .map_err(layout_archive_error)?;
        } else {
            archive
                .create_layout_asset(
                    &id,
                    LayoutAssetKind::Template,
                    display_name,
                    &derivation.document,
                    "",
                )
                .map_err(|_| ServiceError::Fault("layout.template_create"))?;
        }
        Ok((id, derivation))
    }

    /// 预览另存模板的清理结果：与确认共用同一派生入口，不写盘。
    ///
    /// 核对来源作品修订、目标模板修订与是否更新；变化时返回过期错误请界面刷新清单。
    ///
    /// # Errors
    /// 作品/模板不存在、类型不符、修订过期或派生文档非法时返回稳定错误。
    pub fn layout_preview_template(
        &self,
        work_id: &str,
        expected_work_revision: u64,
        template_id: &str,
        expected_template_revision: u64,
        options: &lumicraft_core::TemplateSaveOptions,
    ) -> Result<TemplatePreview, ServiceError> {
        let archive = self.layout_archive()?;
        let (work, template) = Self::check_template_targets(
            &archive,
            work_id,
            expected_work_revision,
            template_id,
            expected_template_revision,
        )?;
        let derivation = Self::derive_checked_template(&work.document, options)?;
        Ok(TemplatePreview {
            derivation,
            work_revision: work.revision,
            template_id: template_id.to_string(),
            template_revision: template.as_ref().map_or(0, |item| item.revision),
        })
    }

    /// 读取模板并核对期望修订（旧模板清理入口）。
    fn load_template_checked(
        archive: &Archive,
        template_id: &str,
        expected_revision: u64,
    ) -> Result<crate::archive::LayoutAssetRecord, ServiceError> {
        let template = archive
            .load_layout_asset(template_id)
            .map_err(|_| ServiceError::Fault("layout.template_load"))?
            .ok_or(ServiceError::Fault("layout.template_missing"))?;
        if template.kind != LayoutAssetKind::Template {
            return Err(ServiceError::Fault("layout.not_template"));
        }
        if template.revision != expected_revision {
            return Err(ServiceError::Stale("layout.template_changed"));
        }
        Ok(template)
    }

    /// V4-20 · 预览旧模板的清理结果：仍含照片引用时给出清理后的可复用文档与清单。
    ///
    /// # Errors
    /// 模板不存在、类型不符、修订过期或派生文档非法时返回稳定错误。
    pub fn layout_preview_template_cleanup(
        &self,
        template_id: &str,
        expected_revision: u64,
    ) -> Result<TemplateCleanupPreview, ServiceError> {
        let archive = self.layout_archive()?;
        let template = Self::load_template_checked(&archive, template_id, expected_revision)?;
        let options = lumicraft_core::cleanup_template_options(&template.document);
        let derivation = Self::derive_checked_template(&template.document, &options)?;
        Ok(TemplateCleanupPreview {
            in_place: false,
            needs_cleanup: lumicraft_core::template_has_photo_refs(&template.document),
            derivation,
            template_id: template_id.to_string(),
            template_revision: template.revision,
        })
    }

    /// V4-20 · 把含照片引用的旧模板清理为可复用修订（期望修订追加一步）。
    ///
    /// # Errors
    /// 模板不存在、类型不符、修订过期、派生非法或写盘失败时返回稳定错误。
    pub fn layout_clean_template(
        &self,
        template_id: &str,
        expected_revision: u64,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let template = Self::load_template_checked(&archive, template_id, expected_revision)?;
        let options = lumicraft_core::cleanup_template_options(&template.document);
        let derivation = Self::derive_checked_template(&template.document, &options)?;
        let name = if display_name.trim().is_empty() {
            template.display_name.as_str()
        } else {
            display_name
        };
        archive
            .commit_layout_step(
                template_id,
                template.revision,
                name,
                &derivation.document,
                &template.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-20 · 模板重命名：以期望修订追加，身份不变（同名模板仍按 ID 区分）。
    ///
    /// # Errors
    /// 模板不存在、类型不符、修订过期、名称为空或写盘失败时返回稳定错误。
    pub fn layout_rename_template(
        &self,
        template_id: &str,
        expected_revision: u64,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        if display_name.trim().is_empty() {
            return Err(ServiceError::Fault("layout.template_name"));
        }
        let archive = self.layout_archive()?;
        let template = Self::load_template_checked(&archive, template_id, expected_revision)?;
        archive
            .commit_layout_step(
                template_id,
                template.revision,
                display_name,
                &template.document,
                &template.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-20 · 编辑本机标识节点（位置/尺寸/旋转/翻转/显隐/锁定），一次确认。
    ///
    /// # Errors
    /// 作品不存在、节点非标识、文档非法或修订过期时返回稳定错误。
    pub fn layout_edit_badge(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        edit: &lumicraft_core::BadgeEdit,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::edit_badge_node(&mut document, node_id, edit)
            .map_err(|_| ServiceError::Fault("layout.badge_edit"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-20 · 导入本机标识为受管素材并加入作品（一次确认）。
    ///
    /// 复用合成素材的受管导入与核验；节点保存受管素材引用、布局变换与层序。
    ///
    /// # Errors
    /// 作品不存在、源文件不可读/解码失败/超预算、文档非法、修订过期或写盘失败时返回稳定错误。
    #[allow(clippy::too_many_arguments)]
    pub fn layout_import_badge(
        &self,
        asset_id: &str,
        expected_revision: u64,
        source: &std::path::Path,
        transform: FrameTransform,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let root = self
            .snapshot_data_root(&archive)
            .ok_or(ServiceError::Fault("layout.badge_root"))?;
        let provider = crate::composition_asset::LocalFileCompositionProvider::new(
            &root,
            self.budget().clone(),
        );
        let imported = provider
            .import_asset(
                source,
                if display_name.trim().is_empty() {
                    "本机标识"
                } else {
                    display_name
                },
            )
            .map_err(|_| ServiceError::Fault("layout.badge_import"))?;
        let mut document = record.document;
        let node_id = lumicraft_core::add_badge(&mut document, imported, transform, "")
            .map_err(|_| ServiceError::Fault("layout.badge_add"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok((revision, node_id))
    }

    /// V4-20 · 逐个核验作品中的本机标识：受管素材是否在位且内容身份一致。
    ///
    /// # Errors
    /// 作品不存在或存档失败时返回稳定错误；缺失项体现在返回行里。
    pub fn layout_badge_resolution(
        &self,
        asset_id: &str,
    ) -> Result<Vec<serde_json::Value>, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let root = self
            .snapshot_data_root(&archive)
            .ok_or(ServiceError::Fault("layout.badge_root"))?;
        let provider = crate::composition_asset::LocalFileCompositionProvider::new(
            &root,
            self.budget().clone(),
        );
        let mut rows = Vec::new();
        walk_badge_rows(&record.document.root, &provider, &mut rows);
        Ok(rows)
    }

    /// V4-20 · 从原文件恢复同一标识对象：重新导入受管素材，内容身份一致才算同一对象。
    ///
    /// # Errors
    /// 作品/标识节点不存在、源文件不可读、内容身份不符或受管发布失败时返回稳定错误。
    pub fn layout_restore_badge(
        &self,
        asset_id: &str,
        node_id: u64,
        candidate: &std::path::Path,
    ) -> Result<bool, ServiceError> {
        use crate::compositing::CompositionAssetProvider as _;
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let node = find_layout_node(&record.document.root, node_id)
            .ok_or(ServiceError::Fault("layout.badge_missing"))?;
        let LayoutNodeKind::Badge(badge) = &node.kind else {
            return Err(ServiceError::Fault("layout.badge_missing"));
        };
        let root = self
            .snapshot_data_root(&archive)
            .ok_or(ServiceError::Fault("layout.badge_root"))?;
        let provider = crate::composition_asset::LocalFileCompositionProvider::new(
            &root,
            self.budget().clone(),
        );
        let imported = provider
            .import_asset(candidate, "本机标识")
            .map_err(|_| ServiceError::Fault("layout.badge_restore"))?;
        if !imported
            .content_id
            .eq_ignore_ascii_case(&badge.asset.content_id)
        {
            return Err(ServiceError::Fault("layout.badge_mismatch"));
        }
        provider
            .load(
                0,
                &badge.asset.content_id,
                &badge.asset.builtin,
                &badge.asset.locator,
            )
            .map_err(|_| ServiceError::Fault("layout.badge_restore"))?;
        Ok(true)
    }

    /// 从当前已确认修法冻结一份照片来源，供「放入排版」使用。
    ///
    /// 记录确切文件内容身份、方案/修订、裁后尺寸、输入解释与成像依赖；随后来源
    /// 改版、删版或同名异图都不改变这份绑定。尚未确认的草稿不得入版。
    ///
    /// # Errors
    /// 无会话、无已确认账本、无绑定或文档非法时返回稳定错误。
    pub fn layout_freeze_current_source(&self) -> Result<PhotoBinding, ServiceError> {
        let (source_binding, variant_id, document, revision, extent) = {
            let state = crate::lock(&self.state)?;
            let session = state.session.as_ref().ok_or(ServiceError::NoSession)?;
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            let source_binding = state
                .binding
                .as_ref()
                .ok_or(ServiceError::Fault("layout.no_binding"))?
                .clone();
            let document = ledger.confirmed().clone();
            document
                .validate(session.source.effective_size, session.source.source_kind())
                .map_err(|_| ServiceError::Fault("layout.source_document"))?;
            (
                source_binding,
                state
                    .variant
                    .as_ref()
                    .map(|v| v.variant_id.clone())
                    .unwrap_or_default(),
                document,
                ledger.revision(),
                session.source.effective_size,
            )
        };
        // V3-27：入版前按源身份、方案与修订保存共享确认文档，并登记原片路径；
        // 未编辑来源（修订 0）与随后删除/改版的来源都能按冻结绑定取回。
        if let Some(archive) = self.archive_handle() {
            archive
                .ensure_source_binding(&source_binding)
                .map_err(|_| ServiceError::Fault("layout.baseline_save"))?;
            archive
                .store_layout_confirmed_document(
                    &source_binding.sha256,
                    &variant_id,
                    revision,
                    &document,
                )
                .map_err(|_| ServiceError::Fault("layout.baseline_save"))?;
        }
        let (crop_width, crop_height) = effective_crop_size(&document, extent);
        let imaging_deps = lumicraft_core::plan::digest(&document.canonical_parts());
        Ok(PhotoBinding {
            content_id: source_binding.sha256.clone(),
            variant_id,
            revision,
            crop_width,
            crop_height,
            input_interpretation: format!("{}:{}", extent.0, extent.1),
            imaging_deps,
        })
    }

    /// 把一条已冻结来源作为新画框加入作品：一笔确认，返回新修订与节点 ID。
    ///
    /// # Errors
    /// 作品修订过期、来源绑定非法或文档校验失败时返回稳定错误。
    pub fn layout_add_frame(
        &self,
        asset_id: &str,
        expected_revision: u64,
        binding: PhotoBinding,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let node_id = next_node_id(&document);
        document.root.children.push(LayoutNode {
            node_id,
            name: format!("照片框 {node_id}"),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: Some(binding),
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.frame_invalid"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok((revision, node_id))
    }

    /// 在作品里加入一个空照片框（供空白建版后手动加框/模板占位）。
    ///
    /// 空框只在编辑态提示，不入成片；绑定后可再取出景。
    ///
    /// # Errors
    /// 作品修订过期、文档非法或写盘失败时返回稳定错误。
    pub fn layout_add_empty_frame(
        &self,
        asset_id: &str,
        expected_revision: u64,
        display_name: &str,
    ) -> Result<(u64, u64), ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        let node_id = next_node_id(&document);
        document.root.children.push(LayoutNode {
            node_id,
            name: format!("照片框 {node_id}"),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.frame_invalid"))?;
        let revision = archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)?;
        Ok((revision, node_id))
    }

    /// 把一条待放照片加入作品的待放栏（顺序 = 组图确认顺序或选片可见顺序）。
    ///
    /// # Errors
    /// 作品修订过期或待放栏越界时返回稳定错误。
    pub fn layout_add_pending(
        &self,
        asset_id: &str,
        expected_revision: u64,
        photo: PendingPhoto,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        document.pending.push(photo);
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.pending_invalid"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// V4-19 走查修正 · 多候选来源定位：按候选顺序逐个**字节核验**、首个通过者胜出。
    ///
    /// 候选顺序：活动工作区已验绑定（含当前绑定）→ 档库版本身份 → 档库摘要唯一回退。
    /// 刚打开未保存的照片绑定只在活动工作区（档库无行）；重连后档库路径已迁移而
    /// 工作区仍指旧路径，故工作区不抢占档库，谁核验通过用谁。
    /// 全部失败时优先报「同名错件」（任一候选身份不符），否则报首个失联。
    ///
    /// # Errors
    /// 状态锁失败或全部候选核验失败时返回稳定错误。
    pub(crate) fn resolve_source_multi(
        &self,
        content_id: &str,
        variant_id: &str,
    ) -> Result<SourceBinding, ServiceError> {
        let archive = self.layout_archive()?;
        let mut candidates: Vec<SourceBinding> = Vec::new();
        {
            let state = crate::lock(&self.state)?;
            if let Some(ws) = state.workspace.as_ref() {
                let current = state.binding.clone();
                for binding in ws
                    .entries
                    .iter()
                    .filter_map(|e| e.verified_binding.as_ref())
                    .chain(current.iter())
                {
                    if binding.sha256.eq_ignore_ascii_case(content_id) {
                        candidates.push(binding.clone());
                    }
                }
            }
        }
        if variant_id.is_empty() {
            if let Ok(Some(found)) = archive.binding_by_sha(content_id) {
                candidates.push(found);
            }
        } else if let Ok(Some(found)) = archive.binding_for_variant(variant_id, content_id) {
            candidates.push(found);
        }
        // 摘要唯一回退（无版本身份的旧条目）。
        if let Ok(Some(found)) = archive.binding_by_sha(content_id)
            && !candidates
                .iter()
                .any(|c| c.canonical_path == found.canonical_path)
        {
            candidates.push(found);
        }
        candidates.dedup_by(|a, b| a.canonical_path == b.canonical_path);
        let mut replaced_seen = false;
        let mut first_error: Option<ServiceError> = None;
        for source in &candidates {
            match self.prepare_source_expected(&source.canonical_path, Some(source)) {
                Ok(_) => {
                    // V4-19 走查修正：解析成功即把来源持久登记进档库（photo_source），
                    // 重开/换会话后仍可按版本身份或摘要回查；登记失败不阻断本次使用。
                    if let Ok(archive) = self.layout_archive() {
                        let _ = archive.ensure_source_binding(source);
                    }
                    return Ok(source.clone());
                }
                Err(ServiceError::Fault("source.identity_mismatch")) => {
                    replaced_seen = true;
                }
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        if replaced_seen {
            return Err(ServiceError::Fault("layout.source_replaced"));
        }
        let diagnosed = first_error.map_or_else(
            || ServiceError::Fault("layout.source_unverified"),
            |e| match e {
                ServiceError::Io(ref io) if io.code() == lumicraft_io::IoErrorCode::NotFound => {
                    ServiceError::Fault("layout.source_missing")
                }
                other => other,
            },
        );
        Err(diagnosed)
    }

    /// 按待放项稳定身份解析确切绑定，放入画框（一步确认；单放与网格共用解析）。
    ///
    /// V4-19 任务4：来源定位改从档库按版本身份/摘要解析（重开与关闭原工作区后
    /// 仍可放入），字节核验与冻结确认文档取回走同一入口；带入时冻结的确切修订
    /// 原样使用。没有确认文档且非原片基线时 fail closed，不编造绑定。
    ///
    /// # Errors
    /// 作品不存在、待放栏越界、来源未验/失联/同名错件、无确认文档、
    /// 框已占用、修订过期或写盘失败时返回稳定错误。
    pub fn layout_place_pending_by_content(
        &self,
        asset_id: &str,
        expected_revision: u64,
        pending_index: usize,
        node_id: u64,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let photo = record
            .document
            .pending
            .get(pending_index)
            .ok_or(ServiceError::Fault("layout.pending_index"))?
            .clone();
        if !photo.verified {
            // 未验条目不解析；具体失联原因由待放栏逐项显示（unavailable_reason）。
            return Err(ServiceError::Fault("pending.unverified"));
        }
        let photo_binding = self.resolve_pending_entry(&archive, &photo)?;
        let mut doc = record.document;
        lumicraft_core::place_pending(&mut doc, pending_index, node_id, photo_binding)
            .map_err(|_| ServiceError::Fault("layout.place_pending"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &doc,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 读工作区一张照片的文件头，按题签字段类别生成核验回执。
    ///
    /// 只读有界文件头，不解码像素；读不出/不在工作区时给出稳定原因，不猜值。
    ///
    /// # Errors
    /// 无工作区或状态锁失败时返回稳定错误；具体字段读取失败体现在回执状态里。
    pub fn layout_caption_receipts(
        &self,
        photo_id: &str,
        generation: u64,
    ) -> Result<Vec<crate::CaptionFieldReceipt>, ServiceError> {
        use crate::{field_state_from_meta, identity_field_text};
        use lumicraft_core::ExifFieldKind;

        const HEAD: usize = 256 * 1024;
        const KINDS: [ExifFieldKind; 7] = [
            ExifFieldKind::Camera,
            ExifFieldKind::Lens,
            ExifFieldKind::FocalLength,
            ExifFieldKind::Aperture,
            ExifFieldKind::Shutter,
            ExifFieldKind::Iso,
            ExifFieldKind::Date,
        ];

        let content_id = {
            let state = crate::lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            let entry = ws
                .find(photo_id)
                .ok_or(ServiceError::Fault("curation.photo"))?;
            entry
                .verified_binding
                .as_ref()
                .or(entry.expected_binding.as_ref())
                .map_or(String::new(), |b| b.sha256.clone())
        };
        let content_id = if content_id.is_empty() {
            return Err(ServiceError::Fault("layout.caption_unverified"));
        } else {
            content_id
        };

        let path = {
            let state = crate::lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            let entry = ws
                .find(photo_id)
                .ok_or(ServiceError::Fault("curation.photo"))?;
            entry.path.clone()
        };
        let head = std::fs::File::open(&path).ok().and_then(|mut f| {
            let mut buf = vec![0u8; HEAD];
            let n = f.read(&mut buf).unwrap_or(0);
            buf.truncate(n);
            (!buf.is_empty()).then_some(buf)
        });
        let probe = head.as_deref().map(lumicraft_io::probe);
        let tiff = probe.as_ref().and_then(|p| p.meta.as_ref());
        let shooting = head.as_deref().and_then(lumicraft_io::exif::shooting_meta);

        Ok(KINDS
            .into_iter()
            .map(|kind| {
                let state = if let Some(text) = identity_field_text(tiff, kind) {
                    crate::AutoFieldState::Verified(text)
                } else {
                    field_state_from_meta(shooting.as_ref(), kind, None)
                };
                crate::CaptionFieldReceipt {
                    frame_content_id: content_id.clone(),
                    request_generation: generation,
                    kind,
                    state,
                }
            })
            .collect())
    }

    /// V4-20 任务2 · 按画框绑定到文件读取实际拍摄字段状态（核验来源后读有界文件头）。
    ///
    /// 返回来源状态码（`verified` / `empty` / `failed:<稳定码>`）与七类字段状态。
    /// 空绑定视为无来源（确认缺失）；来源失联、同名错件或读取失败记 `ReadFailed`。
    #[must_use]
    pub(crate) fn caption_binding_states(
        &self,
        binding: Option<&PhotoBinding>,
    ) -> (
        String,
        Vec<(lumicraft_core::ExifFieldKind, crate::AutoFieldState)>,
    ) {
        use crate::{AutoFieldState, field_state_from_meta, identity_field_text};
        use lumicraft_core::ExifFieldKind;
        const HEAD: usize = 256 * 1024;
        const KINDS: [ExifFieldKind; 7] = [
            ExifFieldKind::Camera,
            ExifFieldKind::Lens,
            ExifFieldKind::FocalLength,
            ExifFieldKind::Aperture,
            ExifFieldKind::Shutter,
            ExifFieldKind::Iso,
            ExifFieldKind::Date,
        ];
        let Some(binding) = binding else {
            return (
                "empty".to_string(),
                KINDS
                    .into_iter()
                    .map(|kind| (kind, AutoFieldState::ConfirmedMissing))
                    .collect(),
            );
        };
        let failed = |code: String| {
            (
                format!("failed:{code}"),
                KINDS
                    .into_iter()
                    .map(|kind| (kind, AutoFieldState::ReadFailed(code.clone())))
                    .collect::<Vec<_>>(),
            )
        };
        // 复用 V4-19 多候选解析：活动工作区 → 档库版本/摘要，逐候选字节核验；
        // 重开作品时原工作区未打开也能按档库定位。
        let source = match self.resolve_source_multi(&binding.content_id, &binding.variant_id) {
            Ok(source) => source,
            Err(error) => return failed(error.stable_code()),
        };
        let head = std::fs::File::open(&source.canonical_path)
            .ok()
            .and_then(|mut file| {
                let mut buf = vec![0u8; HEAD];
                let n = file.read(&mut buf).unwrap_or(0);
                buf.truncate(n);
                (!buf.is_empty()).then_some(buf)
            });
        let Some(head) = head else {
            return failed("layout.caption_read_failed".to_string());
        };
        let probe = lumicraft_io::probe(&head);
        let tiff = probe.meta.as_ref();
        let shooting = lumicraft_io::exif::shooting_meta(&head);
        let states = KINDS
            .into_iter()
            .map(|kind| {
                let state = if let Some(text) = identity_field_text(tiff, kind) {
                    AutoFieldState::Verified(text)
                } else {
                    field_state_from_meta(shooting.as_ref(), kind, None)
                };
                (kind, state)
            })
            .collect();
        ("verified".to_string(), states)
    }

    /// V4-20 任务2 · 题签解析回执：绑定作品、修订、来源框、绑定与请求代次。
    ///
    /// 从来源框的确切照片绑定读取实际 EXIF（重开/原工作区未打开也可读），
    /// 应用手动覆盖、隐藏与缺失策略，并给出实际字体/回退/缺字信息。
    ///
    /// # Errors
    /// 作品或题签节点不存在、存档失败时返回稳定错误；来源读取失败体现在字段状态里。
    pub fn layout_caption_resolve(
        &self,
        asset_id: &str,
        caption_node_id: u64,
        generation: u64,
    ) -> Result<crate::layout_caption::CaptionResolution, ServiceError> {
        use crate::layout_caption::{
            CaptionScope, glyph_info, resolve_caption, resolver_from_states,
        };
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let document = record.document;
        let node = find_layout_node(&document.root, caption_node_id)
            .ok_or(ServiceError::Fault("layout.caption_missing"))?;
        let LayoutNodeKind::Caption(caption) = &node.kind else {
            return Err(ServiceError::Fault("layout.caption_missing"));
        };
        let binding =
            find_layout_node(&document.root, caption.source_frame_id).and_then(
                |frame| match &frame.kind {
                    LayoutNodeKind::Frame { binding, .. } => binding.clone(),
                    _ => None,
                },
            );
        let (source_state, states) = self.caption_binding_states(binding.as_ref());
        let content_id = binding
            .as_ref()
            .map_or_else(String::new, |b| b.content_id.clone());
        let variant_id = binding
            .as_ref()
            .map_or_else(String::new, |b| b.variant_id.clone());
        let binding_revision = binding.as_ref().map_or(0, |b| b.revision);
        let resolver = resolver_from_states(&content_id, &states);
        let (pre, line, fields) = resolve_caption(caption, &resolver, &source_state);
        let (glyphs, glyph_error) = if line.is_empty() {
            (None, None)
        } else {
            match self.caption_glyph_layout(caption, &line, node.transform.width) {
                Ok(layout) => (Some(glyph_info(&caption.style.font_family, &layout)), None),
                Err(error) => (None, Some(error.stable_code())),
            }
        };
        Ok(crate::layout_caption::CaptionResolution {
            scope: CaptionScope {
                target_kind: "work".to_string(),
                target_id: asset_id.to_string(),
                revision: record.revision,
                caption_node_id,
                source_frame_id: caption.source_frame_id,
                content_id,
                variant_id,
                binding_revision,
                request_generation: generation,
            },
            source_state,
            fields,
            can_accept: pre.can_accept,
            reasons: pre.reasons,
            line,
            glyphs,
            glyph_error,
        })
    }

    /// V4-20 任务2 · 装配一段题签文字的 Core Text 布局记录（与普通文字共用请求口径）。
    ///
    /// # Errors
    /// 字形装配器不可用、退出码非 0 或输出非法时返回稳定错误。
    pub(crate) fn caption_glyph_layout(
        &self,
        caption: &lumicraft_core::Caption,
        line: &str,
        max_width: u32,
    ) -> Result<crate::layout_glyphs::GlyphLayout, ServiceError> {
        let binary = self.coretext_binary()?;
        let text = caption.style.text_content(vec![line.to_string()]);
        let request =
            crate::layout_glyphs::GlyphAssembleRequest::from_text(&text, max_width.max(1));
        crate::layout_glyphs::CoreTextAssembler::new(binary).assemble_process(&request)
    }

    /// 当前工作区的「放入排版」候选：按确认顺序，带内容身份与可用性。
    ///
    /// 内容身份取已验绑定的摘要；未验源不猜身份，标为不可用并给出稳定原因。
    /// 不读像素、不取路径，只用于待放栏身份投影。
    ///
    /// # Errors
    /// 无工作区或状态锁失败时返回稳定错误。
    pub fn layout_curation_candidates(&self) -> Result<Vec<serde_json::Value>, ServiceError> {
        let state = crate::lock(&self.state)?;
        let ws = state
            .workspace
            .as_ref()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        // V4-19 走查修正：单图工作区不把绑定写进条目（绑定在 state.binding），
        // 当前照片的候选按当前绑定回退；组图条目仍用自己的绑定。
        let current_binding = state.binding.clone();
        let current_id = ws.current.clone().unwrap_or_default();
        Ok(ws
            .entries
            .iter()
            .map(|e| {
                let binding = e
                    .verified_binding
                    .as_ref()
                    .or(e.expected_binding.as_ref())
                    .or(if e.photo_id == current_id {
                        current_binding.as_ref()
                    } else {
                        None
                    });
                let (content_id, usable, reason) = match binding {
                    Some(b) if !b.sha256.is_empty() => {
                        (b.sha256.clone(), true, serde_json::Value::Null)
                    }
                    _ => (
                        String::new(),
                        false,
                        serde_json::Value::String("curation.unverified".to_string()),
                    ),
                };
                serde_json::json!({
                    "photoId": e.photo_id,
                    "contentId": content_id,
                    "variantId": "",
                    "revision": 0,
                    "displayName": e.name,
                    "usable": usable,
                    "reason": reason,
                })
            })
            .collect())
    }

    /// 把一组照片身份投影按确认顺序写入待放栏（一次修订）。
    ///
    /// 组图／选片带入只记身份，不读像素；真正取景与换片在放入画框时按冻结来源完成。
    ///
    /// # Errors
    /// 作品不存在、任一待放条目非法、修订过期或写盘失败时返回稳定错误。
    pub fn layout_add_pending_batch(
        &self,
        asset_id: &str,
        expected_revision: u64,
        photos: &[PendingPhoto],
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        // 稳定待放项 ID：同一原片两修法（不同 variant/revision）各占一项；缺失时按
        // 来源身份兜底生成。未验项保留原因，放置前须确认修订。
        for photo in photos {
            let mut item = photo.clone();
            if item.item_id.is_empty() {
                item.item_id = format!(
                    "{}:{}:{}",
                    item.source_photo_id, item.variant_id, item.revision
                );
                if item.item_id == "::0" {
                    item.item_id.clone_from(&item.content_id);
                }
            }
            document.pending.push(item);
        }
        document
            .validate()
            .map_err(|_| ServiceError::Fault("layout.pending_invalid"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 一步编辑画框：框内取景与框外变换分开部分更新，随后整文档校验并提交。
    ///
    /// # Errors
    /// 作品不存在、节点非画框、参数越界、修订过期或写盘失败时返回稳定错误。
    pub fn layout_edit_frame(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        edit: &lumicraft_core::FrameEdit,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::edit_frame(&mut document, node_id, edit)
            .map_err(|_| ServiceError::Fault("layout.frame_edit"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 换片：把指定画框绑定整体替换（`None` 清空成占位），一步确认。
    ///
    /// # Errors
    /// 作品不存在、节点非画框、绑定非法、修订过期或写盘失败时返回稳定错误。
    pub fn layout_replace_binding(
        &self,
        asset_id: &str,
        expected_revision: u64,
        node_id: u64,
        binding: Option<PhotoBinding>,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::replace_frame_binding(&mut document, node_id, binding)
            .map_err(|_| ServiceError::Fault("layout.replace_binding"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }

    /// 组图套版：把待放栏第 `pending_index` 条放入空框并从待放栏移除，一步确认。
    ///
    /// # Errors
    /// 作品不存在、待放栏越界、框已占用、修订过期或写盘失败时返回稳定错误。
    pub fn layout_place_pending(
        &self,
        asset_id: &str,
        expected_revision: u64,
        pending_index: usize,
        node_id: u64,
        binding: PhotoBinding,
        display_name: &str,
    ) -> Result<u64, ServiceError> {
        let archive = self.layout_archive()?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let mut document = record.document;
        lumicraft_core::place_pending(&mut document, pending_index, node_id, binding)
            .map_err(|_| ServiceError::Fault("layout.place_pending"))?;
        archive
            .commit_layout_step(
                asset_id,
                expected_revision,
                display_name,
                &document,
                &record.view_state,
            )
            .map_err(layout_archive_error)
    }
}

/// 裁后尺寸：有裁剪矩形时取矩形范围；无裁框时成片网格随构图角换宽高
/// （四分之一转交换宽高，细转为零时）。带扩展段不改变网格尺寸。
pub(crate) fn effective_crop_size(
    document: &lumicraft_core::EditDocument,
    input: (u32, u32),
) -> (u32, u32) {
    if let Some(crop) = document.crop {
        return (crop.width.max(1), crop.height.max(1));
    }
    if document.framing.quarter_turns % 2 == 1 {
        (input.1.max(1), input.0.max(1))
    } else {
        input
    }
}

/// 便捷构造：从一条来源绑定生成待放栏条目（不读像素，只记身份）。
#[must_use]
pub fn pending_from_binding(binding: &SourceBinding, revision: u64, name: &str) -> PendingPhoto {
    PendingPhoto {
        content_id: binding.sha256.clone(),
        variant_id: String::new(),
        revision,
        display_name: name.to_string(),
        ..PendingPhoto::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive::LayoutAssetKind;
    use std::path::PathBuf;

    fn service_with_archive(tag: &str) -> (PathBuf, EditorService) {
        let dir = std::env::temp_dir().join(format!(
            "lc-v323-flow-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let service = EditorService::new();
        service.attach_archive(&dir).unwrap();
        (dir, service)
    }

    fn sample_binding(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 2,
            crop_width: 6000,
            crop_height: 4000,
            input_interpretation: "6000:4000".to_string(),
            imaging_deps: "dep".to_string(),
        }
    }

    #[test]
    fn create_list_open_commit_delete_roundtrip() {
        let (_dir, service) = service_with_archive("lifecycle");
        let created = service.layout_create_blank(1920, 1080, "作品一").unwrap();
        assert_eq!(created.revision, 1);
        assert_eq!(service.layout_list(LayoutAssetKind::Work).unwrap().len(), 1);

        let mut changed = created.document.clone();
        changed.canvas_width = 1280;
        let rev = service
            .layout_commit_step(&created.asset_id, 1, "作品一", &changed, "sel:v1")
            .unwrap();
        assert_eq!(rev, 2);

        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.revision, 2);
        assert_eq!(opened.document.canvas_width, 1280);
        assert_eq!(opened.view_state, "sel:v1");
        assert_eq!(opened.history.unwrap().undo.len(), 1);

        service.layout_delete(&created.asset_id).unwrap();
        assert_eq!(service.layout_list(LayoutAssetKind::Work).unwrap().len(), 0);
    }

    #[test]
    fn add_frame_and_pending_are_confirmed_steps() {
        let (_dir, service) = service_with_archive("frames");
        let created = service.layout_create_blank(800, 600, "作品二").unwrap();
        let (rev, node_id) = service
            .layout_add_frame(&created.asset_id, 1, sample_binding("abc"), "作品二")
            .unwrap();
        assert_eq!(rev, 2);
        assert!(node_id > ROOT_NODE_ID);

        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.frame_ids(), vec![node_id]);
        let frame = opened
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == node_id)
            .unwrap();
        assert!(matches!(frame.kind, LayoutNodeKind::Frame { .. }));

        let binding = SourceBinding::new("/tmp/a.jpg".into(), "deadbeef".to_string());
        let pending = pending_from_binding(&binding, 3, "a.jpg");
        let rev = service
            .layout_add_pending(&created.asset_id, 2, pending, "作品二")
            .unwrap();
        assert_eq!(rev, 3);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.pending.len(), 1);
    }

    #[test]
    fn add_empty_frame_then_bind() {
        let (_dir, service) = service_with_archive("empty-frame");
        let created = service.layout_create_blank(800, 600, "作品").unwrap();
        let (rev, node) = service
            .layout_add_empty_frame(&created.asset_id, 1, "作品")
            .unwrap();
        assert_eq!(rev, 2);
        let opened = service.layout_open(&created.asset_id).unwrap();
        let frame = opened.document.root.children[0].clone();
        match &frame.kind {
            LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_none()),
            _ => panic!(),
        }
        // 空框不入成片由 layout_eval 保证；随后可从正式来源填绑定。
        let (rev2, node2) = service
            .layout_add_frame(&created.asset_id, 2, sample_binding("src"), "作品")
            .unwrap();
        assert_eq!(rev2, 3);
        assert_ne!(node, node2);
    }

    #[test]
    fn navigate_history_undo_redo_returns_restored_work() {
        let (_dir, service) = service_with_archive("nav");
        let created = service.layout_create_blank(100, 100, "作品").unwrap();
        let mut d2 = created.document.clone();
        d2.canvas_width = 200;
        let rev2 = service
            .layout_commit_step(&created.asset_id, 1, "作品", &d2, "")
            .unwrap();
        let mut d3 = d2.clone();
        d3.canvas_height = 300;
        let rev3 = service
            .layout_commit_step(&created.asset_id, rev2, "作品", &d3, "")
            .unwrap();
        assert_eq!(rev3, 3);

        let undone = service
            .layout_navigate_history(&created.asset_id, rev3, LayoutNavigate::Undo)
            .unwrap()
            .unwrap();
        assert_eq!(undone.revision, rev2);
        assert_eq!(undone.document.canvas_width, 200);
        assert_eq!(undone.document.canvas_height, 100);
        let redone = service
            .layout_navigate_history(&created.asset_id, rev2, LayoutNavigate::Redo)
            .unwrap()
            .unwrap();
        assert_eq!(redone.revision, rev3);
        assert_eq!(redone.document.canvas_height, 300);
        // 迟到写按旧修订拒绝。
        assert!(
            service
                .layout_navigate_history(&created.asset_id, rev2, LayoutNavigate::Undo)
                .is_err()
        );
    }

    #[test]
    fn build_grid_fills_verified_and_keeps_unverified_pending() {
        let (_dir, service) = service_with_archive("grid");
        let created = service.layout_create_blank(1000, 800, "网格作品").unwrap();
        let photos = vec![
            PendingPhoto::new("i-a", "ca", "", 2, "p-a", "甲"),
            PendingPhoto::new("i-b", "cb", "", 3, "p-b", "乙"),
        ];
        let rev2 = service
            .layout_add_pending_batch(&created.asset_id, 1, &photos, "网格作品")
            .unwrap();
        let spec = lumicraft_core::GridSpec {
            rows: 1,
            columns: 3,
            margin: 10,
            gutter: 5,
        };
        // b 的绑定为 None（来源失联）→ 留空框，a 填入第一格。
        let report = service
            .layout_build_grid(
                &created.asset_id,
                rev2,
                &spec,
                &[Some(sample_binding("ca")), None],
                &[String::new(), "pending.unverified".to_string()],
                "网格作品",
            )
            .unwrap();
        assert_eq!(report.frame_ids.len(), 3);
        assert_eq!(report.empty_slots, vec![1, 2], "失联格与多余格留空");
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.pending.len(), 1);
        assert_eq!(opened.document.pending[0].item_id, "i-b");
        assert_eq!(opened.document.root.children.len(), 3);
        // 迟到写被拒。
        assert!(
            service
                .layout_build_grid(
                    &created.asset_id,
                    rev2,
                    &spec,
                    &[Some(sample_binding("ca")), None],
                    &[String::new(), String::new()],
                    "迟到",
                )
                .is_err()
        );
    }

    #[test]
    fn adopt_foreground_and_edit_is_independent_of_source() {
        let (_dir, service) = service_with_archive("fg");
        let created = service.layout_create_blank(1000, 800, "跨格作品").unwrap();
        let binding = PhotoBinding {
            content_id: "src".to_string(),
            variant_id: String::new(),
            revision: 2,
            crop_width: 8,
            crop_height: 8,
            input_interpretation: "8:8".to_string(),
            imaging_deps: "dep".to_string(),
        };
        let (rev2, frame_id) = service
            .layout_add_frame(&created.asset_id, 1, binding.clone(), "跨格作品")
            .unwrap();
        // 离线手绘蒙版：该修法确认文档含画笔选区并已存档库，无需来源文件或分析对象。
        let mut confirmed = lumicraft_core::EditDocument::default();
        confirmed.local_regions.push(lumicraft_core::LocalRegion {
            id: 1,
            enabled: true,
            geometry: lumicraft_core::RegionGeometry::Brush {
                strokes: vec![lumicraft_core::BrushStroke {
                    erase: false,
                    radius: 2.0,
                    feather: 0.0,
                    paths: vec![vec![lumicraft_core::GradientEnd { x: 4.0, y: 4.0 }]],
                }],
            },
            params: lumicraft_core::ParamSet::new(),
        });
        service
            .archive_handle()
            .unwrap()
            .store_layout_confirmed_document(
                &binding.content_id,
                &binding.variant_id,
                binding.revision,
                &confirmed,
            )
            .unwrap();
        let list = service
            .layout_foreground_candidates(&created.asset_id, frame_id)
            .unwrap();
        let brush = list
            .candidates
            .iter()
            .find(|candidate| candidate.kind == "brush")
            .expect("离线手绘蒙版候选");
        let mask = lumicraft_core::LayoutMaskRef {
            object_id: brush.object_id.clone(),
            content_id: brush.content_id.clone(),
            enabled: true,
            inset: 0,
            feather: 2,
        };
        let (rev3, fg_id) = service
            .layout_adopt_foreground(
                &created.asset_id,
                rev2,
                frame_id,
                binding,
                mask,
                None,
                "主体",
            )
            .unwrap();
        assert_eq!(rev3, 3);
        assert!(fg_id > frame_id);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert!(
            opened
                .document
                .root
                .children
                .iter()
                .any(|n| n.kind.is_foreground())
        );

        // 独立编辑前景变换，不改源框。
        let src_x = opened.document.root.children[0].transform.x;
        let rev4 = service
            .layout_edit_foreground(
                &created.asset_id,
                rev3,
                fg_id,
                &lumicraft_core::FrameTransformEdit {
                    x: Some(200),
                    ..Default::default()
                },
                "移动主体",
            )
            .unwrap();
        assert_eq!(rev4, 4);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.root.children[0].transform.x, src_x);
        let fg = opened
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == fg_id)
            .unwrap();
        assert_eq!(fg.transform.x, 200);
        // 迟到写拒绝。
        assert!(
            service
                .layout_edit_foreground(
                    &created.asset_id,
                    rev3,
                    fg_id,
                    &lumicraft_core::FrameTransformEdit::default(),
                    "迟到"
                )
                .is_err()
        );
    }

    #[test]
    fn set_slices_and_order_are_confirmed_steps() {
        let (_dir, service) = service_with_archive("sliceorder");
        let created = service.layout_create_blank(1000, 800, "切片作品").unwrap();
        let rev2 = service
            .layout_set_slices(&created.asset_id, 1, 2, 2, 0, "切片作品")
            .unwrap();
        assert_eq!(rev2, 2);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.slices.as_ref().unwrap().rows, 2);
        let rev3 = service
            .layout_set_slice_order(&created.asset_id, rev2, &[3, 2, 1, 0], "调序")
            .unwrap();
        assert_eq!(rev3, 3);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(
            opened.document.slices.as_ref().unwrap().order,
            vec![3, 2, 1, 0]
        );
        let plan = service
            .layout_slice_plan(&created.asset_id, 1600, "p")
            .unwrap();
        assert_eq!(plan.lines[0].index, 3);
        // 非法顺序（缺项）被拒。
        assert!(
            service
                .layout_set_slice_order(&created.asset_id, rev3, &[0, 1, 2], "bad")
                .is_err()
        );
    }

    #[test]
    fn stale_revision_cannot_overwrite() {
        let (_dir, service) = service_with_archive("stale");
        let created = service.layout_create_blank(100, 100, "作品三").unwrap();
        let mut changed = created.document.clone();
        changed.canvas_height = 200;
        assert!(
            service
                .layout_commit_step(&created.asset_id, 9, "x", &changed, "")
                .is_err()
        );
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.canvas_height, 100);
    }

    #[test]
    fn save_as_template_strips_private_data() {
        let (_dir, service) = service_with_archive("save-template");
        let work = service.layout_create_blank(800, 600, "带照片作品").unwrap();
        let (rev, _node) = service
            .layout_add_frame(&work.asset_id, 1, sample_binding("private"), "带照片作品")
            .unwrap();
        assert_eq!(rev, 2);
        let (template_id, derivation) = service
            .layout_save_as_template(
                &work.asset_id,
                rev,
                "",
                0,
                "我的边框",
                &lumicraft_core::TemplateSaveOptions::default(),
            )
            .unwrap();
        assert_eq!(derivation.emptied_frames.len(), 1);
        let tpl = service.layout_open(&template_id).unwrap();
        assert_eq!(tpl.document.frame_ids().len(), 1);
        assert!(
            tpl.document
                .frame_ids()
                .contains(&derivation.emptied_frames[0])
        );
        // 模板中画框为空占位、无溯源路径、无待放栏。
        let frame = tpl
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == derivation.emptied_frames[0])
            .unwrap();
        match &frame.kind {
            LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_none()),
            _ => panic!(),
        }
        assert_eq!(tpl.document.pending.len(), 0);
    }

    #[test]
    fn template_save_write_failure_keeps_previous_template() {
        let (_dir, service) = service_with_archive("template-write-fail");
        let work = service.layout_create_blank(400, 300, "作品").unwrap();
        let (template_id, _) = service
            .layout_save_as_template(
                &work.asset_id,
                1,
                "",
                0,
                "第一版",
                &lumicraft_core::TemplateSaveOptions::default(),
            )
            .unwrap();
        let before = service.layout_open(&template_id).unwrap();
        let archive = service.archive().unwrap();
        archive
            .test_connection()
            .execute_batch(
                "CREATE TRIGGER fail_layout_update BEFORE UPDATE ON layout_asset \
                 BEGIN SELECT RAISE(ABORT, 'injected'); END;",
            )
            .unwrap();
        let error = service
            .layout_save_as_template(
                &work.asset_id,
                1,
                &template_id,
                1,
                "第二版",
                &lumicraft_core::TemplateSaveOptions::default(),
            )
            .err()
            .unwrap();
        assert!(
            error.stable_code().contains("archive") || error.stable_code().contains("layout."),
            "{}",
            error.stable_code()
        );
        archive
            .test_connection()
            .execute_batch("DROP TRIGGER fail_layout_update;")
            .unwrap();
        let after = service.layout_open(&template_id).unwrap();
        assert_eq!(after.revision, before.revision, "写入失败保留上一份模板");
        assert_eq!(after.display_name, "第一版");
        assert_eq!(after.document, before.document);
    }

    #[test]
    fn template_creates_independent_work() {
        let (_dir, service) = service_with_archive("template");
        let archive = service.archive_handle().unwrap();
        let mut template_doc = LayoutDocument::blank(640, 480);
        template_doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "占位框".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: lumicraft_core::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        archive
            .create_layout_asset(
                "tpl",
                LayoutAssetKind::Template,
                "边框模板",
                &template_doc,
                "",
            )
            .unwrap();

        let work = service
            .layout_create_from_template("tpl", "套用作品")
            .unwrap();
        assert_eq!(work.document.frame_ids(), vec![2]);
        // 删除模板后，已建立作品仍可按原版式打开。
        service.layout_delete("tpl").unwrap();
        let opened = service.layout_open(&work.asset_id).unwrap();
        assert_eq!(opened.document.frame_ids(), vec![2]);
    }

    #[test]
    fn add_pending_batch_is_one_step_in_confirmed_order() {
        let (_dir, service) = service_with_archive("pending-batch");
        let created = service.layout_create_blank(1000, 800, "组图带入").unwrap();
        let photos = vec![
            PendingPhoto {
                content_id: "cid-a".to_string(),
                variant_id: String::new(),
                revision: 2,
                display_name: "甲".to_string(),
                ..PendingPhoto::default()
            },
            PendingPhoto {
                content_id: "cid-b".to_string(),
                variant_id: "v1".to_string(),
                revision: 5,
                display_name: "乙".to_string(),
                ..PendingPhoto::default()
            },
        ];
        let rev2 = service
            .layout_add_pending_batch(&created.asset_id, 1, &photos, "组图带入")
            .unwrap();
        assert_eq!(rev2, 2);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.revision, 2);
        assert_eq!(opened.document.pending.len(), 2);
        assert_eq!(opened.document.pending[0].content_id, "cid-a");
        assert_eq!(opened.document.pending[1].variant_id, "v1");
        // 迟到写按旧修订拒绝。
        assert!(
            service
                .layout_add_pending_batch(&created.asset_id, 1, &photos, "迟到")
                .is_err()
        );
    }

    #[test]
    fn edit_frame_and_replace_binding_are_confirmed_steps() {
        let (_dir, service) = service_with_archive("frame-ops");
        let created = service.layout_create_blank(1000, 800, "取景作品").unwrap();
        let (rev2, node_id) = service
            .layout_add_empty_frame(&created.asset_id, 1, "取景作品")
            .unwrap();
        assert_eq!(rev2, 2);

        let edit = lumicraft_core::FrameEdit {
            framing: Some(lumicraft_core::FrameFramingEdit {
                fit: Some(lumicraft_core::FrameFit::Adapt),
                center_x_permille: Some(300),
                ..lumicraft_core::FrameFramingEdit::default()
            }),
            transform: Some(lumicraft_core::FrameTransformEdit {
                x: Some(80),
                ..lumicraft_core::FrameTransformEdit::default()
            }),
            ..lumicraft_core::FrameEdit::default()
        };
        let rev3 = service
            .layout_edit_frame(&created.asset_id, 2, node_id, &edit, "取景作品")
            .unwrap();
        assert_eq!(rev3, 3);
        // 迟到写按旧修订拒绝，不改变已提交的取景。
        assert!(
            service
                .layout_edit_frame(&created.asset_id, 2, node_id, &edit, "迟到")
                .is_err()
        );
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.revision, 3);
        let frame = opened
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == node_id)
            .unwrap();
        assert_eq!(frame.transform.x, 80);
        match &frame.kind {
            LayoutNodeKind::Frame { framing, .. } => {
                assert_eq!(framing.fit, lumicraft_core::FrameFit::Adapt);
                assert_eq!(framing.center_x_permille, 300);
            }
            _ => panic!(),
        }

        // 换片一步确认，随后清空成占位。
        let rev4 = service
            .layout_replace_binding(
                &created.asset_id,
                3,
                node_id,
                Some(sample_binding("cid-photo")),
                "换片",
            )
            .unwrap();
        assert_eq!(rev4, 4);
        let rev5 = service
            .layout_replace_binding(&created.asset_id, 4, node_id, None, "撤销换片")
            .unwrap();
        assert_eq!(rev5, 5);
        let frame = service
            .layout_open(&created.asset_id)
            .unwrap()
            .document
            .root
            .children[0]
            .clone();
        match frame.kind {
            LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_none()),
            _ => panic!(),
        }
    }

    #[test]
    fn place_pending_into_frame_is_one_step() {
        let (_dir, service) = service_with_archive("place-pending");
        let created = service.layout_create_blank(1000, 800, "组图套版").unwrap();
        let (rev2, node_id) = service
            .layout_add_empty_frame(&created.asset_id, 1, "组图套版")
            .unwrap();
        let pending = PendingPhoto {
            content_id: "cid-a".to_string(),
            variant_id: String::new(),
            revision: 2,
            display_name: "甲".to_string(),
            ..PendingPhoto::default()
        };
        let rev3 = service
            .layout_add_pending(&created.asset_id, rev2, pending, "组图套版")
            .unwrap();
        assert_eq!(rev3, 3);

        let rev4 = service
            .layout_place_pending(
                &created.asset_id,
                rev3,
                0,
                node_id,
                sample_binding("cid-a"),
                "放入甲",
            )
            .unwrap();
        assert_eq!(rev4, 4);
        let opened = service.layout_open(&created.asset_id).unwrap();
        assert_eq!(opened.document.pending.len(), 0);
        match &opened.document.root.children[0].kind {
            LayoutNodeKind::Frame {
                binding: Some(b), ..
            } => assert_eq!(b.content_id, "cid-a"),
            _ => panic!(),
        }
        // 同一待放栏条目不能重复放入（框已占用）。
        assert!(
            service
                .layout_place_pending(
                    &created.asset_id,
                    rev4,
                    0,
                    node_id,
                    sample_binding("cid-a"),
                    "重复"
                )
                .is_err()
        );
    }
}
