//! V4-20 任务8 · 跨格前景的蒙版候选、覆盖映射与采用核验。
//!
//! 候选只来自**选中画框绑定的确切照片修法**：
//! - 已确认主体覆盖：档库里按同一内容身份、同一显影键与同一源网格保存的 `subject`
//!   自动区对象；来源可解析时计算该修订的显影键并逐项核对；
//! - 离线手绘蒙版：该修法确认文档里的画笔选区（`RegionGeometry::Brush`），
//!   不需要联网或分析对象即可映射。
//!
//! 覆盖从源网格 S 映射到裁后照片网格 O 时统一走 `FrameGeometry` 的有效采样坐标
//! 逆映射（含四分之一转、细转、翻转、透视／长宽／缩放／位移与裁框）；覆盖回显、
//! 采用核验和已采用前景的诊断共用同一口径。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    reason = "预览网格与源/裁后像素索引在安全域内，统一在紧邻处钳制"
)]

use lumicraft_core::{
    AutoRegionKind, EditDocument, Extent, FrameFraming, FrameGeometry, FrameTransform,
    LayoutDocument, LayoutMaskRef, LayoutNode, LayoutNodeKind, PhotoBinding, RegionGeometry,
};

use crate::EditorService;
use crate::archive::Archive;
use crate::error::ServiceError;

/// 覆盖预览网格的最大边长（行优先、0…255）。
const PREVIEW_MAX: u32 = 48;
/// 判断覆盖包围盒的阈值（软边之外的极弱覆盖不计入）。
const BBOX_THRESHOLD: f32 = 0.02;

/// V4-20 任务8 · 来源框前景候选清单（带作品修订与绑定身份，供界面丢弃过期候选）。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForegroundCandidateList {
    pub asset_id: String,
    pub revision: u64,
    pub frame_id: u64,
    /// 当前来源框绑定与构图几何身份摘要；候选过期时与请求不一致。
    pub binding_key: String,
    pub candidates: Vec<ForegroundCandidate>,
    pub note: String,
}

/// V4-20 任务8 · 一个可采用的蒙版候选：身份、覆盖回显与初始位置。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForegroundCandidate {
    pub object_id: String,
    pub content_id: String,
    /// `subject`（已确认主体覆盖）或 `brush`（离线手绘蒙版）。
    pub kind: String,
    pub name: String,
    pub enabled: bool,
    pub inset: i16,
    pub feather: u16,
    /// 裁后照片网格尺寸（覆盖坐标所属网格）。
    pub grid_width: u32,
    pub grid_height: u32,
    pub preview_width: u32,
    pub preview_height: u32,
    /// 行优先覆盖预览，0…255。
    pub preview: Vec<u8>,
    /// 覆盖在裁后照片坐标中的包围盒（阈值以上）。
    pub coverage_bbox: Option<MaskBbox>,
    /// 覆盖占裁后照片面积的千分比。
    pub coverage_permille: u16,
    /// 初始放置：跟随来源画框的变换、取景与内留白。
    pub initial_placement: InitialPlacement,
    pub note: String,
}

/// 裁后照片坐标里的覆盖包围盒。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaskBbox {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 采用时的初始位置（跟随来源画框）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InitialPlacement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub angle_millideg: i32,
    pub framing: FrameFraming,
    pub inner_pad_permille: u16,
}

/// V4-20 任务8 · 已采用前景的覆盖核验诊断（指出无法核验的层与原因）。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForegroundDiagnostic {
    pub node_id: u64,
    pub name: String,
    pub source_frame_id: u64,
    /// `subject` 或 `brush`。
    pub mask_kind: String,
    pub resolvable: bool,
    pub reason: String,
}

/// 把一个来源绑定的蒙版映射上下文：确认文档、源网格、构图几何与显影键。
struct MaskContext {
    document: EditDocument,
    source_hex: String,
    extent: (u32, u32),
    geometry: FrameGeometry,
    geometry_id: String,
    develop_key: Option<String>,
    binding_key: String,
}

fn parse_extent(binding: &PhotoBinding) -> Option<(u32, u32)> {
    let (w, h) = binding.input_interpretation.split_once(':')?;
    let w: u32 = w.parse().ok()?;
    let h: u32 = h.parse().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

/// 尝试按来源定位并核验字节（来源离线时返回 `None`，手绘蒙版仍可继续）。
fn try_prepared(service: &EditorService, binding: &PhotoBinding) -> Option<crate::PreparedSource> {
    let source = service
        .resolve_source_multi(&binding.content_id, &binding.variant_id)
        .ok()?;
    service
        .prepare_source_expected(&source.canonical_path, Some(&source))
        .ok()
}

/// 加载绑定的蒙版映射上下文；确认文档优先取档库冻结副本（离线可读）。
fn load_context(
    service: &EditorService,
    archive: &Archive,
    binding: &PhotoBinding,
) -> Result<MaskContext, ServiceError> {
    let stored = archive
        .load_layout_confirmed_document(&binding.content_id, &binding.variant_id, binding.revision)
        .map_err(|_| ServiceError::Fault("layout.archive"))?;
    let prepared = try_prepared(service, binding);
    let (document, extent) = if let Some(document) = stored {
        let extent = parse_extent(binding)
            .or_else(|| prepared.as_ref().map(|p| p.info.effective_size))
            .ok_or(ServiceError::Fault("layout.mask_grid"))?;
        (document, extent)
    } else {
        let source = service.resolve_source_multi(&binding.content_id, &binding.variant_id)?;
        let prepared = service.prepare_source_expected(&source.canonical_path, Some(&source))?;
        let extent = parse_extent(binding).unwrap_or(prepared.info.effective_size);
        let kind = prepared.info.source_kind;
        let document = crate::layout_flow::load_frozen_binding_document(
            archive, &source, binding, kind, extent,
        )
        .map_err(|_| ServiceError::Fault("layout.no_confirmed_document"))?;
        (document, extent)
    };
    let geometry = FrameGeometry::new_extras(
        Extent::new(extent.0, extent.1),
        document.framing,
        document.crop,
        document.frame_extras.clone(),
    )
    .map_err(|_| ServiceError::Fault("layout.mask_grid"))?;
    // 绑定记录的裁后尺寸须与确认文档一致：有裁框时为裁框尺寸；无裁框时旧绑定按源
    // 输入尺寸记录（不因直角转换宽高），也接受几何输出尺寸。
    let output = geometry.output();
    let bound = (binding.crop_width.max(1), binding.crop_height.max(1));
    let acceptable =
        bound == (output.width, output.height) || (document.crop.is_none() && bound == extent);
    if !acceptable {
        return Err(ServiceError::Fault("layout.mask_grid"));
    }
    let geometry_id = geometry.composition_id();
    let develop_key = prepared.map(|prepared| {
        let snapshot = lumicraft_io::snapshot_with_document(
            prepared.session.source(),
            &document,
            binding.revision,
        );
        snapshot.develop_key()
    });
    let mut binding_parts = binding.canonical();
    binding_parts.push(format!("geom:{geometry_id}"));
    let binding_key = lumicraft_core::plan::digest(&binding_parts);
    Ok(MaskContext {
        document,
        source_hex: binding.content_id.clone(),
        extent,
        geometry,
        geometry_id,
        develop_key,
        binding_key,
    })
}

fn summarize_coverage(
    mapped: &[f32],
    w: u32,
    h: u32,
) -> (u32, u32, Vec<u8>, Option<MaskBbox>, u16) {
    if w == 0 || h == 0 || mapped.len() != w as usize * h as usize {
        return (1, 1, vec![0], None, 0);
    }
    let scale = f64::from(PREVIEW_MAX) / f64::from(w.max(h));
    let pw = ((f64::from(w) * scale).round() as u32).max(1);
    let ph = ((f64::from(h) * scale).round() as u32).max(1);
    let mut preview = Vec::with_capacity((pw * ph) as usize);
    for py in 0..ph {
        let y0 = f64::from(py) * f64::from(h) / f64::from(ph);
        let y1 = f64::from(py + 1) * f64::from(h) / f64::from(ph);
        for px in 0..pw {
            let x0 = f64::from(px) * f64::from(w) / f64::from(pw);
            let x1 = f64::from(px + 1) * f64::from(w) / f64::from(pw);
            let ix0 = (x0.floor() as u32).min(w - 1);
            let ix1 = (x1.ceil() as u32).max(ix0 + 1).min(w);
            let iy0 = (y0.floor() as u32).min(h - 1);
            let iy1 = (y1.ceil() as u32).max(iy0 + 1).min(h);
            let mut sum = 0.0_f32;
            let mut count = 0_u32;
            for yy in iy0..iy1 {
                for xx in ix0..ix1 {
                    sum += mapped[yy as usize * w as usize + xx as usize];
                    count += 1;
                }
            }
            let avg = if count > 0 { sum / count as f32 } else { 0.0 };
            preview.push((avg.clamp(0.0, 1.0) * 255.0).round() as u8);
        }
    }
    let mut total = 0.0_f64;
    let mut min_x = u32::MAX;
    let mut min_y = u32::MAX;
    let mut max_x = 0_u32;
    let mut max_y = 0_u32;
    let mut any = false;
    for y in 0..h {
        for x in 0..w {
            let value = mapped[y as usize * w as usize + x as usize];
            total += f64::from(value);
            if value > BBOX_THRESHOLD {
                any = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    let permille = ((total / f64::from(w * h)) * 1000.0)
        .round()
        .clamp(0.0, 1000.0) as u16;
    let bbox = any.then(|| MaskBbox {
        x: min_x,
        y: min_y,
        width: max_x - min_x + 1,
        height: max_y - min_y + 1,
    });
    (pw, ph, preview, bbox, permille)
}

#[allow(clippy::too_many_arguments)]
fn make_candidate(
    context: &MaskContext,
    object_id: &str,
    content_id: &str,
    kind: &str,
    name: &str,
    mapped: &[f32],
    initial: &InitialPlacement,
    note: &str,
) -> ForegroundCandidate {
    let grid_w = context.geometry.output().width.max(1);
    let grid_h = context.geometry.output().height.max(1);
    let (preview_w, preview_h, preview, coverage_bbox, coverage_permille) =
        summarize_coverage(mapped, grid_w, grid_h);
    ForegroundCandidate {
        object_id: object_id.to_string(),
        content_id: content_id.to_string(),
        kind: kind.to_string(),
        name: name.to_string(),
        enabled: true,
        inset: 0,
        feather: 0,
        grid_width: grid_w,
        grid_height: grid_h,
        preview_width: preview_w,
        preview_height: preview_h,
        preview,
        coverage_bbox,
        coverage_permille,
        initial_placement: initial.clone(),
        note: note.to_string(),
    }
}

/// 按选中框的确切绑定列出可用蒙版候选（主体覆盖 + 离线手绘蒙版）。
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn candidate_list(
    service: &EditorService,
    archive: &Archive,
    asset_id: &str,
    revision: u64,
    frame_id: u64,
    frame_binding: &PhotoBinding,
    frame_transform: &FrameTransform,
    frame_framing: FrameFraming,
    inner_pad_permille: u16,
) -> Result<ForegroundCandidateList, ServiceError> {
    let context = load_context(service, archive, frame_binding)?;
    let initial = InitialPlacement {
        x: frame_transform.x,
        y: frame_transform.y,
        width: frame_transform.width,
        height: frame_transform.height,
        angle_millideg: frame_transform.angle_millideg,
        framing: frame_framing,
        inner_pad_permille,
    };
    let mut candidates = Vec::new();
    for region in &context.document.local_regions {
        if !region.enabled {
            continue;
        }
        match &region.geometry {
            RegionGeometry::Auto {
                auto_kind: AutoRegionKind::Subject,
                object_id,
                inverted,
                strokes,
            } => {
                // 已确认主体覆盖：以确认文档里的当前自动区为准（含反选与手修笔迹），
                // 对象本体须来自同一内容身份、显影键与源网格。
                let Some(develop_key) = context.develop_key.as_deref() else {
                    continue;
                };
                let Ok(Some((stored, _lease))) =
                    archive.load_auto_mask_metered(object_id, service.budget())
                else {
                    continue;
                };
                let reference = &stored.reference;
                if reference.kind != AutoRegionKind::Subject
                    || !reference
                        .source_hex
                        .eq_ignore_ascii_case(&frame_binding.content_id)
                    || reference.develop_key != develop_key
                    || reference.source_size != context.extent
                {
                    continue;
                }
                let Ok(mask_binding) = stored.binding(&reference.expected_request()) else {
                    continue;
                };
                if !mask_binding
                    .coverage()
                    .content_id()
                    .eq_ignore_ascii_case(&reference.content_id)
                {
                    continue;
                }
                let Ok(cutout) = lumicraft_core::SubjectCutout::new(
                    &mask_binding,
                    *inverted,
                    strokes,
                    context.extent,
                ) else {
                    continue;
                };
                let mapped =
                    lumicraft_core::map_source_coverage_to_output(&context.geometry, &|x, y| {
                        cutout.weight_at(x, y)
                    });
                candidates.push(make_candidate(
                    &context,
                    object_id,
                    &reference.content_id,
                    "subject",
                    "主体覆盖",
                    &mapped,
                    &initial,
                    "已确认主体覆盖（按确切来源修法与确认选区映射到裁后照片）",
                ));
            }
            RegionGeometry::Brush { strokes } => {
                if strokes.is_empty() {
                    continue;
                }
                let (object_id, content_id) =
                    lumicraft_core::brush_mask_identity(&context.geometry_id, region.id, strokes);
                let mapped =
                    lumicraft_core::map_source_coverage_to_output(&context.geometry, &|x, y| {
                        lumicraft_core::compose_strokes(strokes, x, y)
                    });
                candidates.push(make_candidate(
                    &context,
                    &object_id,
                    &content_id,
                    "brush",
                    &format!("手绘蒙版 {}", region.id),
                    &mapped,
                    &initial,
                    "离线手绘蒙版（随修法确认文档保存，不依赖联网或自动分析）",
                ));
            }
            _ => {}
        }
    }
    let note =
        if context.develop_key.is_none() && !candidates.iter().any(|item| item.kind == "subject") {
            "来源照片离线：仅列出手绘蒙版；主体覆盖需来源可核验".to_string()
        } else {
            String::new()
        };
    Ok(ForegroundCandidateList {
        asset_id: asset_id.to_string(),
        revision,
        frame_id,
        binding_key: context.binding_key,
        candidates,
        note,
    })
}

/// 在给定上下文里核对一条覆盖引用：来源、类型、内容身份与网格。
///
/// 成功返回覆盖种类（`subject` / `brush`）；失败带稳定原因码（见调用方映射）。
fn verify_mask_in_context(
    service: &EditorService,
    archive: &Archive,
    context: &MaskContext,
    mask: &LayoutMaskRef,
) -> Result<&'static str, ServiceError> {
    if !mask.is_filled() {
        return Err(ServiceError::Fault("layout.mask_unverified"));
    }
    if let Some(rest) = mask.object_id.strip_prefix("brush:") {
        let region_id: u32 = rest
            .parse()
            .map_err(|_| ServiceError::Fault("layout.mask_mismatch"))?;
        let region = context
            .document
            .local_regions
            .iter()
            .find(|region| region.id == region_id)
            .ok_or(ServiceError::Fault("layout.mask_missing"))?;
        if !region.enabled {
            return Err(ServiceError::Fault("layout.mask_mismatch"));
        }
        let RegionGeometry::Brush { strokes } = &region.geometry else {
            return Err(ServiceError::Fault("layout.mask_mismatch"));
        };
        if strokes.is_empty() {
            return Err(ServiceError::Fault("layout.mask_mismatch"));
        }
        let (expected_object, expected_content) =
            lumicraft_core::brush_mask_identity(&context.geometry_id, region.id, strokes);
        if mask.object_id != expected_object
            || !mask.content_id.eq_ignore_ascii_case(&expected_content)
        {
            return Err(ServiceError::Fault("layout.mask_mismatch"));
        }
        return Ok("brush");
    }
    let loaded = match archive.load_auto_mask_metered(&mask.object_id, service.budget()) {
        Ok(Some(loaded)) => loaded,
        Ok(None) => return Err(ServiceError::Fault("layout.mask_missing")),
        Err(error @ (ServiceError::Budget(_) | ServiceError::BudgetOverLimit(_))) => {
            return Err(error);
        }
        Err(_) => return Err(ServiceError::Fault("layout.mask_unverified")),
    };
    let (stored, _lease) = loaded;
    let reference = &stored.reference;
    if reference.kind != AutoRegionKind::Subject
        || !reference.content_id.eq_ignore_ascii_case(&mask.content_id)
    {
        return Err(ServiceError::Fault("layout.mask_mismatch"));
    }
    // 覆盖须是该修法确认文档当前确认的主体选区（已被替换的旧对象不可采用）。
    let confirmed = context.document.local_regions.iter().any(|region| {
        region.enabled
            && matches!(
                &region.geometry,
                RegionGeometry::Auto {
                    auto_kind: AutoRegionKind::Subject,
                    object_id,
                    ..
                } if object_id == &mask.object_id
            )
    });
    if !confirmed {
        return Err(ServiceError::Fault("layout.mask_mismatch"));
    }
    let develop_key = context
        .develop_key
        .as_deref()
        .ok_or(ServiceError::Fault("layout.mask_unverified"))?;
    if reference.source_size != context.extent
        || !reference
            .source_hex
            .eq_ignore_ascii_case(&context.source_hex)
        || reference.develop_key != develop_key
    {
        return Err(ServiceError::Fault("layout.mask_grid"));
    }
    let check = stored
        .binding(&reference.expected_request())
        .map_err(|_| ServiceError::Fault("layout.mask_mismatch"))?;
    if !check
        .coverage()
        .content_id()
        .eq_ignore_ascii_case(&reference.content_id)
    {
        return Err(ServiceError::Fault("layout.mask_mismatch"));
    }
    Ok("subject")
}

/// 核对采用请求：覆盖引用必须对应当前来源绑定下的有效候选（主体覆盖或手绘蒙版）。
pub(crate) fn verify_adoption(
    service: &EditorService,
    archive: &Archive,
    binding: &PhotoBinding,
    mask: &LayoutMaskRef,
) -> Result<(), ServiceError> {
    if !mask.enabled {
        return Err(ServiceError::Fault("layout.mask_unverified"));
    }
    let context = load_context(service, archive, binding)?;
    verify_mask_in_context(service, archive, &context, mask).map(|_| ())
}

fn short_reason(error: &ServiceError) -> String {
    let code = error.stable_code();
    [
        "layout.mask_missing",
        "layout.mask_mismatch",
        "layout.mask_grid",
        "layout.mask_unverified",
        "layout.source_missing",
        "layout.source_replaced",
        "layout.source_changed",
        "layout.no_confirmed_document",
    ]
    .iter()
    .find(|candidate| code.contains(**candidate))
    .map_or_else(
        || "layout.mask_unverified".to_string(),
        |candidate| (*candidate).to_string(),
    )
}

fn foreground_reason(
    service: &EditorService,
    archive: &Archive,
    fg: &lumicraft_core::ForegroundContent,
) -> String {
    if !fg.mask.is_filled() {
        return "layout.mask_unverified".to_string();
    }
    let Some(binding) = fg.binding.as_ref() else {
        return "layout.mask_unverified".to_string();
    };
    let context = match load_context(service, archive, binding) {
        Ok(context) => context,
        Err(error) => return short_reason(&error),
    };
    match verify_mask_in_context(service, archive, &context, &fg.mask) {
        Ok(_) => String::new(),
        Err(error) => short_reason(&error),
    }
}

/// 逐个核验作品里的跨格前景：覆盖对象与映射是否仍可解释。
pub(crate) fn diagnostics(
    service: &EditorService,
    archive: &Archive,
    document: &LayoutDocument,
) -> Vec<ForegroundDiagnostic> {
    fn walk(
        node: &LayoutNode,
        service: &EditorService,
        archive: &Archive,
        out: &mut Vec<ForegroundDiagnostic>,
    ) {
        if let LayoutNodeKind::Foreground(fg) = &node.kind {
            let mask_kind = if fg.mask.object_id.starts_with("brush:") {
                "brush"
            } else {
                "subject"
            };
            let reason = foreground_reason(service, archive, fg);
            out.push(ForegroundDiagnostic {
                node_id: node.node_id,
                name: node.name.clone(),
                source_frame_id: fg.source_frame_id,
                mask_kind: mask_kind.to_string(),
                resolvable: reason.is_empty(),
                reason,
            });
        }
        for child in &node.children {
            walk(child, service, archive, out);
        }
    }
    let mut out = Vec::new();
    walk(&document.root, service, archive, &mut out);
    out
}

/// 可见跨格前景的覆盖叠加预览（只读，供画布切片检查看主体覆盖与切线交叠）。
pub(crate) fn overlays(
    service: &EditorService,
    archive: &Archive,
    document: &LayoutDocument,
) -> Result<Vec<crate::layout_export_flow::ForegroundCoverageOverlay>, ServiceError> {
    fn walk(
        node: &LayoutNode,
        service: &EditorService,
        archive: &Archive,
        out: &mut Vec<crate::layout_export_flow::ForegroundCoverageOverlay>,
    ) -> Result<(), ServiceError> {
        if !node.visible {
            return Ok(());
        }
        if let LayoutNodeKind::Foreground(fg) = &node.kind {
            out.push(crate::layout_export_flow::foreground_coverage_overlay(
                service,
                archive,
                node.node_id,
                &node.transform,
                fg,
            )?);
        }
        for child in &node.children {
            walk(child, service, archive, out)?;
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(&document.root, service, archive, &mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::too_many_lines)]

    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    use crate::auto_mask::{AutoProvider, RawAuto};
    use crate::person::ProxyImage;
    use crate::{EditorService, OpenSource, RowState};
    use lumicraft_core::{AutoRegionKind, CoverageRect, ForegroundEdit, LayoutMaskRef};

    #[derive(Debug)]
    struct TestAuto;

    impl AutoProvider for TestAuto {
        fn version(&self) -> String {
            "synthetic-fg-loss-1".to_string()
        }

        fn segment(
            &self,
            proxy: &ProxyImage,
            kind: AutoRegionKind,
        ) -> Result<RawAuto, ServiceError> {
            let width = (proxy.width / 2).max(2);
            let height = (proxy.height / 2).max(2);
            Ok(RawAuto {
                kind,
                width,
                height,
                rect: CoverageRect {
                    x0: 0,
                    y0: 0,
                    x1: width,
                    y1: height,
                },
                fraction: 0.9,
                samples: vec![0.9; (width * height) as usize],
            })
        }
    }

    #[test]
    fn missing_foreground_coverage_blocks_precheck_hides_and_recovers_same_object() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let root = std::env::temp_dir().join(format!(
            "lumicraft-v420-fgloss-{nanos}-{}",
            std::process::id()
        ));
        let workspace = root.join("data").join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let source = root.join("photo.png");
        {
            use image::{DynamicImage, ImageFormat, RgbaImage};
            let image = RgbaImage::from_fn(16, 12, |x, y| {
                image::Rgba([40 + x as u8 * 8, 50 + y as u8 * 10, 90, 255])
            });
            let mut bytes = Vec::new();
            DynamicImage::ImageRgba8(image)
                .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
                .unwrap();
            std::fs::write(&source, bytes).unwrap();
        }
        let service = EditorService::new();
        service.attach_archive(&workspace).unwrap();
        service
            .open_group_with_source(std::slice::from_ref(&source), OpenSource::Files)
            .unwrap();
        service
            .set_auto_provider_for_test(Arc::new(TestAuto))
            .unwrap();
        service
            .request_auto_candidates(AutoRegionKind::Subject)
            .unwrap();
        service
            .confirm_auto(AutoRegionKind::Subject, false)
            .unwrap();
        let _ = service.flush_saves(Duration::from_secs(2));
        let binding = service.layout_freeze_current_source().unwrap();
        let created = service.layout_create_blank(80, 60, "前景覆盖").unwrap();
        let asset_id = created.asset_id.clone();
        let (rev2, frame_id) = service
            .layout_add_empty_frame(&asset_id, 1, "前景覆盖")
            .unwrap();
        let rev3 = service
            .layout_replace_binding(&asset_id, rev2, frame_id, Some(binding.clone()), "前景覆盖")
            .unwrap();
        let rev4 = service
            .layout_edit_frame(
                &asset_id,
                rev3,
                frame_id,
                &lumicraft_core::FrameEdit {
                    transform: Some(lumicraft_core::FrameTransformEdit {
                        x: Some(10),
                        y: Some(10),
                        width: Some(30),
                        height: Some(40),
                        ..lumicraft_core::FrameTransformEdit::default()
                    }),
                    ..lumicraft_core::FrameEdit::default()
                },
                "前景覆盖",
            )
            .unwrap();
        let list = service
            .layout_foreground_candidates(&asset_id, frame_id)
            .unwrap();
        let subject = list
            .candidates
            .iter()
            .find(|candidate| candidate.kind == "subject")
            .expect("已确认主体覆盖候选");
        let mask = LayoutMaskRef {
            object_id: subject.object_id.clone(),
            content_id: subject.content_id.clone(),
            enabled: true,
            inset: 0,
            feather: 0,
        };
        let (rev5, fg_id) = service
            .layout_adopt_foreground(&asset_id, rev4, frame_id, binding, mask, None, "前景覆盖")
            .unwrap();
        let out_dir = root.join("out");
        std::fs::create_dir_all(&out_dir).unwrap();
        assert!(
            service
                .layout_export_plan(&asset_id, &out_dir, 80, "png", "前景覆盖")
                .is_ok()
        );
        assert!(service.layout_foreground_diagnostics(&asset_id).unwrap()[0].resolvable);

        // 覆盖对象失联：诊断与预检都指出该层，冻结阻止接纳。
        let archive = service.archive_handle().unwrap();
        {
            let conn = archive.test_connection();
            conn.execute_batch(
                "CREATE TABLE tmp_auto AS SELECT * FROM auto_mask; DELETE FROM auto_mask;",
            )
            .unwrap();
        }
        let diagnostics = service.layout_foreground_diagnostics(&asset_id).unwrap();
        assert_eq!(diagnostics.len(), 1);
        assert!(!diagnostics[0].resolvable);
        assert!(
            diagnostics[0].reason.contains("mask_missing"),
            "失联原因: {}",
            diagnostics[0].reason
        );
        let error = service
            .layout_export_plan(&asset_id, &out_dir, 80, "png", "失联")
            .err()
            .unwrap();
        assert!(
            error.stable_code().contains("foreground_mask_missing"),
            "{}",
            error.stable_code()
        );
        let error = service
            .layout_export_freeze(&asset_id, &out_dir, 80, "png", "失联")
            .err()
            .unwrap();
        assert!(
            error.stable_code().contains("foreground_mask_missing"),
            "{}",
            error.stable_code()
        );

        // 隐藏该层：按当前画面预检与出片均通过（隐藏节点退出有效依赖）。
        let rev6 = service
            .layout_edit_foreground_node(
                &asset_id,
                rev5,
                fg_id,
                &ForegroundEdit {
                    visible: Some(false),
                    ..ForegroundEdit::default()
                },
                "前景覆盖",
            )
            .unwrap();
        assert!(
            service
                .layout_export_plan(&asset_id, &out_dir, 80, "png", "隐藏")
                .is_ok()
        );
        let ticket = service
            .layout_export_freeze(&asset_id, &out_dir, 80, "png", "隐藏")
            .unwrap();
        let ticket = service.layout_export_run(&ticket.batch_id).unwrap();
        assert_eq!(
            ticket.rows[0].state,
            RowState::Published,
            "隐藏后出片: {:?}",
            ticket.rows[0].reason
        );

        // 恢复同一覆盖对象：诊断恢复可核验，重新显示后预检与出片继续可用。
        {
            let conn = archive.test_connection();
            conn.execute_batch(
                "INSERT INTO auto_mask SELECT * FROM tmp_auto; DROP TABLE tmp_auto;",
            )
            .unwrap();
        }
        let diagnostics = service.layout_foreground_diagnostics(&asset_id).unwrap();
        assert!(
            diagnostics[0].resolvable && diagnostics[0].reason.is_empty(),
            "恢复同一对象后可核验: {:?}",
            diagnostics[0]
        );
        let rev7 = service
            .layout_edit_foreground_node(
                &asset_id,
                rev6,
                fg_id,
                &ForegroundEdit {
                    visible: Some(true),
                    ..ForegroundEdit::default()
                },
                "前景覆盖",
            )
            .unwrap();
        assert!(rev7 > rev6);
        assert!(
            service
                .layout_export_plan(&asset_id, &out_dir, 80, "png", "恢复")
                .is_ok()
        );
        let ticket = service
            .layout_export_freeze(&asset_id, &out_dir, 80, "png", "恢复")
            .unwrap();
        let ticket = service.layout_export_run(&ticket.batch_id).unwrap();
        assert_eq!(
            ticket.rows[0].state,
            RowState::Published,
            "恢复覆盖后出片: {:?}",
            ticket.rows[0].reason
        );
        drop(archive);
        drop(service);
        let _ = std::fs::remove_dir_all(&root);
    }
}
