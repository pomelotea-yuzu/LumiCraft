//! V3-27 · 排版整幅成片的正式出片执行：冻结作品、素材与字形，按行求值编码并无覆盖发布。
//!
//! 复用 V3-23/24 的 `LayoutTicket` 持久状态机（稳定行 ID、逐行状态与重开续跑）与
//! `layout_export` 共享求值/编码器。执行时只按票内冻结文档与引用装配真实素材：
//! - 画框：按冻结照片绑定从档库取该修订确认文档，用成片同一成像链渲染线性裁后画面；
//! - 文字：用随包 Core Text 辅助程序按目标采样密度光栅化覆盖率，按文本颜色着色；
//! - 图形：在服务内按设计框直接光栅化填充/描边；
//! - 画布背景、边框、取景、旋转与合成走 `compose_layout` 同一求值器。
//!
//! 每行写盘先记录预期摘要再发布：无覆盖写出并回读摘要一致才结算成功；中断后按稳定
//! 行身份与预期摘要核对文件，已发布行仅补结算，其余按冻结行继续或提示缺件。

#![allow(
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::similar_names
)]

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use base64::Engine as _;

use lumicraft_core::{
    FrameTransform, LayoutDocument, LayoutInputs, LayoutNode, LayoutNodeAsset, LayoutNodeKind,
    RenderTarget, ShapeContent, ShapeKind, TextContent, resolve_target_size,
};
use sha2::{Digest, Sha256};

use crate::archive::{Archive, ArchiveError, SourceBinding};
use crate::backup::bundle::migration::{self, MigrationAccess};
use crate::error::ServiceError;
use crate::layout_export::{LayoutExportFormat, LayoutExportSpec, export_layout_bytes};
// V4-19 任务4：冻结确认文档装载移至 layout_flow，单放/网格/整幅共用。
use crate::layout_flow::load_frozen_binding_document;
use crate::layout_glyphs::{
    CoreTextAssembler, GlyphAssembleRequest, GlyphRasterRequest, layout_identity,
};
use crate::layout_ticket::{
    FrozenCaptionGlyph, FrozenCaptionText, FrozenScene, LayoutTicket, LayoutTicketRow, RowState,
};
use crate::layout_ticket_flow::{freeze_scene, new_layout_ticket_id};
use crate::{EditorService, lock};

static GLYPH_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 冻结并已安排好的整幅导出行规格（由预检计算，供票面展示）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutExportPlan {
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub file_name: String,
    /// 冻结场景引用的来源绑定（内容身份 + 方案 + 修订），按文档节点顺序。
    pub source_refs: Vec<String>,
    /// 冻结的节点字形身份（节点 ID + 布局身份）。
    pub glyph_refs: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    Png,
    Jpeg,
}

impl ExportFormat {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
        }
    }

    const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }

    const fn encoder(self) -> LayoutExportFormat {
        match self {
            Self::Png => LayoutExportFormat::Png,
            Self::Jpeg => LayoutExportFormat::Jpeg,
        }
    }
}

fn parse_format(format: &str) -> Result<ExportFormat, ServiceError> {
    match format.to_ascii_lowercase().as_str() {
        "png" => Ok(ExportFormat::Png),
        "jpeg" | "jpg" => Ok(ExportFormat::Jpeg),
        _ => Err(ServiceError::Fault("layout_export.format")),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(bytes);
    let mut out = String::with_capacity(64);
    for byte in hash.finalize() {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn file_sha256(path: &Path) -> Option<String> {
    crate::backup::file_sha256(path)
        .ok()
        .map(|s| s.to_ascii_lowercase())
}

/// 预检并冻结整幅出片规格（只读；不写票、不写文件）。桌面预检与正式确认共用同一份结果。
///
/// 纯文档入口（不含来源读取）：可见题签必须先解析出文字，调用方按
/// [`plan_layout_export_resolved`] 或服务方法 `layout_export_plan` 传入。
///
/// # Errors
/// 目标目录不可用、格式或长边非法、文档含当前不支持导出的节点类型、
/// 可见题签尚未解析时返回稳定错误。
pub fn plan_layout_export(
    document: &LayoutDocument,
    target_dir: &Path,
    long_edge: u32,
    format: &str,
    base_name: &str,
) -> Result<LayoutExportPlan, ServiceError> {
    plan_layout_export_resolved(
        document,
        target_dir,
        long_edge,
        format,
        base_name,
        &BTreeMap::new(),
    )
}

/// 带已解析题签文字的预检：题签字形身份进入冻结引用。
///
/// # Errors
/// 同 [`plan_layout_export`]；可见题签缺解析文字时返回 `layout_export.caption_unverified`。
pub fn plan_layout_export_resolved(
    document: &LayoutDocument,
    target_dir: &Path,
    long_edge: u32,
    format: &str,
    base_name: &str,
    caption_lines: &BTreeMap<u64, Vec<String>>,
) -> Result<LayoutExportPlan, ServiceError> {
    if !target_dir.is_dir() {
        return Err(ServiceError::Fault("layout_export.target_dir"));
    }
    let export_format = parse_format(format)?;
    validate_export_support(document)?;
    ensure_visible_captions_resolved(&document.root.children, caption_lines)?;
    let (width, height) = resolve_target_size(document, long_edge)
        .map_err(|_| ServiceError::Fault("layout_export.target"))?;
    let mut source_refs = Vec::new();
    collect_source_refs(document, &mut source_refs);
    let mut glyph_refs = Vec::new();
    collect_glyph_refs(document, caption_lines, &mut glyph_refs);
    let file_name = choose_file_name(target_dir, base_name, export_format.extension())?;
    Ok(LayoutExportPlan {
        width,
        height,
        format: export_format.as_str().to_string(),
        file_name,
        source_refs,
        glyph_refs,
    })
}

fn validate_export_support(document: &LayoutDocument) -> Result<(), ServiceError> {
    // V4-19 任务14 · 只有可见的未支持节点阻止整幅接纳；隐藏节点退出求值与校验。
    fn walk(nodes: &[LayoutNode]) -> Result<(), ServiceError> {
        for node in nodes {
            if !node.visible {
                continue;
            }
            match &node.kind {
                LayoutNodeKind::Group | LayoutNodeKind::Root => walk(&node.children)?,
                LayoutNodeKind::Frame { mask, .. } => {
                    // 有效布局蒙版当前不可同源装配：fail closed，不静默丢弃。
                    if mask.is_some() {
                        return Err(ServiceError::Fault("layout_export.mask_unsupported"));
                    }
                }
                LayoutNodeKind::Text(_)
                | LayoutNodeKind::Shape(_)
                | LayoutNodeKind::Caption(_)
                | LayoutNodeKind::Badge(_)
                | LayoutNodeKind::Foreground(_) => {}
            }
        }
        Ok(())
    }
    walk(&document.root.children)
}

/// V4-20 任务9 · 核对全部可见跨格前景的绑定、覆盖与网格（隐藏节点退出有效依赖）。
fn verify_visible_foregrounds(
    service: &EditorService,
    archive: &Archive,
    nodes: &[LayoutNode],
) -> Result<(), ServiceError> {
    for node in nodes {
        if !node.visible {
            continue;
        }
        match &node.kind {
            LayoutNodeKind::Group | LayoutNodeKind::Root => {
                verify_visible_foregrounds(service, archive, &node.children)?;
            }
            LayoutNodeKind::Foreground(fg) => {
                let _ = foreground_photo_asset(service, archive, node.node_id, fg)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn document_has_text(document: &LayoutDocument) -> bool {
    fn walk(nodes: &[LayoutNode]) -> bool {
        nodes.iter().any(|node| match &node.kind {
            LayoutNodeKind::Text(_) | LayoutNodeKind::Caption(_) => true,
            LayoutNodeKind::Group | LayoutNodeKind::Root => walk(&node.children),
            _ => false,
        })
    }
    walk(&document.root.children)
}

fn collect_source_refs(document: &LayoutDocument, out: &mut Vec<String>) {
    fn walk(nodes: &[LayoutNode], out: &mut Vec<String>) {
        for node in nodes {
            match &node.kind {
                LayoutNodeKind::Frame {
                    binding: Some(binding),
                    ..
                } => out.push(source_ref(binding)),
                LayoutNodeKind::Foreground(fg) => {
                    if let Some(binding) = fg.binding.as_ref() {
                        out.push(source_ref(binding));
                    }
                }
                LayoutNodeKind::Group | LayoutNodeKind::Root => walk(&node.children, out),
                _ => {}
            }
        }
    }
    walk(&document.root.children, out);
}

fn source_ref(binding: &lumicraft_core::PhotoBinding) -> String {
    format!(
        "source:{}:{}:{}",
        binding.content_id, binding.variant_id, binding.revision
    )
}

fn glyph_ref(node_id: u64, text: &TextContent, transform: &FrameTransform) -> String {
    let req = GlyphAssembleRequest::from_text(text, transform.width.max(1));
    format!("glyph:{node_id}:{}", layout_identity(&req))
}

fn collect_glyph_refs(
    document: &LayoutDocument,
    caption_lines: &BTreeMap<u64, Vec<String>>,
    out: &mut Vec<String>,
) {
    fn walk(
        nodes: &[LayoutNode],
        caption_lines: &BTreeMap<u64, Vec<String>>,
        out: &mut Vec<String>,
    ) {
        for node in nodes {
            match &node.kind {
                LayoutNodeKind::Text(text) => {
                    out.push(glyph_ref(node.node_id, text, &node.transform));
                }
                LayoutNodeKind::Caption(caption) => {
                    // V4-20：可见题签按冻结/解析后的文字形成同一字形身份。
                    if node.visible
                        && let Some(lines) = caption_lines.get(&node.node_id)
                    {
                        let text = caption.style.text_content(lines.clone());
                        out.push(glyph_ref(node.node_id, &text, &node.transform));
                    }
                }
                LayoutNodeKind::Group | LayoutNodeKind::Root => {
                    walk(&node.children, caption_lines, out);
                }
                _ => {}
            }
        }
    }
    walk(&document.root.children, caption_lines, out);
}

/// 可见题签必须已有解析文字；否则预检不得把未核实的题签当作成片内容。
fn ensure_visible_captions_resolved(
    nodes: &[LayoutNode],
    caption_lines: &BTreeMap<u64, Vec<String>>,
) -> Result<(), ServiceError> {
    for node in nodes {
        if !node.visible {
            continue;
        }
        match &node.kind {
            LayoutNodeKind::Group | LayoutNodeKind::Root => {
                ensure_visible_captions_resolved(&node.children, caption_lines)?;
            }
            LayoutNodeKind::Caption(_) if !caption_lines.contains_key(&node.node_id) => {
                return Err(ServiceError::Fault("layout_export.caption_unverified"));
            }
            _ => {}
        }
    }
    Ok(())
}

fn sanitize_base_name(base_name: &str) -> String {
    let cleaned: String = base_name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c == ':' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        "排版".to_string()
    } else {
        trimmed.to_string()
    }
}

fn choose_file_name(target_dir: &Path, base_name: &str, ext: &str) -> Result<String, ServiceError> {
    let stem = sanitize_base_name(base_name);
    for index in 0..10_000u32 {
        let name = if index == 0 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{index}.{ext}")
        };
        if !target_dir.join(&name).exists() {
            return Ok(name);
        }
    }
    Err(ServiceError::Fault("layout_export.name_exhausted"))
}

fn ticket_state(ticket: &LayoutTicket) -> &'static str {
    if ticket.is_settled() {
        "finished"
    } else if ticket.stopped {
        "stopped"
    } else {
        "running"
    }
}

fn map_ticket_write(error: ArchiveError) -> ServiceError {
    match error {
        ArchiveError::Write("layout_ticket.migrated_paused") => {
            ServiceError::Fault("migration.paused")
        }
        ArchiveError::Write(
            "layout_ticket.migration_stale" | "layout_ticket.migration_missing",
        ) => ServiceError::Fault("migration.generation"),
        ArchiveError::Write("layout_ticket.migrated") => {
            ServiceError::Fault("migration.row_unauthorized")
        }
        _ => ServiceError::Fault("layout_ticket.persist"),
    }
}

fn persist(
    archive: &Archive,
    ticket: &LayoutTicket,
    expected_generation: Option<u64>,
) -> Result<(), ServiceError> {
    archive
        .put_layout_ticket_generation(ticket, ticket_state(ticket), expected_generation)
        .map_err(map_ticket_write)
}

fn mark_failed(ticket: &mut LayoutTicket, index: usize, reason: &str) {
    let row = &mut ticket.rows[index];
    row.state = RowState::Failed;
    row.reason = Some(reason.to_string());
}

impl EditorService {
    /// V3-27：显式注入 Core Text 辅助程序路径（测试／诊断）；`None` 时按随包资源解析。
    pub fn set_coretext_binary(&self, path: Option<PathBuf>) {
        if let Ok(mut slot) = self.coretext_bin.lock() {
            *slot = path;
        }
    }

    pub(crate) fn coretext_binary(&self) -> Result<PathBuf, ServiceError> {
        if let Some(path) = lock(&self.coretext_bin)?.clone() {
            return Ok(path);
        }
        crate::layout_glyphs::resolve_coretext_binary()
            .ok_or(ServiceError::Fault("layout_export.glyphs_unavailable"))
    }

    /// V4-02：核对排版冻结场景的依赖（不渲染整行）：来源原片与指定修订、受管素材与字形。
    /// 只读取与校验，缺少任一实际用到的依赖时返回对应稳定码，供逐行阻断。
    pub(crate) fn check_layout_scene_dependencies(
        &self,
        archive: &Archive,
        scene: &crate::layout_ticket::FrozenScene,
    ) -> Result<(), ServiceError> {
        if scene.engine.trim().is_empty() {
            return Err(ServiceError::Fault("layout_export.engine_missing"));
        }
        let document: LayoutDocument = serde_json::from_str(&scene.document_json)
            .map_err(|_| ServiceError::Fault("layout_export.document_corrupt"))?;
        check_node_dependencies(self, archive, scene, &document.root.children)?;
        // V4-19 任务14 · 延展背景的来源即使被引用框隐藏也要核验依赖。
        if let lumicraft_core::CanvasBackground::Extend { frame_id, .. } = &document.background {
            let Some(node) = find_document_node(&document.root, *frame_id) else {
                return Err(ServiceError::Fault("layout_export.extend_missing"));
            };
            if !node.visible
                && let LayoutNodeKind::Frame {
                    binding: Some(binding),
                    mask,
                    ..
                } = &node.kind
            {
                if mask.is_some() {
                    return Err(ServiceError::Fault("layout_export.mask_unsupported"));
                }
                let source = resolve_layout_source(archive, binding)?;
                let prepared =
                    self.prepare_source_expected(&source.canonical_path, Some(&source))?;
                let extent = prepared.info.effective_size;
                if !binding.input_interpretation.is_empty()
                    && binding.input_interpretation != format!("{}:{}", extent.0, extent.1)
                {
                    return Err(ServiceError::Fault("layout_export.source_changed"));
                }
                let kind = prepared.info.source_kind;
                let confirmed =
                    load_frozen_binding_document(archive, &source, binding, kind, extent)?;
                confirmed
                    .validate(extent, kind)
                    .map_err(|_| ServiceError::Fault("layout_export.binding_invalid"))?;
            }
        }
        Ok(())
    }

    /// FIX10：只读检查当前作品的实际成像，不写档、不出票、不落盘。
    /// 与整幅出片共用同一文档校验、素材装配、求值与 PNG 编码，供当前排版入口核对
    /// 代表性画框的取景、透明边缘与边框效果。
    ///
    /// # Errors
    /// 无存档、作品不存在、画框不存在、规格非法、节点暂不支持或来源/字形不可用时返回稳定错误。
    pub fn layout_inspect_frame(
        &self,
        asset_id: &str,
        node_id: Option<u64>,
        long_edge: u32,
    ) -> Result<Vec<u8>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        self.render_layout_document_png(&archive, &record.document, node_id, long_edge)
    }

    /// V4-20 · 把一份排版文档渲染为 PNG（画布检查、模板清理小图共用同一求值/编码）。
    pub(crate) fn render_layout_document_png(
        &self,
        archive: &Archive,
        document: &LayoutDocument,
        node_id: Option<u64>,
        long_edge: u32,
    ) -> Result<Vec<u8>, ServiceError> {
        validate_export_support(document)?;
        if let Some(id) = node_id {
            fn contains_frame(nodes: &[LayoutNode], id: u64) -> bool {
                nodes.iter().any(|node| {
                    (node.node_id == id && node.kind.is_frame())
                        || contains_frame(&node.children, id)
                })
            }
            if !contains_frame(&document.root.children, id) {
                return Err(ServiceError::Fault("layout_inspect.frame_missing"));
            }
        }
        let (width, height) = resolve_target_size(document, long_edge)
            .map_err(|_| ServiceError::Fault("layout_inspect.target"))?;
        if document_has_text(document) {
            self.coretext_binary()?;
        }
        // V4-20：画布候选与整幅出片共用同一题签解析与冻结字形装配。
        let (caption_texts, caption_glyphs) =
            prepare_caption_glyphs(self, document, width, height)?;
        let caption_lines: BTreeMap<u64, Vec<String>> = caption_texts
            .iter()
            .map(|entry| (entry.node_id, entry.lines.clone()))
            .collect();
        let mut source_refs = Vec::new();
        collect_source_refs(document, &mut source_refs);
        let mut glyph_refs = Vec::new();
        collect_glyph_refs(document, &caption_lines, &mut glyph_refs);
        let document_json = serde_json::to_string(document)
            .map_err(|_| ServiceError::Fault("layout_inspect.serialize"))?;
        let document_key = lumicraft_core::plan::digest(std::slice::from_ref(&document_json));
        let mut scene = freeze_scene(
            document_json,
            document_key,
            lumicraft_core::LAYOUT_ENGINE_VERSION,
            source_refs,
            glyph_refs,
        );
        scene.caption_texts = caption_texts;
        scene.caption_glyphs = caption_glyphs;
        let inputs = assemble_document_inputs(self, archive, &scene, document, width, height)?;
        let spec = LayoutExportSpec {
            width,
            height,
            format: LayoutExportFormat::Png,
            quality: lumicraft_io::output::JPEG_QUALITY,
        };
        // 任务11 · 分配前预算：整幅 f32 RGBA 缓冲计入 PreviewFrame 分项，
        // 租约覆盖求值与编码窗口；预算不足时 fail closed（不降质伪装成功）。
        let buffer_bytes = u64::from(width)
            .saturating_mul(u64::from(height))
            .saturating_mul(4)
            .saturating_mul(4);
        let lease = self.budget_lease_for_layout_scene(buffer_bytes)?;
        let bytes = export_layout_bytes(document, &inputs, &spec);
        drop(lease);
        bytes
    }

    /// V4-20 任务4 · 个人模板清理后小图：正常模板按其文档渲染；仍含照片引用的旧模板
    /// 从清理后的派生场景渲染，不带旧片或未留用内容。
    ///
    /// # Errors
    /// 无存档、模板不存在、派生或成像依赖不可用、预算不足时返回稳定错误。
    pub fn layout_template_thumbnail(
        &self,
        template_id: &str,
        long_edge: u32,
    ) -> Result<Vec<u8>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .load_layout_asset(template_id)
            .map_err(|_| ServiceError::Fault("layout.template_load"))?
            .ok_or(ServiceError::Fault("layout.template_missing"))?;
        if record.kind == crate::archive::LayoutAssetKind::Template
            && lumicraft_core::template_has_photo_refs(&record.document)
        {
            let options = lumicraft_core::cleanup_template_options(&record.document);
            let derivation = lumicraft_core::derive_template(&record.document, &options);
            derivation
                .document
                .validate()
                .map_err(|_| ServiceError::Fault("layout.template_invalid"))?;
            return self.render_layout_document_png(
                &archive,
                &derivation.document,
                None,
                long_edge,
            );
        }
        self.render_layout_document_png(&archive, &record.document, None, long_edge)
    }

    /// V4-20 任务2 · 整幅出片预检（只读）：核对目标、依赖并解析题签、字形与整幅规格。
    ///
    /// 预检按确认规格形成题签字形布局与目标尺度覆盖；等待或读取失败的字段、
    /// 缺字阻止接纳，界面可从题签解析回执查看逐字段原因。
    ///
    /// # Errors
    /// 无存档、作品不存在、目标目录不可用、格式/长边非法、节点不支持、
    /// 题签未核实或缺字时返回稳定错误。
    pub fn layout_export_plan(
        &self,
        asset_id: &str,
        target_dir: &Path,
        long_edge: u32,
        format: &str,
        base_name: &str,
    ) -> Result<LayoutExportPlan, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        let document = record.document;
        if !target_dir.is_dir() {
            return Err(ServiceError::Fault("layout_export.target_dir"));
        }
        parse_format(format)?;
        validate_export_support(&document)?;
        verify_visible_badges(self, &archive, &document.root.children)?;
        verify_visible_foregrounds(self, &archive, &document.root.children)?;
        let (width, height) = resolve_target_size(&document, long_edge)
            .map_err(|_| ServiceError::Fault("layout_export.target"))?;
        let (caption_texts, _) = prepare_caption_glyphs(self, &document, width, height)?;
        let caption_lines: BTreeMap<u64, Vec<String>> = caption_texts
            .iter()
            .map(|entry| (entry.node_id, entry.lines.clone()))
            .collect();
        plan_layout_export_resolved(
            &document,
            target_dir,
            long_edge,
            format,
            base_name,
            &caption_lines,
        )
    }

    /// V3-27：预检并冻结整幅出片；返回已持久化工作票（未写文件）。
    ///
    /// # Errors
    /// 无存档、作品不存在、目标目录不可用、规格非法、节点类型暂不支持或字形装配器不可用时返回稳定错误。
    pub fn layout_export_freeze(
        &self,
        asset_id: &str,
        target_dir: &Path,
        long_edge: u32,
        format: &str,
        base_name: &str,
    ) -> Result<LayoutTicket, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let record = archive
            .load_layout_asset(asset_id)
            .map_err(|_| ServiceError::Fault("layout.open"))?
            .ok_or(ServiceError::Fault("layout.missing"))?;
        if !target_dir.is_dir() {
            return Err(ServiceError::Fault("layout_export.target_dir"));
        }
        parse_format(format)?;
        validate_export_support(&record.document)?;
        verify_visible_badges(self, &archive, &record.document.root.children)?;
        verify_visible_foregrounds(self, &archive, &record.document.root.children)?;
        let (width, height) = resolve_target_size(&record.document, long_edge)
            .map_err(|_| ServiceError::Fault("layout_export.target"))?;
        let (caption_texts, caption_glyphs) =
            prepare_caption_glyphs(self, &record.document, width, height)?;
        let caption_lines: BTreeMap<u64, Vec<String>> = caption_texts
            .iter()
            .map(|entry| (entry.node_id, entry.lines.clone()))
            .collect();
        let plan = plan_layout_export_resolved(
            &record.document,
            target_dir,
            long_edge,
            format,
            base_name,
            &caption_lines,
        )?;
        if document_has_text(&record.document) {
            self.coretext_binary()?;
        }
        let document_json = serde_json::to_string(&record.document)
            .map_err(|_| ServiceError::Fault("layout_export.serialize"))?;
        let document_key = lumicraft_core::plan::digest(std::slice::from_ref(&document_json));
        let batch_id = new_layout_ticket_id();
        let mut scene = freeze_scene(
            document_json,
            document_key,
            lumicraft_core::LAYOUT_ENGINE_VERSION,
            plan.source_refs.clone(),
            plan.glyph_refs.clone(),
        );
        scene.caption_texts = caption_texts;
        scene.caption_glyphs = caption_glyphs;
        let row = LayoutTicketRow {
            row_id: format!("{batch_id}:r1"),
            index: 0,
            ordinal: 1,
            x: 0,
            y: 0,
            width: plan.width,
            height: plan.height,
            file_name: plan.file_name.clone(),
            format: plan.format.clone(),
            state: RowState::Pending,
            bytes: None,
            reason: None,
            attempt: 0,
            sha256: None,
        };
        let ticket = LayoutTicket {
            batch_id,
            target_dir: target_dir.to_string_lossy().to_string(),
            scene,
            rows: vec![row],
            stopped: false,
            frozen_revision: record.revision,
        };
        persist(&archive, &ticket, None)?;
        let _ = self.remember_export_directory(target_dir);
        Ok(ticket)
    }

    /// V3-27：执行整幅出片票：先按冻结摘要核对已写出文件（已发布行仅补结算），
    /// 再逐行装配、求值、编码并无覆盖发布未完成行。
    ///
    /// # Errors
    /// 无存档、票不存在或票内冻结文档损坏时返回稳定错误；单行失败只标该行原因并继续其余行。
    pub fn layout_export_run(&self, batch_id: &str) -> Result<LayoutTicket, ServiceError> {
        let _guard = lock(&self.layout_export_lock)?;
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        // V4-02：统一迁移判断；暂停的迁移批次不写票、不写旧目录、不派工。
        let access = migration::access(&archive, "layout", batch_id)?;
        let authorized = match &access {
            MigrationAccess::Paused(reason) => return Err(ServiceError::Fault(reason)),
            MigrationAccess::Ordinary => None,
            MigrationAccess::Authorized(batch) => Some(batch.clone()),
        };
        let expected_generation = authorized.as_ref().map(|batch| batch.generation);
        let mut ticket = archive
            .load_layout_ticket(batch_id)
            .map_err(|_| ServiceError::Fault("layout_ticket.load"))?
            .ok_or(ServiceError::Fault("layout_ticket.missing"))?;
        let target_dir = PathBuf::from(&ticket.target_dir);
        let document: LayoutDocument = serde_json::from_str(&ticket.scene.document_json)
            .map_err(|_| ServiceError::Fault("layout_export.document_corrupt"))?;
        reconcile_rows(&mut ticket, &target_dir);
        persist(&archive, &ticket, expected_generation)?;
        if ticket.stopped {
            return Ok(ticket);
        }
        for index in 0..ticket.rows.len() {
            let runnable = matches!(
                ticket.rows[index].state,
                RowState::Pending | RowState::Failed | RowState::NotRun
            );
            if !runnable {
                continue;
            }
            let authorized_target = if let Some(batch) = &authorized {
                // 只执行已确认的行，并按确认计划的实际目标与文件名发布；未授权行保持原状态。
                let Some(row) = migration::row_authorized(batch, &ticket.rows[index].row_id) else {
                    continue;
                };
                let Some(planned_target) = row.planned_target.clone() else {
                    continue;
                };
                let Some(dir_identity) = batch.dir_identity.clone() else {
                    continue;
                };
                let expected_file = row.planned_file_name.clone().unwrap_or_default();
                if ticket.rows[index].file_name != expected_file {
                    continue;
                }
                Some((
                    batch.generation,
                    PathBuf::from(planned_target),
                    dir_identity,
                ))
            } else {
                None
            };
            execute_row(
                self,
                &archive,
                &mut ticket,
                &document,
                index,
                authorized_target.as_ref(),
            )?;
        }
        persist(&archive, &ticket, expected_generation)?;
        Ok(ticket)
    }

    /// V3-27：重开后核对整幅出片票（只读文件摘要并补结算，不渲染、不写文件）。
    ///
    /// V4-02：暂停的迁移批次只返回内存核对视图，不写回票；已确认批次按捕获代次写回，
    /// 晚到的核对（确认已推进代次）被拒绝，不覆盖后续确认。
    ///
    /// # Errors
    /// 无存档、票不存在、票内冻结文档损坏或核对结果已过时。
    pub fn layout_export_reconcile(&self, batch_id: &str) -> Result<LayoutTicket, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let access = migration::access(&archive, "layout", batch_id)?;
        let mut ticket = archive
            .load_layout_ticket(batch_id)
            .map_err(|_| ServiceError::Fault("layout_ticket.load"))?
            .ok_or(ServiceError::Fault("layout_ticket.missing"))?;
        let target_dir = PathBuf::from(&ticket.target_dir);
        reconcile_rows(&mut ticket, &target_dir);
        match access {
            MigrationAccess::Paused(_) => return Ok(ticket),
            MigrationAccess::Ordinary => persist(&archive, &ticket, None)?,
            MigrationAccess::Authorized(batch) => {
                let hook = self
                    .layout_reconcile_hook
                    .lock()
                    .ok()
                    .and_then(|slot| slot.clone());
                if let Some(hook) = hook {
                    (hook.0)();
                }
                persist(&archive, &ticket, Some(batch.generation))?;
            }
        }
        Ok(ticket)
    }
}

/// 核对已写出文件：只有冻结摘要与文件内容一致才认定已发布；不改动、不覆盖任何既有文件。
fn reconcile_rows(ticket: &mut LayoutTicket, target_dir: &Path) {
    for row in &mut ticket.rows {
        let Some(expected) = row.sha256.clone() else {
            continue;
        };
        let path = target_dir.join(&row.file_name);
        let meta = std::fs::metadata(&path)
            .ok()
            .filter(std::fs::Metadata::is_file);
        match row.state {
            RowState::Published => {
                let intact =
                    meta.is_some() && file_sha256(&path).as_deref() == Some(expected.as_str());
                if !intact {
                    row.state = RowState::NeedsReconcile;
                    row.reason = Some("layout_export.file_changed".to_string());
                }
            }
            RowState::Running => match meta {
                Some(info) if file_sha256(&path).as_deref() == Some(expected.as_str()) => {
                    row.state = RowState::Published;
                    row.bytes = Some(info.len());
                    row.reason = None;
                }
                Some(_) => {
                    row.state = RowState::Failed;
                    row.reason = Some("layout_export.file_mismatch".to_string());
                }
                None => {
                    // 发布意图已持久、文件尚未写出：回到可续，按冻结行重渲后发布。
                    row.state = RowState::Pending;
                    row.reason = None;
                }
            },
            _ => {}
        }
    }
}

/// 解析排版照片绑定对应的当前来源：版本身份（`variant_id` + 内容身份）优先，
/// 恢复重绑后仍各自定位原照片与版本；旧绑定无版本身份时才按摘要唯一路径解析。
/// 同摘要的多条路径不能替代照片身份，身份不完整的行明确受阻。
fn resolve_layout_source(
    archive: &Archive,
    binding: &lumicraft_core::PhotoBinding,
) -> Result<SourceBinding, ServiceError> {
    if !binding.variant_id.is_empty()
        && let Some(source) = archive
            .binding_for_variant(&binding.variant_id, &binding.content_id)
            .map_err(|_| ServiceError::Fault("layout_export.archive"))?
    {
        return Ok(source);
    }
    archive
        .binding_by_sha(&binding.content_id)
        .map_err(|_| ServiceError::Fault("layout_export.archive"))?
        .ok_or(ServiceError::Fault("layout_export.source_missing"))
}

fn check_node_dependencies(
    service: &EditorService,
    archive: &Archive,
    scene: &crate::layout_ticket::FrozenScene,
    nodes: &[LayoutNode],
) -> Result<(), ServiceError> {
    for node in nodes {
        if !node.visible {
            continue;
        }
        match &node.kind {
            LayoutNodeKind::Group | LayoutNodeKind::Root => {
                check_node_dependencies(service, archive, scene, &node.children)?;
            }
            LayoutNodeKind::Frame { binding, .. } => {
                let Some(binding) = binding else {
                    continue;
                };
                let source = resolve_layout_source(archive, binding)?;
                let prepared =
                    service.prepare_source_expected(&source.canonical_path, Some(&source))?;
                let extent = prepared.info.effective_size;
                if !binding.input_interpretation.is_empty()
                    && binding.input_interpretation != format!("{}:{}", extent.0, extent.1)
                {
                    return Err(ServiceError::Fault("layout_export.source_changed"));
                }
                let kind = prepared.info.source_kind;
                let document =
                    load_frozen_binding_document(archive, &source, binding, kind, extent)?;
                document
                    .validate(extent, kind)
                    .map_err(|_| ServiceError::Fault("layout_export.binding_invalid"))?;
                if !binding.imaging_deps.is_empty()
                    && lumicraft_core::plan::digest(&document.canonical_parts())
                        != binding.imaging_deps
                {
                    return Err(ServiceError::Fault("layout_export.binding_mismatch"));
                }
                let (crop_w, crop_h) = crate::layout_flow::effective_crop_size(&document, extent);
                if crop_w != binding.crop_width || crop_h != binding.crop_height {
                    return Err(ServiceError::Fault("layout_export.binding_size"));
                }
            }
            LayoutNodeKind::Text(text) => {
                let expected_ref = glyph_ref(node.node_id, text, &node.transform);
                if !scene
                    .object_refs
                    .iter()
                    .any(|reference| reference == &expected_ref)
                {
                    return Err(ServiceError::Fault("layout_export.glyph_changed"));
                }
                let _ = service.coretext_binary()?;
            }
            LayoutNodeKind::Shape(_) => {}
            LayoutNodeKind::Caption(caption) => {
                // V4-20：只核对冻结的题签文字与字形（续跑不再读来源 EXIF 或重排）；
                // 只供题签取字的隐藏框不在遍历内，无需再次读取。
                verify_frozen_caption(scene, node, caption)?;
            }
            LayoutNodeKind::Badge(badge) => {
                // 已接纳任务固定该对象的受管素材引用：缺失指出节点，同对象恢复后重试。
                load_badge_asset(service, archive, badge)?;
            }
            LayoutNodeKind::Foreground(fg) => {
                // V4-20 任务9：前景按自己冻结的照片修法与覆盖求值；失联覆盖指出该层。
                foreground_photo_asset(service, archive, node.node_id, fg)?;
            }
        }
    }
    Ok(())
}

fn mark_needs_reconcile(ticket: &mut LayoutTicket, index: usize, reason: &str) {
    let row = &mut ticket.rows[index];
    row.state = RowState::NeedsReconcile;
    row.reason = Some(reason.to_string());
}

/// V4-02：相对已授权目录句柄的原子无覆盖发布：暂存、链接与清理只用同一句柄，
/// 目标已存在（即使同内容）或目录被替换时停住，只删除本次尝试自有文件。
fn publish_relative_no_overwrite(
    handle: &lumicraft_io::dir_fs::DirHandle,
    file_name: &str,
    bytes: &[u8],
    expected_sha: &str,
    token: &str,
) -> Result<u64, &'static str> {
    if !handle.still_resolves() {
        return Err("migration.target_changed");
    }
    if handle.exists(file_name).unwrap_or(true) {
        return Err("migration.target_exists");
    }
    let temp_name = format!(".lc-mig-{token}-{file_name}");
    let _ = handle.unlink(&temp_name);
    let mut file = handle
        .create_new(&temp_name)
        .map_err(|_| "layout_export.io")?;
    if file.write_all(bytes).is_err() || file.sync_all().is_err() {
        let _ = handle.unlink(&temp_name);
        return Err("layout_export.io");
    }
    drop(file);
    let mut temp_bytes = Vec::new();
    let Ok(mut reader) = handle.open_read(&temp_name) else {
        let _ = handle.unlink(&temp_name);
        return Err("layout_export.io");
    };
    if std::io::Read::read_to_end(&mut reader, &mut temp_bytes).is_err()
        || sha256_hex(&temp_bytes) != expected_sha.to_ascii_lowercase()
    {
        let _ = handle.unlink(&temp_name);
        return Err("layout_export.publish_digest");
    }
    match handle.link_exclusive(&temp_name, file_name) {
        Ok(()) => {
            let _ = handle.unlink(&temp_name);
            let _ = handle.sync();
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = handle.unlink(&temp_name);
            return Err("migration.target_exists");
        }
        Err(_) => {
            let _ = handle.unlink(&temp_name);
            return Err("layout_export.io");
        }
    }
    let mut final_bytes = Vec::new();
    let Ok(mut reader) = handle.open_read(file_name) else {
        let _ = handle.unlink(file_name);
        return Err("layout_export.publish_verify");
    };
    if std::io::Read::read_to_end(&mut reader, &mut final_bytes).is_err()
        || sha256_hex(&final_bytes) != expected_sha.to_ascii_lowercase()
    {
        let _ = handle.unlink(file_name);
        return Err("layout_export.publish_verify");
    }
    u64::try_from(final_bytes.len()).map_err(|_| "layout_export.publish_verify")
}

#[allow(
    clippy::too_many_lines,
    reason = "迁移授权行与普通行共用渲染，发布分别走目录句柄或普通路径"
)]
fn execute_row(
    service: &EditorService,
    archive: &Archive,
    ticket: &mut LayoutTicket,
    document: &LayoutDocument,
    index: usize,
    authorized_target: Option<&(u64, PathBuf, String)>,
) -> Result<(), ServiceError> {
    let row = ticket.rows[index].clone();
    let target_path = authorized_target.map_or_else(
        || PathBuf::from(&ticket.target_dir).join(&row.file_name),
        |(_, path, _)| path.clone(),
    );
    let expected_generation = authorized_target.map(|(generation, _, _)| *generation);
    let bytes = match render_row(service, archive, &ticket.scene, document, &row) {
        Ok(bytes) => bytes,
        Err(error) => {
            mark_failed(ticket, index, &error.stable_code());
            persist(archive, ticket, expected_generation)?;
            return Ok(());
        }
    };
    let actual_sha = sha256_hex(&bytes);
    if let Some(expected) = &row.sha256
        && !expected.eq_ignore_ascii_case(&actual_sha)
    {
        // 冻结行重算摘要与原预期不符：不发布、不覆盖，留给用户核对。
        mark_failed(ticket, index, "layout_export.render_changed");
        persist(archive, ticket, expected_generation)?;
        return Ok(());
    }
    let mut authorized_handle = None;
    if let Some((generation, _, dir_identity)) = authorized_target {
        // 领取时复核恢复身份与行计划：代次变化、暂停或授权失效则停住本行且不写盘。
        migration::ensure_row_authorized(
            archive,
            "layout",
            &ticket.batch_id,
            &row.row_id,
            *generation,
        )?;
        let parent = target_path
            .parent()
            .ok_or(ServiceError::Fault("migration.target_dir"))?;
        let file_name = target_path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or(ServiceError::Fault("migration.target_file"))?;
        let opened = lumicraft_io::dir_fs::DirHandle::open(parent);
        let valid = opened.as_ref().is_ok_and(|handle| {
            handle.identity().as_string() == *dir_identity && handle.still_resolves()
        });
        if !valid {
            // 目录被替换或身份不符：受影响行停住并等待重新核对。
            mark_needs_reconcile(ticket, index, "migration.target_changed");
            let _ = migration::mark_row_requires_replan(
                archive,
                "layout",
                &ticket.batch_id,
                &row.row_id,
                "migration.target_changed",
            );
            persist(archive, ticket, expected_generation)?;
            return Ok(());
        }
        let opened = opened.map_err(|_| ServiceError::Fault("migration.target_changed"))?;
        if opened.exists(file_name).unwrap_or(true) {
            // 确认后出现同名文件（即使同内容）：不覆盖、不复用，停住等待重新核对。
            mark_needs_reconcile(ticket, index, "migration.target_exists");
            let _ = migration::mark_row_requires_replan(
                archive,
                "layout",
                &ticket.batch_id,
                &row.row_id,
                "migration.target_exists",
            );
            persist(archive, ticket, expected_generation)?;
            return Ok(());
        }
        authorized_handle = Some(opened);
    }
    // 写盘前先持久化发布意图与预期摘要：中断后重开可按行身份核对文件。
    {
        let intent = &mut ticket.rows[index];
        intent.state = RowState::Running;
        intent.attempt += 1;
        intent.reason = None;
        intent.sha256 = Some(actual_sha.clone());
    }
    persist(archive, ticket, expected_generation)?;
    if let (Some(handle), Some((generation, _, _))) =
        (authorized_handle.as_ref(), authorized_target)
    {
        let file_name = target_path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("layout");
        let token = format!(
            "{}-{}",
            row.row_id.replace([':', '/'], "_"),
            ticket.rows[index].attempt
        );
        match publish_relative_no_overwrite(handle, file_name, &bytes, &actual_sha, &token) {
            Ok(bytes_written) => {
                let settled = &mut ticket.rows[index];
                settled.state = RowState::Published;
                settled.bytes = Some(bytes_written);
                settled.reason = None;
                persist(archive, ticket, expected_generation)?;
            }
            Err(code) => {
                if code == "migration.target_exists" || code == "migration.target_changed" {
                    mark_needs_reconcile(ticket, index, code);
                    let _ = migration::mark_row_requires_replan(
                        archive,
                        "layout",
                        &ticket.batch_id,
                        &row.row_id,
                        code,
                    );
                } else {
                    mark_failed(ticket, index, code);
                }
                persist(archive, ticket, expected_generation)?;
            }
        }
        let _ = generation;
        return Ok(());
    }
    match publish_no_overwrite(&target_path, &bytes, &actual_sha) {
        Ok(bytes_written) => {
            let settled = &mut ticket.rows[index];
            settled.state = RowState::Published;
            settled.bytes = Some(bytes_written);
            settled.reason = None;
            persist(archive, ticket, expected_generation)?;
        }
        Err(code) => {
            mark_failed(ticket, index, &code);
            persist(archive, ticket, expected_generation)?;
        }
    }
    Ok(())
}

fn render_row(
    service: &EditorService,
    archive: &Archive,
    scene: &FrozenScene,
    document: &LayoutDocument,
    row: &LayoutTicketRow,
) -> Result<Vec<u8>, ServiceError> {
    let format = parse_format(&row.format)?;
    let spec = LayoutExportSpec {
        width: row.width,
        height: row.height,
        format: format.encoder(),
        quality: lumicraft_io::output::JPEG_QUALITY,
    };
    let inputs =
        assemble_document_inputs(service, archive, scene, document, row.width, row.height)?;
    export_layout_bytes(document, &inputs, &spec)
}

fn assemble_document_inputs(
    service: &EditorService,
    archive: &Archive,
    scene: &FrozenScene,
    document: &LayoutDocument,
    target_w: u32,
    target_h: u32,
) -> Result<LayoutInputs, ServiceError> {
    let scale_x = f64::from(target_w) / f64::from(document.canvas_width.max(1));
    let scale_y = f64::from(target_h) / f64::from(document.canvas_height.max(1));
    let mut inputs = LayoutInputs::default();
    collect_node_inputs(
        service,
        archive,
        scene,
        &document.root.children,
        scale_x,
        scale_y,
        &mut inputs,
    )?;
    // V4-19 任务14 · 延展背景仍需装配指定框的照片，即使该框本身隐藏。
    if let lumicraft_core::CanvasBackground::Extend { frame_id, .. } = &document.background {
        let Some(node) = find_document_node(&document.root, *frame_id) else {
            return Err(ServiceError::Fault("layout_export.extend_missing"));
        };
        if !node.visible
            && let LayoutNodeKind::Frame {
                binding: Some(binding),
                mask,
                ..
            } = &node.kind
        {
            if mask.is_some() {
                return Err(ServiceError::Fault("layout_export.mask_unsupported"));
            }
            let asset = frame_asset(service, archive, node.node_id, binding)?;
            inputs.assets.push(asset);
        }
    }
    Ok(inputs)
}

/// 按 ID 在整棵树内找节点（只读）。
pub(crate) fn find_document_node(root: &LayoutNode, id: u64) -> Option<&LayoutNode> {
    if root.node_id == id {
        return Some(root);
    }
    for child in &root.children {
        if let Some(found) = find_document_node(child, id) {
            return Some(found);
        }
    }
    None
}

fn collect_node_inputs(
    service: &EditorService,
    archive: &Archive,
    scene: &FrozenScene,
    nodes: &[LayoutNode],
    scale_x: f64,
    scale_y: f64,
    inputs: &mut LayoutInputs,
) -> Result<(), ServiceError> {
    for node in nodes {
        if !node.visible {
            continue;
        }
        match &node.kind {
            LayoutNodeKind::Group | LayoutNodeKind::Root => {
                collect_node_inputs(
                    service,
                    archive,
                    scene,
                    &node.children,
                    scale_x,
                    scale_y,
                    inputs,
                )?;
            }
            LayoutNodeKind::Frame { binding, mask, .. } => {
                let Some(binding) = binding else {
                    continue;
                };
                // 可见框的旧布局蒙版不可同源装配：fail closed。
                if mask.is_some() {
                    return Err(ServiceError::Fault("layout_export.mask_unsupported"));
                }
                let asset = frame_asset(service, archive, node.node_id, binding)?;
                inputs.assets.push(asset);
            }
            LayoutNodeKind::Text(text) => {
                let asset = text_asset(
                    service,
                    scene,
                    node.node_id,
                    text,
                    &node.transform,
                    scale_x,
                    scale_y,
                )?;
                inputs.assets.push(asset);
            }
            LayoutNodeKind::Shape(shape) => {
                inputs.assets.push(shape_asset(
                    node.node_id,
                    shape,
                    &node.transform,
                    scale_x,
                    scale_y,
                ));
            }
            LayoutNodeKind::Caption(caption) => {
                let glyph = verify_frozen_caption(scene, node, caption)?;
                let lines = scene
                    .caption_texts
                    .iter()
                    .find(|entry| entry.node_id == node.node_id)
                    .ok_or(ServiceError::Fault("layout_export.caption_frozen_missing"))?;
                let text = caption.style.text_content(lines.lines.clone());
                inputs
                    .assets
                    .push(caption_asset(node.node_id, &text, glyph)?);
            }
            LayoutNodeKind::Badge(badge) => {
                let raw = load_badge_asset(service, archive, badge)?;
                inputs.assets.push(LayoutNodeAsset {
                    node_id: node.node_id,
                    width: raw.width,
                    height: raw.height,
                    samples: raw.rgba.to_vec(),
                });
            }
            LayoutNodeKind::Foreground(fg) => {
                inputs
                    .assets
                    .push(foreground_photo_asset(service, archive, node.node_id, fg)?);
            }
        }
    }
    Ok(())
}

/// V4-20 · 按受管素材引用装配本机标识：定位受管对象、解码样点并核对内容身份。
fn load_badge_asset(
    service: &EditorService,
    archive: &Archive,
    badge: &lumicraft_core::BadgeContent,
) -> Result<crate::compositing::RawLayerAsset, ServiceError> {
    use crate::compositing::CompositionAssetProvider as _;
    let root = service
        .snapshot_data_root(archive)
        .ok_or(ServiceError::Fault("layout_export.badge_root"))?;
    let provider = crate::composition_asset::LocalFileCompositionProvider::new(
        &root,
        service.budget().clone(),
    );
    let asset = &badge.asset;
    let raw = provider
        .load(0, &asset.content_id, &asset.builtin, &asset.locator)
        .map_err(map_badge_error)?;
    if raw.width != asset.width
        || raw.height != asset.height
        || raw.interpretation != asset.interpretation
        || raw.operator_version != asset.operator_version
    {
        return Err(ServiceError::Fault("layout_export.badge_mismatch"));
    }
    Ok(raw)
}

/// V4-20 · 预检/冻结前核对全部可见本机标识素材在位且内容身份一致。
fn verify_visible_badges(
    service: &EditorService,
    archive: &Archive,
    nodes: &[LayoutNode],
) -> Result<(), ServiceError> {
    for node in nodes {
        if !node.visible {
            continue;
        }
        match &node.kind {
            LayoutNodeKind::Group | LayoutNodeKind::Root => {
                verify_visible_badges(service, archive, &node.children)?;
            }
            LayoutNodeKind::Badge(badge) => {
                load_badge_asset(service, archive, badge)?;
            }
            _ => {}
        }
    }
    Ok(())
}

fn map_badge_error(error: ServiceError) -> ServiceError {
    match error {
        ServiceError::External(ref code) if code.contains("content_mismatch") => {
            ServiceError::Fault("layout_export.badge_mismatch")
        }
        ServiceError::External(_) => ServiceError::Fault("layout_export.badge_missing"),
        other => other,
    }
}

/// 核对冻结题签的文字与字形身份，返回冻结字形；缺失或身份不符时 fail closed。
fn verify_frozen_caption<'a>(
    scene: &'a FrozenScene,
    node: &LayoutNode,
    caption: &lumicraft_core::Caption,
) -> Result<&'a FrozenCaptionGlyph, ServiceError> {
    let frozen_text = scene
        .caption_texts
        .iter()
        .find(|entry| entry.node_id == node.node_id)
        .ok_or(ServiceError::Fault("layout_export.caption_frozen_missing"))?;
    let frozen_glyph = scene
        .caption_glyphs
        .iter()
        .find(|entry| entry.node_id == node.node_id)
        .ok_or(ServiceError::Fault("layout_export.caption_frozen_missing"))?;
    let text = caption.style.text_content(frozen_text.lines.clone());
    let expected = glyph_ref(node.node_id, &text, &node.transform);
    if expected != frozen_text.glyph_ref
        || expected != frozen_glyph.glyph_ref
        || frozen_glyph.missing_glyphs > 0
    {
        return Err(ServiceError::Fault("layout_export.glyph_changed"));
    }
    Ok(frozen_glyph)
}

/// 由冻结题签覆盖率形成节点素材（颜色取题签样式，透明度取覆盖率）。
fn caption_asset(
    node_id: u64,
    text: &TextContent,
    glyph: &FrozenCaptionGlyph,
) -> Result<LayoutNodeAsset, ServiceError> {
    let coverage = base64::engine::general_purpose::STANDARD
        .decode(&glyph.coverage_base64)
        .map_err(|_| ServiceError::Fault("layout_export.caption_frozen_missing"))?;
    if glyph.width == 0
        || glyph.height == 0
        || coverage.len() != glyph.width as usize * glyph.height as usize
    {
        return Err(ServiceError::Fault("layout_export.caption_frozen_missing"));
    }
    let inverse = 1.0_f32 / 255.0;
    let mut samples = Vec::with_capacity(coverage.len() * 4);
    for value in &coverage {
        let alpha = f32::from(*value) * inverse;
        samples.extend_from_slice(&[text.color.r, text.color.g, text.color.b, alpha]);
    }
    Ok(LayoutNodeAsset {
        node_id,
        width: glyph.width,
        height: glyph.height,
        samples,
    })
}

/// 可见题签的解析任务：节点、文字样式与字形身份。
struct CaptionTask {
    node_id: u64,
    text: TextContent,
    transform: FrameTransform,
    glyph_ref: String,
}

/// 解析全部可见题签（按来源框绑定读实际 EXIF，应用覆盖/隐藏/缺失策略）。
fn resolve_visible_captions(
    service: &EditorService,
    document: &LayoutDocument,
) -> Result<Vec<CaptionTask>, ServiceError> {
    fn walk(
        service: &EditorService,
        document: &LayoutDocument,
        nodes: &[LayoutNode],
        out: &mut Vec<CaptionTask>,
    ) -> Result<(), ServiceError> {
        for node in nodes {
            if !node.visible {
                continue;
            }
            match &node.kind {
                LayoutNodeKind::Group | LayoutNodeKind::Root => {
                    walk(service, document, &node.children, out)?;
                }
                LayoutNodeKind::Caption(caption) => {
                    let binding = find_document_node(&document.root, caption.source_frame_id)
                        .and_then(|frame| match &frame.kind {
                            LayoutNodeKind::Frame { binding, .. } => binding.clone(),
                            _ => None,
                        });
                    let (_, states) = service.caption_binding_states(binding.as_ref());
                    let content_id = binding
                        .as_ref()
                        .map_or_else(String::new, |b| b.content_id.clone());
                    let resolver =
                        crate::layout_caption::resolver_from_states(&content_id, &states);
                    let pre = crate::layout_caption::freeze_caption(
                        caption,
                        &resolver,
                        caption.missing.placeholder(),
                    );
                    if !pre.can_accept {
                        return Err(ServiceError::Fault("layout_export.caption_unverified"));
                    }
                    let line = crate::layout_caption::render_caption_line(
                        &pre,
                        crate::layout_caption::CAPTION_SEPARATOR,
                    );
                    let text = caption.style.text_content(vec![line]);
                    let glyph_ref = glyph_ref(node.node_id, &text, &node.transform);
                    out.push(CaptionTask {
                        node_id: node.node_id,
                        text,
                        transform: node.transform,
                        glyph_ref,
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(service, document, &document.root.children, &mut out)?;
    Ok(out)
}

/// V4-20 · 预检/冻结题签字形：按确认规格装配布局记录并在目标尺度光栅化覆盖。
fn prepare_caption_glyphs(
    service: &EditorService,
    document: &LayoutDocument,
    target_w: u32,
    target_h: u32,
) -> Result<(Vec<FrozenCaptionText>, Vec<FrozenCaptionGlyph>), ServiceError> {
    let tasks = resolve_visible_captions(service, document)?;
    if tasks.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let binary = service.coretext_binary()?;
    let scale = (f64::from(target_w) / f64::from(document.canvas_width.max(1)))
        .midpoint(f64::from(target_h) / f64::from(document.canvas_height.max(1)));
    let assembler = CoreTextAssembler::new(binary);
    let mut texts = Vec::with_capacity(tasks.len());
    let mut glyphs = Vec::with_capacity(tasks.len());
    for task in tasks {
        let layout = assembler.assemble_process(&GlyphAssembleRequest::from_text(
            &task.text,
            task.transform.width.max(1),
        ))?;
        if layout.missing_glyphs > 0 {
            return Err(ServiceError::Fault("layout_export.caption_glyph_missing"));
        }
        let request = GlyphRasterRequest::from_text(
            &task.text,
            task.transform.width.max(1),
            task.transform.height.max(1),
            scale,
        );
        let seq = GLYPH_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = std::env::temp_dir().join(format!(
            "lc-v420-caption-{}-{seq}.raster",
            std::process::id()
        ));
        let raster = assembler.rasterize(&request, &tmp)?;
        let _ = std::fs::remove_file(&tmp);
        let layout_json = serde_json::to_string(&layout)
            .map_err(|_| ServiceError::Fault("layout_export.serialize"))?;
        texts.push(FrozenCaptionText {
            node_id: task.node_id,
            lines: task.text.lines.clone(),
            glyph_ref: task.glyph_ref.clone(),
        });
        glyphs.push(FrozenCaptionGlyph {
            node_id: task.node_id,
            glyph_ref: task.glyph_ref,
            layout_json,
            fonts: layout.fonts_used(),
            missing_glyphs: layout.missing_glyphs,
            width: raster.width,
            height: raster.height,
            coverage_base64: base64::engine::general_purpose::STANDARD.encode(&raster.coverage),
        });
    }
    Ok((texts, glyphs))
}

// 按冻结照片绑定取回该修订的确认文档：实现移至 crate::layout_flow，
// 单放、网格填格与整幅装配共用同一解析口径（本文件经顶部 use 引入）。
fn pack_working_rgba(image: &lumicraft_core::WorkingImage) -> Vec<f32> {
    let width = image.width() as usize;
    let height = image.height() as usize;
    let stride = image.stride();
    let data = image.data();
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        let start = y * stride;
        out.extend_from_slice(&data[start..start + width * 4]);
    }
    out
}

/// 已渲染并核验的照片绑定：裁后照片素材、确认文档、构图几何、源尺寸与显影键。
struct RenderedBindingPhoto {
    asset: LayoutNodeAsset,
    document: lumicraft_core::EditDocument,
    geometry: lumicraft_core::FrameGeometry,
    extent: (u32, u32),
    develop_key: String,
}

/// 按确切照片绑定核验来源、确认文档与网格，并把裁后照片渲染为求值素材。
fn render_binding_photo(
    service: &EditorService,
    archive: &Archive,
    node_id: u64,
    binding: &lumicraft_core::PhotoBinding,
) -> Result<RenderedBindingPhoto, ServiceError> {
    let source = resolve_layout_source(archive, binding)?;
    let mut prepared = service.prepare_source_expected(&source.canonical_path, Some(&source))?;
    let extent = prepared.info.effective_size;
    if !binding.input_interpretation.is_empty()
        && binding.input_interpretation != format!("{}:{}", extent.0, extent.1)
    {
        return Err(ServiceError::Fault("layout_export.source_changed"));
    }
    let kind = prepared.info.source_kind;
    let document = load_frozen_binding_document(archive, &source, binding, kind, extent)?;
    document
        .validate(extent, kind)
        .map_err(|_| ServiceError::Fault("layout_export.binding_invalid"))?;
    if !binding.imaging_deps.is_empty()
        && lumicraft_core::plan::digest(&document.canonical_parts()) != binding.imaging_deps
    {
        return Err(ServiceError::Fault("layout_export.binding_mismatch"));
    }
    let (crop_w, crop_h) = crate::layout_flow::effective_crop_size(&document, extent);
    if crop_w != binding.crop_width || crop_h != binding.crop_height {
        return Err(ServiceError::Fault("layout_export.binding_size"));
    }
    let geometry = lumicraft_core::FrameGeometry::new_extras(
        lumicraft_core::Extent::new(extent.0, extent.1),
        document.framing,
        document.crop,
        document.frame_extras.clone(),
    )
    .map_err(|_| ServiceError::Fault("layout_export.binding_invalid"))?;
    let develop_key = lumicraft_io::snapshot_with_document(
        prepared.session.source(),
        &document,
        binding.revision,
    )
    .develop_key();
    let session = std::sync::Arc::get_mut(&mut prepared.session)
        .ok_or(ServiceError::Fault("layout_export.session_shared"))?;
    session.set_input_profile(document.input_profile);
    let image =
        service.render_document_linear(session, &document, binding.revision, RenderTarget::Full)?;
    if image.width() != crop_w || image.height() != crop_h {
        return Err(ServiceError::Fault("layout_export.render_size"));
    }
    let samples = pack_working_rgba(&image);
    Ok(RenderedBindingPhoto {
        asset: LayoutNodeAsset {
            node_id,
            width: crop_w,
            height: crop_h,
            samples,
        },
        document,
        geometry,
        extent,
        develop_key,
    })
}

fn frame_asset(
    service: &EditorService,
    archive: &Archive,
    node_id: u64,
    binding: &lumicraft_core::PhotoBinding,
) -> Result<LayoutNodeAsset, ServiceError> {
    Ok(render_binding_photo(service, archive, node_id, binding)?.asset)
}

/// V4-20 任务9 · 装配跨格前景：按自己冻结的照片修法渲染裁后照片，并把确认覆盖
/// （已确认主体自动区含反选/手修，或离线手绘蒙版）映射到裁后网格后乘入透明度。
fn foreground_photo_asset(
    service: &EditorService,
    archive: &Archive,
    node_id: u64,
    fg: &lumicraft_core::ForegroundContent,
) -> Result<LayoutNodeAsset, ServiceError> {
    use lumicraft_core::RegionGeometry;
    let binding = fg.binding.as_ref().ok_or(ServiceError::Fault(
        "layout_export.foreground_binding_missing",
    ))?;
    if !fg.mask.is_filled() {
        return Err(ServiceError::Fault(
            "layout_export.foreground_mask_unverified",
        ));
    }
    let rendered = render_binding_photo(service, archive, node_id, binding)?;
    let geometry_id = rendered.geometry.composition_id();
    let mut mapped = if let Some(rest) = fg.mask.object_id.strip_prefix("brush:") {
        let region_id: u32 = rest
            .parse()
            .map_err(|_| ServiceError::Fault("layout_export.foreground_mask_mismatch"))?;
        let region = rendered
            .document
            .local_regions
            .iter()
            .find(|region| region.id == region_id)
            .ok_or(ServiceError::Fault("layout_export.foreground_mask_missing"))?;
        if !region.enabled {
            return Err(ServiceError::Fault(
                "layout_export.foreground_mask_mismatch",
            ));
        }
        let RegionGeometry::Brush { strokes } = &region.geometry else {
            return Err(ServiceError::Fault(
                "layout_export.foreground_mask_mismatch",
            ));
        };
        if strokes.is_empty() {
            return Err(ServiceError::Fault(
                "layout_export.foreground_mask_mismatch",
            ));
        }
        let (expected_object, expected_content) =
            lumicraft_core::brush_mask_identity(&geometry_id, region.id, strokes);
        if fg.mask.object_id != expected_object
            || !fg.mask.content_id.eq_ignore_ascii_case(&expected_content)
        {
            return Err(ServiceError::Fault(
                "layout_export.foreground_mask_mismatch",
            ));
        }
        lumicraft_core::map_source_coverage_to_output(&rendered.geometry, &|x, y| {
            lumicraft_core::compose_strokes(strokes, x, y)
        })
    } else {
        // 已确认主体覆盖：对象须在位、内容身份一致、属于该修法确认文档当前启用的主体区，
        // 且来源／显影键／源网格与冻结修法一致。
        let confirmed = rendered
            .document
            .local_regions
            .iter()
            .find_map(|region| match &region.geometry {
                RegionGeometry::Auto {
                    auto_kind: lumicraft_core::AutoRegionKind::Subject,
                    object_id,
                    inverted,
                    strokes,
                } if region.enabled && object_id == &fg.mask.object_id => {
                    Some((*inverted, strokes.clone()))
                }
                _ => None,
            })
            .ok_or(ServiceError::Fault(
                "layout_export.foreground_mask_mismatch",
            ))?;
        let loaded = archive.load_auto_mask_metered(&fg.mask.object_id, service.budget());
        let (stored, _lease) = match loaded {
            Ok(Some(stored)) => stored,
            Ok(None) => {
                return Err(ServiceError::Fault("layout_export.foreground_mask_missing"));
            }
            Err(error @ (ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_))) => {
                return Err(error);
            }
            Err(_) => {
                return Err(ServiceError::Fault(
                    "layout_export.foreground_mask_unverified",
                ));
            }
        };
        let reference = &stored.reference;
        if reference.kind != lumicraft_core::AutoRegionKind::Subject
            || !reference
                .content_id
                .eq_ignore_ascii_case(&fg.mask.content_id)
        {
            return Err(ServiceError::Fault(
                "layout_export.foreground_mask_mismatch",
            ));
        }
        if reference.source_size != rendered.extent
            || !reference
                .source_hex
                .eq_ignore_ascii_case(&binding.content_id)
            || reference.develop_key != rendered.develop_key
        {
            return Err(ServiceError::Fault("layout_export.foreground_mask_grid"));
        }
        let mask_binding = stored
            .binding(&reference.expected_request())
            .map_err(|_| ServiceError::Fault("layout_export.foreground_mask_mismatch"))?;
        if !mask_binding
            .coverage()
            .content_id()
            .eq_ignore_ascii_case(&reference.content_id)
        {
            return Err(ServiceError::Fault(
                "layout_export.foreground_mask_mismatch",
            ));
        }
        let cutout = lumicraft_core::SubjectCutout::new(
            &mask_binding,
            confirmed.0,
            &confirmed.1,
            rendered.extent,
        )
        .map_err(|_| ServiceError::Fault("layout_export.foreground_mask_grid"))?;
        lumicraft_core::map_source_coverage_to_output(&rendered.geometry, &|x, y| {
            cutout.weight_at(x, y)
        })
    };
    let mut asset = rendered.asset;
    if mapped.len() != asset.width as usize * asset.height as usize
        || mapped.len() * 4 != asset.samples.len()
    {
        return Err(ServiceError::Fault("layout_export.foreground_grid"));
    }
    for (index, coverage) in mapped.drain(..).enumerate() {
        let alpha = asset.samples[index * 4 + 3] * coverage.clamp(0.0, 1.0);
        asset.samples[index * 4 + 3] = alpha;
    }
    Ok(asset)
}

fn text_asset(
    service: &EditorService,
    scene: &FrozenScene,
    node_id: u64,
    text: &TextContent,
    transform: &FrameTransform,
    scale_x: f64,
    scale_y: f64,
) -> Result<LayoutNodeAsset, ServiceError> {
    let expected_ref = glyph_ref(node_id, text, transform);
    if !scene.object_refs.iter().any(|r| r == &expected_ref) {
        return Err(ServiceError::Fault("layout_export.glyph_changed"));
    }
    let binary = service.coretext_binary()?;
    let scale = scale_x.midpoint(scale_y);
    let req = GlyphRasterRequest::from_text(text, transform.width, transform.height, scale);
    let seq = GLYPH_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp =
        std::env::temp_dir().join(format!("lc-v327-glyph-{}-{seq}.raster", std::process::id()));
    let raster = CoreTextAssembler::new(binary).rasterize(&req, &tmp)?;
    let _ = std::fs::remove_file(&tmp);
    let inverse = 1.0_f32 / 255.0;
    let mut samples = Vec::with_capacity(raster.coverage.len() * 4);
    for coverage in &raster.coverage {
        let alpha = f32::from(*coverage) * inverse;
        samples.extend_from_slice(&[text.color.r, text.color.g, text.color.b, alpha]);
    }
    Ok(LayoutNodeAsset {
        node_id,
        width: raster.width,
        height: raster.height,
        samples,
    })
}

fn shape_asset(
    node_id: u64,
    shape: &ShapeContent,
    transform: &FrameTransform,
    scale_x: f64,
    scale_y: f64,
) -> LayoutNodeAsset {
    let width = ((f64::from(transform.width) * scale_x).round() as u32).max(1);
    let height = ((f64::from(transform.height) * scale_y).round() as u32).max(1);
    let mut samples = vec![0.0_f32; (width as usize) * (height as usize) * 4];
    let fill = shape.fill.map(|c| [c.r, c.g, c.b]);
    let stroke = shape.stroke.map(|c| [c.r, c.g, c.b]);
    let min_side = f32::from(u16::try_from(width.min(height)).unwrap_or(u16::MAX));
    let requested_stroke = (f32::from(shape.stroke_permille) / 1000.0) * min_side;
    let stroke_width = if stroke.is_some() {
        requested_stroke
    } else {
        0.0
    };
    let line_half = (stroke_width.max(1.0) / height as f32) / 2.0;
    let sub = 4_usize;
    let total = (sub * sub) as f32;
    for py in 0..height {
        for px in 0..width {
            let mut fill_cov = 0_u32;
            let mut stroke_cov = 0_u32;
            for sy in 0..sub {
                for sx in 0..sub {
                    let x = (px as f32 + (sx as f32 + 0.5) / sub as f32) / width as f32;
                    let y = (py as f32 + (sy as f32 + 0.5) / sub as f32) / height as f32;
                    let (outer, inner) = match shape.kind {
                        ShapeKind::Rect => {
                            let inset = if stroke_width > 0.0 {
                                stroke_width / min_side
                            } else {
                                0.0
                            };
                            let outer = true;
                            let inner =
                                x >= inset && x <= 1.0 - inset && y >= inset && y <= 1.0 - inset;
                            (outer, inner)
                        }
                        ShapeKind::Ellipse => {
                            let dx = x - 0.5;
                            let dy = y - 0.5;
                            let radius = 0.5_f32;
                            let shrink = if stroke_width > 0.0 {
                                stroke_width / min_side
                            } else {
                                0.0
                            };
                            let outer = dx * dx + dy * dy <= radius * radius;
                            let inner_radius = (radius - shrink).max(0.0);
                            let inner = dx * dx + dy * dy <= inner_radius * inner_radius;
                            (outer, inner)
                        }
                        ShapeKind::Line => {
                            let band = (y - 0.5).abs() <= line_half;
                            (band, band)
                        }
                    };
                    if outer && fill.is_some() {
                        fill_cov += 1;
                    }
                    if outer && !inner && stroke.is_some() {
                        stroke_cov += 1;
                    }
                }
            }
            let mut color = fill.unwrap_or([0.0; 3]);
            let mut alpha = fill_cov as f32 / total;
            let stroke_alpha = stroke_cov as f32 / total;
            if let Some(stroke_color) = stroke
                && stroke_alpha > 0.0
            {
                let kept = alpha * (1.0 - stroke_alpha);
                let out_alpha = stroke_alpha + kept;
                if out_alpha > 0.0 {
                    color = [
                        (stroke_color[0] * stroke_alpha + color[0] * kept) / out_alpha,
                        (stroke_color[1] * stroke_alpha + color[1] * kept) / out_alpha,
                        (stroke_color[2] * stroke_alpha + color[2] * kept) / out_alpha,
                    ];
                }
                alpha = out_alpha;
            }
            let base = ((py as usize) * (width as usize) + px as usize) * 4;
            samples[base] = color[0];
            samples[base + 1] = color[1];
            samples[base + 2] = color[2];
            samples[base + 3] = alpha;
        }
    }
    LayoutNodeAsset {
        node_id,
        width,
        height,
        samples,
    }
}

fn publish_no_overwrite(target: &Path, bytes: &[u8], expected_sha: &str) -> Result<u64, String> {
    let parent = target
        .parent()
        .ok_or_else(|| "layout_export.target_dir".to_string())?;
    if !parent.is_dir() {
        return Err("layout_export.target_dir".to_string());
    }
    let expected = expected_sha.to_ascii_lowercase();
    if target.exists() {
        return match file_sha256(target) {
            Some(actual) if actual == expected => std::fs::metadata(target)
                .map(|m| m.len())
                .map_err(|_| "layout_export.io".to_string()),
            _ => Err("layout_export.target_exists".to_string()),
        };
    }
    let file_name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("layout");
    let tmp = parent.join(format!(".{file_name}.tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)
            .map_err(|_| "layout_export.io".to_string())?;
        file.write_all(bytes)
            .map_err(|_| "layout_export.io".to_string())?;
        file.sync_all()
            .map_err(|_| "layout_export.io".to_string())?;
    }
    if file_sha256(&tmp).as_deref() != Some(expected.as_str()) {
        let _ = std::fs::remove_file(&tmp);
        return Err("layout_export.publish_digest".to_string());
    }
    match std::fs::hard_link(&tmp, target) {
        Ok(()) => {
            let _ = std::fs::remove_file(&tmp);
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            let _ = std::fs::remove_file(&tmp);
            return Err("layout_export.target_exists".to_string());
        }
        Err(_) => {
            // 文件系统不支持硬链接时退回 create_new 复制（同样不覆盖既有文件）。
            let mut out = match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(target)
            {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                    let _ = std::fs::remove_file(&tmp);
                    return Err("layout_export.target_exists".to_string());
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&tmp);
                    return Err("layout_export.io".to_string());
                }
            };
            let copied = out.write_all(bytes).and_then(|()| out.sync_all());
            drop(out);
            let _ = std::fs::remove_file(&tmp);
            if copied.is_err() {
                let _ = std::fs::remove_file(target);
                return Err("layout_export.io".to_string());
            }
        }
    }
    // 回读核对最终文件摘要，作为结算成功的发布证据。
    if file_sha256(target).as_deref() != Some(expected.as_str()) {
        let _ = std::fs::remove_file(target);
        return Err("layout_export.publish_verify".to_string());
    }
    std::fs::metadata(target)
        .map(|m| m.len())
        .map_err(|_| "layout_export.publish_verify".to_string())
}
