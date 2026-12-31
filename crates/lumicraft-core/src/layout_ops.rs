//! V3-23 · 画框的一步编辑操作：框内取景、框外变换、换片、待放栏放入。
//!
//! 这里只做「按稳定节点 ID 定位画框 → 应用补丁 → 整文档校验」，不碰存档与会话。
//! 所有操作都在调用方持有的文档副本上就地修改；校验失败时调用方不提交即可 fail closed。
//! 取景与变换分开表达，保证框外拖动不会误改框内取景，反之亦然。

use serde::{Deserialize, Serialize};

use crate::{
    Caption, CaptionField, CaptionMissingPolicy, CaptionStyle, ForegroundContent, FrameBorder,
    FrameFit, FrameFraming, FrameTransform, LayoutDocument, LayoutDocumentError, LayoutMaskRef,
    LayoutNode, LayoutNodeKind, LayoutShadow, PhotoBinding,
};

/// 框内取景的部分更新：只改显式给出的字段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FrameFramingEdit {
    pub fit: Option<FrameFit>,
    pub scale_percent: Option<u16>,
    pub center_x_permille: Option<u32>,
    pub center_y_permille: Option<u32>,
}

/// 框外变换的部分更新：只改显式给出的字段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FrameTransformEdit {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub angle_millideg: Option<i32>,
    pub flip_h: Option<bool>,
    pub flip_v: Option<bool>,
}

/// 边框样式的部分更新：只改显式给出的字段；`clear_shadow` 用于关闭投影。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FrameBorderEdit {
    pub outer_pad_permille: Option<u16>,
    pub inner_pad_permille: Option<u16>,
    pub radius_permille: Option<u16>,
    pub stroke_permille: Option<u16>,
    pub stroke_color: Option<crate::LinearRgb>,
    pub shadow: Option<LayoutShadow>,
    pub clear_shadow: Option<bool>,
}

/// 一次画框编辑：取景、边框、变换、可见/锁定各自独立可选。换片走 `replace_frame_binding`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct FrameEdit {
    pub framing: Option<FrameFramingEdit>,
    pub border: Option<FrameBorderEdit>,
    pub transform: Option<FrameTransformEdit>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

/// 按节点 ID 定位画框并应用一次编辑，随后对整份文档校验。
///
/// 节点不存在或不是画框时返回错误；任一参数越界时整份文档校验失败，调用方应丢弃副本。
///
/// # Errors
/// 节点不存在、非画框，或编辑后文档非法时返回稳定诊断码。
pub fn edit_frame(
    document: &mut LayoutDocument,
    node_id: u64,
    edit: &FrameEdit,
) -> Result<(), LayoutDocumentError> {
    let node =
        find_frame_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    if let LayoutNodeKind::Frame {
        framing, border, ..
    } = &mut node.kind
    {
        if let Some(f) = &edit.framing {
            if let Some(v) = f.fit {
                framing.fit = v;
            }
            if let Some(v) = f.scale_percent {
                framing.scale_percent = v;
            }
            if let Some(v) = f.center_x_permille {
                framing.center_x_permille = v;
            }
            if let Some(v) = f.center_y_permille {
                framing.center_y_permille = v;
            }
        }
        if let Some(b) = &edit.border {
            if let Some(v) = b.outer_pad_permille {
                border.outer_pad_permille = v;
            }
            if let Some(v) = b.inner_pad_permille {
                border.inner_pad_permille = v;
            }
            if let Some(v) = b.radius_permille {
                border.radius_permille = v;
            }
            if let Some(v) = b.stroke_permille {
                border.stroke_permille = v;
            }
            if let Some(v) = b.stroke_color {
                border.stroke_color = v;
            }
            if let Some(shadow) = b.shadow {
                border.shadow = Some(shadow);
            }
            if b.clear_shadow == Some(true) {
                border.shadow = None;
            }
        }
    }
    if let Some(t) = &edit.transform {
        if let Some(v) = t.x {
            node.transform.x = v;
        }
        if let Some(v) = t.y {
            node.transform.y = v;
        }
        if let Some(v) = t.width {
            node.transform.width = v;
        }
        if let Some(v) = t.height {
            node.transform.height = v;
        }
        if let Some(v) = t.angle_millideg {
            node.transform.angle_millideg = v;
        }
        if let Some(v) = t.flip_h {
            node.transform.flip_h = v;
        }
        if let Some(v) = t.flip_v {
            node.transform.flip_v = v;
        }
    }
    if let Some(v) = edit.visible {
        node.visible = v;
    }
    if let Some(v) = edit.locked {
        node.locked = v;
    }
    document.validate()
}

/// V4-19 任务9 · 文字节点的部分编辑：内容、样式与位置各自可选。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct TextEdit {
    pub lines: Option<Vec<String>>,
    pub font_family: Option<String>,
    pub font_weight: Option<u16>,
    pub font_size: Option<u32>,
    pub letter_spacing_permille: Option<i32>,
    pub line_height_permille: Option<u16>,
    pub color: Option<crate::LinearRgb>,
    pub align: Option<crate::TextAlign>,
    pub wrap: Option<bool>,
    pub transform: Option<FrameTransformEdit>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

/// 按节点 ID 编辑文字节点（内容/样式/位置），随后整文档校验。
///
/// # Errors
/// 节点不存在、非文字，或编辑后文档非法时返回稳定诊断码。
pub fn edit_text_node(
    document: &mut LayoutDocument,
    node_id: u64,
    edit: &TextEdit,
) -> Result<(), LayoutDocumentError> {
    let node =
        find_any_node_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    match &mut node.kind {
        LayoutNodeKind::Text(text) => {
            if let Some(v) = &edit.lines {
                text.lines.clone_from(v);
            }
            if let Some(v) = &edit.font_family {
                text.font_family.clone_from(v);
            }
            if let Some(v) = edit.font_weight {
                text.font_weight = v;
            }
            if let Some(v) = edit.font_size {
                text.font_size = v;
            }
            if let Some(v) = edit.letter_spacing_permille {
                text.letter_spacing_permille = v;
            }
            if let Some(v) = edit.line_height_permille {
                text.line_height_permille = v;
            }
            if let Some(v) = edit.color {
                text.color = v;
            }
            if let Some(v) = edit.align {
                text.align = v;
            }
            if let Some(v) = edit.wrap {
                text.wrap = v;
            }
        }
        _ => return Err(LayoutDocumentError::FrameNotFound),
    }
    apply_common_edit(node, edit.transform.as_ref(), edit.visible, edit.locked);
    document.validate()
}

/// V4-19 任务9 · 形状节点的部分编辑：种类、填充、描边与位置。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ShapeEdit {
    pub kind: Option<crate::ShapeKind>,
    pub fill: Option<crate::LinearRgb>,
    pub clear_fill: Option<bool>,
    pub stroke: Option<crate::LinearRgb>,
    pub clear_stroke: Option<bool>,
    pub stroke_permille: Option<u16>,
    pub transform: Option<FrameTransformEdit>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

/// 按节点 ID 编辑形状节点，随后整文档校验。
///
/// # Errors
/// 节点不存在、非形状，或编辑后文档非法时返回稳定诊断码。
pub fn edit_shape_node(
    document: &mut LayoutDocument,
    node_id: u64,
    edit: &ShapeEdit,
) -> Result<(), LayoutDocumentError> {
    let node =
        find_any_node_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    match &mut node.kind {
        LayoutNodeKind::Shape(shape) => {
            if let Some(v) = edit.kind {
                shape.kind = v;
            }
            if let Some(v) = edit.fill {
                shape.fill = Some(v);
            }
            if edit.clear_fill == Some(true) {
                shape.fill = None;
            }
            if let Some(v) = edit.stroke {
                shape.stroke = Some(v);
            }
            if edit.clear_stroke == Some(true) {
                shape.stroke = None;
            }
            if let Some(v) = edit.stroke_permille {
                shape.stroke_permille = v;
            }
        }
        _ => return Err(LayoutDocumentError::FrameNotFound),
    }
    apply_common_edit(node, edit.transform.as_ref(), edit.visible, edit.locked);
    document.validate()
}

/// V4-19 任务9 · 加入基础装饰形状（矩形/椭圆/线条）：一次添加一个节点。
///
/// # Errors
/// 形状内容非法（无填充也无描边）或加入后文档非法时返回稳定诊断码。
pub fn add_shape(
    document: &mut LayoutDocument,
    kind: crate::ShapeKind,
    transform: FrameTransform,
    fill: Option<crate::LinearRgb>,
    stroke: Option<crate::LinearRgb>,
    stroke_permille: u16,
    display_name: &str,
) -> Result<u64, LayoutDocumentError> {
    let mut max_id = crate::ROOT_NODE_ID;
    walk_max_id(&document.root, &mut max_id);
    let node_id = max_id + 1;
    document.root.children.push(LayoutNode {
        node_id,
        name: if display_name.is_empty() {
            let label = match kind {
                crate::ShapeKind::Rect => "矩形",
                crate::ShapeKind::Ellipse => "椭圆",
                crate::ShapeKind::Line => "线条",
            };
            format!("{label} {node_id}")
        } else {
            display_name.to_string()
        },
        kind: LayoutNodeKind::Shape(crate::ShapeContent {
            kind,
            fill,
            stroke,
            stroke_permille,
        }),
        transform,
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document.validate()?;
    Ok(node_id)
}

/// V4-20 · 题签节点的部分编辑：来源框、字段表、文字样式、缺失策略与位置。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct CaptionEdit {
    pub source_frame_id: Option<u64>,
    pub fields: Option<Vec<CaptionField>>,
    pub font_family: Option<String>,
    pub font_weight: Option<u16>,
    pub font_size: Option<u32>,
    pub letter_spacing_permille: Option<i32>,
    pub line_height_permille: Option<u16>,
    pub color: Option<crate::LinearRgb>,
    pub align: Option<crate::TextAlign>,
    pub wrap: Option<bool>,
    pub missing: Option<CaptionMissingPolicy>,
    pub transform: Option<FrameTransformEdit>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

/// V4-20 · 从指定来源框加入一个题签节点（默认字段为机身、焦距、光圈、快门、感光度）。
///
/// # Errors
/// 来源不是画框、节点数超限或加入后文档非法时返回稳定诊断码。
pub fn add_caption(
    document: &mut LayoutDocument,
    source_frame_id: u64,
    transform: FrameTransform,
    display_name: &str,
) -> Result<u64, LayoutDocumentError> {
    if !document.frame_ids().contains(&source_frame_id) {
        return Err(LayoutDocumentError::Caption);
    }
    let mut max_id = crate::ROOT_NODE_ID;
    walk_max_id(&document.root, &mut max_id);
    let node_id = max_id + 1;
    document.root.children.push(LayoutNode {
        node_id,
        name: if display_name.is_empty() {
            format!("题签 {node_id}")
        } else {
            display_name.to_string()
        },
        kind: LayoutNodeKind::Caption(Caption {
            source_frame_id,
            fields: Caption::default_fields(),
            style: CaptionStyle::default(),
            missing: CaptionMissingPolicy::default(),
        }),
        transform,
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document.validate()?;
    Ok(node_id)
}

/// 按节点 ID 编辑题签（来源框/字段/样式/缺失策略/位置），随后整文档校验。
///
/// # Errors
/// 节点不存在、非题签，或编辑后文档非法时返回稳定诊断码。
pub fn edit_caption_node(
    document: &mut LayoutDocument,
    node_id: u64,
    edit: &CaptionEdit,
) -> Result<(), LayoutDocumentError> {
    let node =
        find_any_node_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    match &mut node.kind {
        LayoutNodeKind::Caption(caption) => {
            if let Some(v) = edit.source_frame_id {
                caption.source_frame_id = v;
            }
            if let Some(v) = &edit.fields {
                caption.fields.clone_from(v);
            }
            if let Some(v) = &edit.font_family {
                caption.style.font_family.clone_from(v);
            }
            if let Some(v) = edit.font_weight {
                caption.style.font_weight = v;
            }
            if let Some(v) = edit.font_size {
                caption.style.font_size = v;
            }
            if let Some(v) = edit.letter_spacing_permille {
                caption.style.letter_spacing_permille = v;
            }
            if let Some(v) = edit.line_height_permille {
                caption.style.line_height_permille = v;
            }
            if let Some(v) = edit.color {
                caption.style.color = v;
            }
            if let Some(v) = edit.align {
                caption.style.align = v;
            }
            if let Some(v) = edit.wrap {
                caption.style.wrap = v;
            }
            if let Some(v) = &edit.missing {
                caption.missing.clone_from(v);
            }
        }
        _ => return Err(LayoutDocumentError::FrameNotFound),
    }
    apply_common_edit(node, edit.transform.as_ref(), edit.visible, edit.locked);
    document.validate()
}

/// V4-20 · 加入本机标识节点（受管素材引用 + 布局变换；层序由节点顺序给出）。
///
/// # Errors
/// 素材引用非法、节点数超限或加入后文档非法时返回稳定诊断码。
pub fn add_badge(
    document: &mut LayoutDocument,
    asset: crate::CompositionAssetRef,
    transform: FrameTransform,
    display_name: &str,
) -> Result<u64, LayoutDocumentError> {
    let mut max_id = crate::ROOT_NODE_ID;
    walk_max_id(&document.root, &mut max_id);
    let node_id = max_id + 1;
    document.root.children.push(LayoutNode {
        node_id,
        name: if display_name.is_empty() {
            format!("标识 {node_id}")
        } else {
            display_name.to_string()
        },
        kind: LayoutNodeKind::Badge(crate::BadgeContent { asset }),
        transform,
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document.validate()?;
    Ok(node_id)
}

/// V4-20 · 本机标识节点的部分编辑：位置/尺寸/旋转/翻转、显隐与锁定。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct BadgeEdit {
    pub transform: Option<FrameTransformEdit>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
}

/// 按节点 ID 编辑本机标识节点，随后整文档校验。
///
/// # Errors
/// 节点不存在、非标识，或编辑后文档非法时返回稳定诊断码。
pub fn edit_badge_node(
    document: &mut LayoutDocument,
    node_id: u64,
    edit: &BadgeEdit,
) -> Result<(), LayoutDocumentError> {
    let node =
        find_any_node_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    if !node.kind.is_badge() {
        return Err(LayoutDocumentError::FrameNotFound);
    }
    apply_common_edit(node, edit.transform.as_ref(), edit.visible, edit.locked);
    document.validate()
}

/// 树内任意节点定位（文字/形状/画框共用）。
fn find_any_node_mut(node: &mut LayoutNode, target: u64) -> Option<&mut LayoutNode> {
    if node.node_id == target {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_any_node_mut(child, target) {
            return Some(found);
        }
    }
    None
}

/// 文字/形状编辑共用的变换与显隐锁定补丁。
fn apply_common_edit(
    node: &mut LayoutNode,
    transform: Option<&FrameTransformEdit>,
    visible: Option<bool>,
    locked: Option<bool>,
) {
    if let Some(t) = transform {
        if let Some(v) = t.x {
            node.transform.x = v;
        }
        if let Some(v) = t.y {
            node.transform.y = v;
        }
        if let Some(v) = t.width {
            node.transform.width = v;
        }
        if let Some(v) = t.height {
            node.transform.height = v;
        }
        if let Some(v) = t.angle_millideg {
            node.transform.angle_millideg = v;
        }
        if let Some(v) = t.flip_h {
            node.transform.flip_h = v;
        }
        if let Some(v) = t.flip_v {
            node.transform.flip_v = v;
        }
    }
    if let Some(v) = visible {
        node.visible = v;
    }
    if let Some(v) = locked {
        node.locked = v;
    }
}

/// 换片：把指定画框的绑定整体替换（`None` 表示清空成占位）。一次确认，整文档校验。
///
/// # Errors
/// 节点不存在、非画框，或新绑定非法时返回稳定诊断码。
pub fn replace_frame_binding(
    document: &mut LayoutDocument,
    node_id: u64,
    binding: Option<PhotoBinding>,
) -> Result<(), LayoutDocumentError> {
    let node =
        find_frame_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    if let LayoutNodeKind::Frame { binding: slot, .. } = &mut node.kind {
        *slot = binding;
    }
    document.validate()
}

/// 组图套版：把待放栏第 `pending_index` 条按确认顺序放入空框，并从待放栏移除该条。
///
/// 只接受空框，避免覆盖已放好的照片；绑定由调用方从冻结来源解析后传入。
///
/// # Errors
/// 待放栏越界、节点不存在、非画框、框已占用或文档非法时返回稳定诊断码。
pub fn place_pending(
    document: &mut LayoutDocument,
    pending_index: usize,
    node_id: u64,
    binding: PhotoBinding,
) -> Result<(), LayoutDocumentError> {
    if pending_index >= document.pending.len() {
        return Err(LayoutDocumentError::Pending);
    }
    let node =
        find_frame_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    if let LayoutNodeKind::Frame { binding: slot, .. } = &mut node.kind {
        if slot.is_some() {
            return Err(LayoutDocumentError::FrameOccupied);
        }
        *slot = Some(binding);
    }
    document.pending.remove(pending_index);
    document.validate()
}

/// 采用来源框的命名蒙版生成跨格前景：保存采用时源框的映射，初次放置与源框对齐。
///
/// `mask` 是绑定该来源修订裁后照片坐标的覆盖对象引用；`binding` 为确切照片绑定。
/// 前景作为独立节点加入根，其变换取自源框当前变换（可随后独立移动/缩放/旋转）。
///
/// # Errors
/// 源框不存在、非画框、绑定非法或文档校验失败时返回稳定诊断码。
#[allow(clippy::too_many_arguments)]
pub fn adopt_foreground(
    document: &mut LayoutDocument,
    source_frame_id: u64,
    binding: PhotoBinding,
    mask: LayoutMaskRef,
    shadow: Option<LayoutShadow>,
    display_name: &str,
) -> Result<u64, LayoutDocumentError> {
    let source = find_frame_mut(&mut document.root, source_frame_id)
        .ok_or(LayoutDocumentError::FrameNotFound)?;
    let (framing, inner_pad_permille, transform) = match &source.kind {
        LayoutNodeKind::Frame {
            framing, border, ..
        } => (*framing, border.inner_pad_permille, source.transform),
        _ => return Err(LayoutDocumentError::FrameNotFound),
    };
    let mut max_id = crate::ROOT_NODE_ID;
    walk_max_id(&document.root, &mut max_id);
    let node_id = max_id + 1;
    document.root.children.push(LayoutNode {
        node_id,
        name: if display_name.is_empty() {
            format!("跨格主体 {node_id}")
        } else {
            display_name.to_string()
        },
        kind: LayoutNodeKind::Foreground(ForegroundContent {
            source_frame_id,
            binding: Some(binding),
            mask,
            framing,
            inner_pad_permille,
            shadow,
        }),
        transform,
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document.validate()?;
    Ok(node_id)
}

/// 编辑前景节点的外框变换（移动/缩放/旋转/翻转），一步确认。
///
/// 与 `edit_frame` 分开：前景是独立图层，编辑它不改变来源框或框内取景。
///
/// # Errors
/// 节点不存在、非前景、参数越界或文档校验失败时返回稳定诊断码。
pub fn edit_foreground_transform(
    document: &mut LayoutDocument,
    node_id: u64,
    edit: &FrameTransformEdit,
) -> Result<(), LayoutDocumentError> {
    let node =
        find_node_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    if !node.kind.is_foreground() {
        return Err(LayoutDocumentError::FrameNotFound);
    }
    apply_transform_edit(&mut node.transform, edit);
    document.validate()
}

/// V4-20 任务9 · 前景节点的部分编辑：外框变换、投影、显隐与锁定。
///
/// 与来源画框无关：编辑前景不改变源框绑定、框内取景或照片内容。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ForegroundEdit {
    pub transform: Option<FrameTransformEdit>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    /// 轮廓投影；`None` 保持当前投影。
    pub shadow: Option<crate::LayoutShadow>,
    /// 显式清除投影（与 `shadow` 同给时拒绝）。
    pub clear_shadow: bool,
}

/// 按节点 ID 编辑前景节点（变换／投影／显隐／锁定），随后整文档校验。
///
/// # Errors
/// 节点不存在、非前景、投影参数同时给出与清除、参数越界或编辑后文档非法时返回稳定诊断码。
pub fn edit_foreground_node(
    document: &mut LayoutDocument,
    node_id: u64,
    edit: &ForegroundEdit,
) -> Result<(), LayoutDocumentError> {
    if edit.clear_shadow && edit.shadow.is_some() {
        return Err(LayoutDocumentError::Border);
    }
    let node =
        find_node_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    if !node.kind.is_foreground() {
        return Err(LayoutDocumentError::FrameNotFound);
    }
    if let Some(transform) = edit.transform.as_ref() {
        apply_transform_edit(&mut node.transform, transform);
    }
    if let Some(visible) = edit.visible {
        node.visible = visible;
    }
    if let Some(locked) = edit.locked {
        node.locked = locked;
    }
    if (edit.clear_shadow || edit.shadow.is_some())
        && let LayoutNodeKind::Foreground(fg) = &mut node.kind
    {
        fg.shadow.clone_from(&edit.shadow);
    }
    document.validate()
}

fn apply_transform_edit(t: &mut crate::FrameTransform, edit: &FrameTransformEdit) {
    if let Some(v) = edit.x {
        t.x = v;
    }
    if let Some(v) = edit.y {
        t.y = v;
    }
    if let Some(v) = edit.width {
        t.width = v;
    }
    if let Some(v) = edit.height {
        t.height = v;
    }
    if let Some(v) = edit.angle_millideg {
        t.angle_millideg = v;
    }
    if let Some(v) = edit.flip_h {
        t.flip_h = v;
    }
    if let Some(v) = edit.flip_v {
        t.flip_v = v;
    }
}

fn find_node_mut(node: &mut LayoutNode, target: u64) -> Option<&mut LayoutNode> {
    if node.node_id == target {
        return Some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_node_mut(child, target) {
            return Some(found);
        }
    }
    None
}

fn walk_max_id(node: &LayoutNode, max: &mut u64) {
    *max = (*max).max(node.node_id);
    for child in &node.children {
        walk_max_id(child, max);
    }
}

fn find_frame_mut(node: &mut LayoutNode, target: u64) -> Option<&mut LayoutNode> {
    if node.node_id == target {
        return node.kind.is_frame().then_some(node);
    }
    for child in &mut node.children {
        if let Some(found) = find_frame_mut(child, target) {
            return Some(found);
        }
    }
    None
}

/// 自动落位结果：落在哪个框，是否新建了错开放置的框。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceAutoReport {
    pub frame_id: u64,
    pub created_frame: bool,
}

/// V4-19 任务6 · 「放入照片」的自动落位（一次确认）：
///
/// 1. `preferred` 指向可用空框时优先填入；
/// 2. 否则填对象顺序里的第一个可用空框；
/// 3. 无可用空框时新建错开放置的框：尺寸按画布与既有框相称取值，依次试用
///    错开的合法落点（允许局部重叠），新框在画布可辨认、可选中。
///
/// 用户明确指定的框已有内容时返回 `FrameOccupied`——换片是显式的预览确认
/// 动作（[`replace_frame_from_pending`]），不在此静默覆盖。
///
/// # Errors
/// 待放栏越界、指定的框已占用或文档非法时返回稳定诊断码。
pub fn place_pending_auto(
    document: &mut LayoutDocument,
    pending_index: usize,
    preferred: Option<u64>,
    binding: PhotoBinding,
) -> Result<PlaceAutoReport, LayoutDocumentError> {
    if pending_index >= document.pending.len() {
        return Err(LayoutDocumentError::Pending);
    }
    // 1) 指定的框：存在且已占用 → 换片须显式确认；空框 → 直接放入。
    if let Some(id) = preferred
        && let Some(node) = find_frame_mut(&mut document.root, id)
    {
        let occupied = match &node.kind {
            LayoutNodeKind::Frame { binding: slot, .. } => slot.is_some(),
            _ => false,
        };
        if occupied {
            return Err(LayoutDocumentError::FrameOccupied);
        }
        place_pending(document, pending_index, id, binding)?;
        return Ok(PlaceAutoReport {
            frame_id: id,
            created_frame: false,
        });
    }
    // 2) 对象顺序里的第一个可用空框。
    if let Some(id) = first_empty_frame_id(document) {
        place_pending(document, pending_index, id, binding)?;
        return Ok(PlaceAutoReport {
            frame_id: id,
            created_frame: false,
        });
    }
    // 3) 无可用空框：新建错开放置的框并放入。
    let transform = staggered_frame_transform(document);
    let mut max_id = crate::ROOT_NODE_ID;
    walk_max_id(&document.root, &mut max_id);
    let node_id = max_id + 1;
    document.root.children.push(LayoutNode {
        node_id,
        name: format!("照片框 {node_id}"),
        kind: LayoutNodeKind::Frame {
            framing: FrameFraming::default(),
            border: FrameBorder::default(),
            binding: Some(binding),
            mask: None,
        },
        transform,
        visible: true,
        locked: false,
        children: Vec::new(),
    });
    document.pending.remove(pending_index);
    document.validate()?;
    Ok(PlaceAutoReport {
        frame_id: node_id,
        created_frame: true,
    })
}

/// 对象顺序里的第一个空框 ID（层序遍历）。
fn first_empty_frame_id(document: &LayoutDocument) -> Option<u64> {
    fn walk(node: &LayoutNode, found: &mut Option<u64>) {
        if found.is_some() {
            return;
        }
        if let LayoutNodeKind::Frame { binding: None, .. } = &node.kind {
            *found = Some(node.node_id);
            return;
        }
        for child in &node.children {
            walk(child, found);
        }
    }
    let mut found = None;
    walk(&document.root, &mut found);
    found
}

/// 错开放置的框变换：尺寸与既有框相称（无框时按画布 1/3、4:3），落点从画布
/// 内容区依次按对角步进试错，允许局部重叠但整体不出画布。
fn staggered_frame_transform(document: &LayoutDocument) -> crate::FrameTransform {
    const STEP: i32 = 48;
    const MARGIN: i32 = 40;
    let canvas_w = i32::try_from(document.canvas_width).unwrap_or(0);
    let canvas_h = i32::try_from(document.canvas_height).unwrap_or(0);
    let (frames_w, frames_h, count) = frame_size_summary(&document.root);
    let (width, height) = if count > 0 {
        let w =
            (frames_w / i64::try_from(count).unwrap_or(1)).clamp(120, i64::from(canvas_w.max(120)));
        let h =
            (frames_h / i64::try_from(count).unwrap_or(1)).clamp(90, i64::from(canvas_h.max(90)));
        (
            u32::try_from(w).unwrap_or(120),
            u32::try_from(h).unwrap_or(90),
        )
    } else {
        let w = (canvas_w / 3).clamp(120, canvas_w.max(120));
        let h = ((w * 3) / 4).clamp(90, canvas_h.max(90));
        (
            u32::try_from(w).unwrap_or(120),
            u32::try_from(h).unwrap_or(90),
        )
    };
    // 错开落点：从内容区原点起按步进对角试错；允许重叠，只要求不出画布。
    for step in 0..64_i32 {
        let x = MARGIN + (step % 8) * STEP;
        let y = MARGIN + (step / 8) * STEP;
        if x + i32::try_from(width).unwrap_or(0) <= canvas_w
            && y + i32::try_from(height).unwrap_or(0) <= canvas_h
            && canvas_w > 0
        {
            return crate::FrameTransform {
                x,
                y,
                width,
                height,
                ..crate::FrameTransform::default()
            };
        }
    }
    crate::FrameTransform {
        x: MARGIN.max(0),
        y: MARGIN.max(0),
        width: width.clamp(1, u32::try_from(canvas_w.max(1)).unwrap_or(1)),
        height: height.clamp(1, u32::try_from(canvas_h.max(1)).unwrap_or(1)),
        ..crate::FrameTransform::default()
    }
}

/// 汇总既有画框的尺寸（求平均用）。
fn frame_size_summary(node: &LayoutNode) -> (i64, i64, u64) {
    let mut sum_w = 0_i64;
    let mut sum_h = 0_i64;
    let mut count = 0_u64;
    if node.kind.is_frame() {
        sum_w += i64::from(node.transform.width);
        sum_h += i64::from(node.transform.height);
        count += 1;
    }
    for child in &node.children {
        let (w, h, c) = frame_size_summary(child);
        sum_w += w;
        sum_h += h;
        count += c;
    }
    (sum_w, sum_h, count)
}

/// V4-19 任务6 · 指定框换片（一步确认）：把待放栏条目放入指定框，替换原内容。
///
/// 用户在预览确认后调用：保留该框的外框变换、边框样式与布局蒙版，只换内容
/// 绑定（空框即直接放入）；待放栏该条随之消费。取消则不调用，原样保留。
///
/// # Errors
/// 待放栏越界、节点不存在、非画框或文档非法时返回稳定诊断码。
pub fn replace_frame_from_pending(
    document: &mut LayoutDocument,
    pending_index: usize,
    node_id: u64,
    binding: PhotoBinding,
) -> Result<(), LayoutDocumentError> {
    if pending_index >= document.pending.len() {
        return Err(LayoutDocumentError::Pending);
    }
    let node =
        find_frame_mut(&mut document.root, node_id).ok_or(LayoutDocumentError::FrameNotFound)?;
    match &mut node.kind {
        LayoutNodeKind::Frame { binding: slot, .. } => {
            *slot = Some(binding);
        }
        _ => return Err(LayoutDocumentError::FrameNotFound),
    }
    document.pending.remove(pending_index);
    document.validate()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CaptionFieldValue, ExifFieldKind, FrameFraming, PendingPhoto};

    fn auto_binding(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 1,
            crop_width: 64,
            crop_height: 48,
            input_interpretation: "64:48".to_string(),
            imaging_deps: "dep".to_string(),
        }
    }

    fn doc_with_pending(count: usize) -> LayoutDocument {
        let mut doc = LayoutDocument::blank(1200, 900);
        doc.pending = (0..count)
            .map(|i| PendingPhoto {
                content_id: format!("p{i}"),
                variant_id: String::new(),
                revision: 1,
                display_name: format!("照片{i}"),
                item_id: String::new(),
                source_photo_id: String::new(),
                source_revision: 1,
                verified: true,
                unavailable_reason: String::new(),
            })
            .collect();
        doc
    }

    fn empty_frame(doc: &mut LayoutDocument, id: u64) {
        doc.root.children.push(LayoutNode {
            node_id: id,
            name: format!("框{id}"),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: crate::FrameTransform {
                x: 40,
                y: 40,
                width: 320,
                height: 240,
                ..crate::FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
    }

    #[test]
    fn auto_place_prefers_selected_then_first_empty_then_creates() {
        // 有空框且未指定：填第一个空框。
        let mut doc = doc_with_pending(2);
        empty_frame(&mut doc, 2);
        empty_frame(&mut doc, 3);
        let report = place_pending_auto(&mut doc, 0, None, auto_binding("x")).unwrap();
        assert_eq!(report.frame_id, 2, "未指定时填对象顺序第一个空框");
        assert!(!report.created_frame);
        // 指定第二个空框：优先填指定框。
        let report = place_pending_auto(&mut doc, 0, Some(3), auto_binding("y")).unwrap();
        assert_eq!(report.frame_id, 3);
        assert!(!report.created_frame);
        // 无空框：错开新建框并放入，新框可选中且超出旧框位置。
        let mut doc = doc_with_pending(1);
        let report = place_pending_auto(&mut doc, 0, None, auto_binding("z")).unwrap();
        assert!(report.created_frame);
        let frame = doc
            .root
            .children
            .iter()
            .find(|n| n.node_id == report.frame_id)
            .unwrap();
        assert!(frame.kind.is_frame());
        assert!(
            frame.transform.x >= 40 && frame.transform.y >= 40,
            "落点错开且在画布内"
        );
        assert!(doc.pending.is_empty(), "放入后消费待放项");
        assert!(doc.validate().is_ok());
    }

    #[test]
    fn auto_place_rejects_occupied_preferred() {
        let mut doc = doc_with_pending(2);
        empty_frame(&mut doc, 2);
        let report = place_pending_auto(&mut doc, 0, Some(2), auto_binding("a")).unwrap();
        assert_eq!(report.frame_id, 2);
        // 框已有内容：指定它须显式换片，不静默覆盖。
        let error = place_pending_auto(&mut doc, 0, Some(2), auto_binding("b")).unwrap_err();
        assert_eq!(error, LayoutDocumentError::FrameOccupied);
        assert_eq!(doc.pending.len(), 1, "拒绝时待放项保留");
    }

    #[test]
    fn replace_from_pending_keeps_frame_props_and_consumes_pending() {
        let mut doc = doc_with_pending(1);
        empty_frame(&mut doc, 2);
        // 先放入一张。
        place_pending_auto(&mut doc, 0, Some(2), auto_binding("first")).unwrap();
        doc.pending = vec![PendingPhoto {
            content_id: "second".to_string(),
            variant_id: String::new(),
            revision: 1,
            display_name: "second".to_string(),
            item_id: String::new(),
            source_photo_id: String::new(),
            source_revision: 1,
            verified: true,
            unavailable_reason: String::new(),
        }];
        let before = doc.root.children.iter().find(|n| n.node_id == 2).unwrap();
        let (x, y, w, h, border_before) = (
            before.transform.x,
            before.transform.y,
            before.transform.width,
            before.transform.height,
            matches!(
                &before.kind,
                LayoutNodeKind::Frame { border, .. } if *border == FrameBorder::default()
            ),
        );
        // 指定已占框换片：保留外框与样式，内容换绑。
        replace_frame_from_pending(&mut doc, 0, 2, auto_binding("second")).unwrap();
        let after = doc.root.children.iter().find(|n| n.node_id == 2).unwrap();
        assert_eq!(after.transform.x, x);
        assert_eq!(after.transform.y, y);
        assert_eq!(after.transform.width, w);
        assert_eq!(after.transform.height, h);
        assert!(border_before);
        assert_eq!(
            doc.root
                .children
                .iter()
                .find(|n| n.node_id == 2)
                .unwrap()
                .children
                .len(),
            0
        );
        assert!(doc.pending.is_empty(), "换片消费待放项");
        assert!(doc.validate().is_ok());
    }

    fn frame_doc() -> LayoutDocument {
        let mut doc = LayoutDocument::blank(1000, 800);
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "照片框 2".to_string(),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: crate::FrameBorder::default(),
                binding: None,
                mask: None,
            },
            transform: crate::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        doc
    }

    fn binding(cid: &str) -> PhotoBinding {
        PhotoBinding {
            content_id: cid.to_string(),
            variant_id: String::new(),
            revision: 3,
            crop_width: 6000,
            crop_height: 4000,
            input_interpretation: "srgb".to_string(),
            imaging_deps: "dep".to_string(),
        }
    }

    fn framing_of(doc: &LayoutDocument) -> FrameFraming {
        if let LayoutNodeKind::Frame { framing, .. } = &doc.root.children[0].kind {
            *framing
        } else {
            unreachable!()
        }
    }

    #[test]
    fn framing_edit_changes_only_requested_fields() {
        let mut doc = frame_doc();
        let edit = FrameEdit {
            framing: Some(FrameFramingEdit {
                fit: Some(FrameFit::Adapt),
                center_x_permille: Some(320),
                ..FrameFramingEdit::default()
            }),
            ..FrameEdit::default()
        };
        edit_frame(&mut doc, 2, &edit).unwrap();
        let f = framing_of(&doc);
        assert_eq!(f.fit, FrameFit::Adapt);
        assert_eq!(f.center_x_permille, 320);
        assert_eq!(f.center_y_permille, 500, "未给出的取景字段保持不变");
        assert_eq!(f.scale_percent, 100);
    }

    #[test]
    fn transform_edit_is_independent_of_framing() {
        let mut doc = frame_doc();
        let edit = FrameEdit {
            transform: Some(FrameTransformEdit {
                x: Some(120),
                angle_millideg: Some(45000),
                ..FrameTransformEdit::default()
            }),
            ..FrameEdit::default()
        };
        edit_frame(&mut doc, 2, &edit).unwrap();
        assert_eq!(doc.root.children[0].transform.x, 120);
        assert_eq!(doc.root.children[0].transform.angle_millideg, 45000);
        assert_eq!(
            framing_of(&doc),
            FrameFraming::default(),
            "框外变换不改框内取景"
        );
    }

    #[test]
    fn out_of_range_edit_is_rejected_without_commit() {
        let mut doc = frame_doc();
        let before = doc.identity();
        let edit = FrameEdit {
            framing: Some(FrameFramingEdit {
                scale_percent: Some(900),
                ..FrameFramingEdit::default()
            }),
            ..FrameEdit::default()
        };
        assert!(edit_frame(&mut doc, 2, &edit).is_err());
        // 内存副本已被改坏，但 identity 变化证明校验确实拦下；调用方丢弃该副本即可。
        assert_ne!(doc.identity(), before);
    }

    #[test]
    fn border_edit_preserves_zero_values_and_validates_ranges() {
        let mut doc = frame_doc();
        let edit = FrameEdit {
            border: Some(FrameBorderEdit {
                radius_permille: Some(250),
                stroke_permille: Some(0),
                stroke_color: Some(crate::LinearRgb {
                    r: 1.0,
                    g: 0.5,
                    b: 0.25,
                }),
                ..FrameBorderEdit::default()
            }),
            ..FrameEdit::default()
        };
        edit_frame(&mut doc, 2, &edit).unwrap();
        let border = match &doc.root.children[0].kind {
            LayoutNodeKind::Frame { border, .. } => *border,
            _ => unreachable!(),
        };
        assert_eq!(border.radius_permille, 250);
        assert_eq!(border.stroke_permille, 0, "合法零描边原样保存");
        assert_eq!(border.stroke_color.r, 1.0);

        let invalid = FrameEdit {
            border: Some(FrameBorderEdit {
                stroke_permille: Some(201),
                ..FrameBorderEdit::default()
            }),
            ..FrameEdit::default()
        };
        assert!(edit_frame(&mut doc, 2, &invalid).is_err());
    }

    #[test]
    fn missing_or_non_frame_node_is_rejected() {
        let mut doc = frame_doc();
        assert_eq!(
            edit_frame(&mut doc, 99, &FrameEdit::default()),
            Err(LayoutDocumentError::FrameNotFound)
        );
        assert_eq!(
            replace_frame_binding(&mut doc, 1, Some(binding("abc"))),
            Err(LayoutDocumentError::FrameNotFound)
        );
    }

    #[test]
    fn replace_binding_swaps_and_clears() {
        let mut doc = frame_doc();
        replace_frame_binding(&mut doc, 2, Some(binding("first"))).unwrap();
        assert!(matches!(
            &doc.root.children[0].kind,
            LayoutNodeKind::Frame { binding: Some(b), .. } if b.content_id == "first"
        ));
        replace_frame_binding(&mut doc, 2, Some(binding("second"))).unwrap();
        assert!(matches!(
            &doc.root.children[0].kind,
            LayoutNodeKind::Frame { binding: Some(b), .. } if b.content_id == "second"
        ));
        replace_frame_binding(&mut doc, 2, None).unwrap();
        assert!(matches!(
            &doc.root.children[0].kind,
            LayoutNodeKind::Frame { binding: None, .. }
        ));
    }

    #[test]
    fn place_pending_consumes_entry_and_fills_empty_frame() {
        let mut doc = frame_doc();
        doc.pending.push(crate::PendingPhoto {
            content_id: "cid-a".to_string(),
            variant_id: String::new(),
            revision: 3,
            display_name: "甲".to_string(),
            ..PendingPhoto::default()
        });
        doc.pending.push(crate::PendingPhoto {
            content_id: "cid-b".to_string(),
            variant_id: String::new(),
            revision: 5,
            display_name: "乙".to_string(),
            ..PendingPhoto::default()
        });
        place_pending(&mut doc, 0, 2, binding("cid-a")).unwrap();
        assert_eq!(doc.pending.len(), 1, "放入后该条从待放栏移除");
        assert_eq!(doc.pending[0].content_id, "cid-b", "顺序保持");
        assert!(matches!(
            &doc.root.children[0].kind,
            LayoutNodeKind::Frame { binding: Some(b), .. } if b.content_id == "cid-a"
        ));
    }

    #[test]
    fn place_pending_rejects_occupied_frame_and_bad_index() {
        let mut doc = frame_doc();
        doc.pending.push(crate::PendingPhoto {
            content_id: "cid-a".to_string(),
            variant_id: String::new(),
            revision: 3,
            display_name: "甲".to_string(),
            ..PendingPhoto::default()
        });
        place_pending(&mut doc, 0, 2, binding("cid-a")).unwrap();
        doc.pending.push(crate::PendingPhoto {
            content_id: "cid-b".to_string(),
            variant_id: String::new(),
            revision: 5,
            display_name: "乙".to_string(),
            ..PendingPhoto::default()
        });
        assert_eq!(
            place_pending(&mut doc, 0, 2, binding("cid-b")),
            Err(LayoutDocumentError::FrameOccupied)
        );
        assert_eq!(
            place_pending(&mut doc, 9, 2, binding("cid-b")),
            Err(LayoutDocumentError::Pending)
        );
    }

    #[test]
    fn adopt_foreground_copies_source_mapping_and_is_independent() {
        let mut doc = frame_doc();
        // 给源框设置非默认取景与内边距。
        if let LayoutNodeKind::Frame {
            framing, border, ..
        } = &mut doc.root.children[0].kind
        {
            *framing = FrameFraming {
                fit: crate::FrameFit::Adapt,
                scale_percent: 150,
                center_x_permille: 300,
                center_y_permille: 700,
            };
            border.inner_pad_permille = 30;
        }
        doc.root.children[0].transform.x = 50;
        doc.root.children[0].transform.y = 60;
        let mask = LayoutMaskRef {
            object_id: "obj".to_string(),
            content_id: "hash".to_string(),
            enabled: true,
            inset: 0,
            feather: 2,
        };
        let fg_id =
            adopt_foreground(&mut doc, 2, binding("src"), mask.clone(), None, "主体").unwrap();
        assert!(fg_id > 2);
        let fg = doc
            .root
            .children
            .iter()
            .find(|n| n.node_id == fg_id)
            .unwrap();
        match &fg.kind {
            LayoutNodeKind::Foreground(content) => {
                assert_eq!(content.source_frame_id, 2);
                assert_eq!(content.inner_pad_permille, 30);
                assert_eq!(content.framing.scale_percent, 150);
                assert_eq!(content.mask, mask);
            }
            _ => panic!("应为前景节点"),
        }
        // 初次放置与源框对齐；随后独立移动前景不改源框。
        assert_eq!(fg.transform.x, 50);
        let source_x = doc.root.children[0].transform.x;
        edit_foreground_transform(
            &mut doc,
            fg_id,
            &FrameTransformEdit {
                x: Some(200),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            doc.root.children[0].transform.x, source_x,
            "源框不受前景移动影响"
        );
    }

    #[test]
    fn adopt_foreground_rejects_missing_source() {
        let mut doc = frame_doc();
        let mask = LayoutMaskRef {
            object_id: "obj".to_string(),
            content_id: "hash".to_string(),
            enabled: true,
            inset: 0,
            feather: 0,
        };
        assert_eq!(
            adopt_foreground(&mut doc, 99, binding("src"), mask, None, ""),
            Err(LayoutDocumentError::FrameNotFound)
        );
    }

    #[test]
    fn text_and_shape_edit_with_visibility_and_layer() {
        let mut doc = doc_with_pending(0);
        // 文字节点。
        doc.root.children.push(LayoutNode {
            node_id: 2,
            name: "标题".to_string(),
            kind: LayoutNodeKind::Text(crate::TextContent {
                lines: vec!["旧文案".to_string()],
                font_size: 24,
                ..crate::TextContent::default()
            }),
            transform: crate::FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        // 文字内容与字号一步编辑；零值中心合法。
        edit_text_node(
            &mut doc,
            2,
            &TextEdit {
                lines: Some(vec![
                    "山与湖 · 夏".to_string(),
                    "LumiCraft 2026".to_string(),
                ]),
                font_size: Some(72),
                ..TextEdit::default()
            },
        )
        .unwrap();
        match &doc.root.children[0].kind {
            LayoutNodeKind::Text(text) => {
                assert_eq!(text.lines.len(), 2);
                assert_eq!(text.lines[0], "山与湖 · 夏");
                assert_eq!(text.font_size, 72);
            }
            _ => panic!("应为文字节点"),
        }
        // 形状：加入椭圆（有填充），隐藏后可见性保持。
        let shape_id = add_shape(
            &mut doc,
            crate::ShapeKind::Ellipse,
            crate::FrameTransform {
                x: 40,
                y: 40,
                width: 200,
                height: 120,
                ..crate::FrameTransform::default()
            },
            Some(crate::LinearRgb {
                r: 1.0,
                g: 0.8,
                b: 0.4,
            }),
            None,
            0,
            "",
        )
        .unwrap();
        edit_shape_node(
            &mut doc,
            shape_id,
            &ShapeEdit {
                visible: Some(false),
                ..ShapeEdit::default()
            },
        )
        .unwrap();
        let shape = doc
            .root
            .children
            .iter()
            .find(|n| n.node_id == shape_id)
            .unwrap();
        assert!(!shape.visible, "隐藏生效");
        // 重新显示。
        edit_shape_node(
            &mut doc,
            shape_id,
            &ShapeEdit {
                visible: Some(true),
                ..ShapeEdit::default()
            },
        )
        .unwrap();
        // 形状无填充也无描边 → 拒绝（失败编辑不提交：在副本上验证后丢弃）。
        let mut probe = doc.clone();
        let error = edit_shape_node(
            &mut probe,
            shape_id,
            &ShapeEdit {
                clear_fill: Some(true),
                ..ShapeEdit::default()
            },
        );
        assert_eq!(error.unwrap_err(), LayoutDocumentError::Shape);
        drop(probe);
        assert!(doc.validate().is_ok());
    }

    #[test]
    fn add_shape_rejects_invalid_and_text_edit_rejects_wrong_kind() {
        let mut doc = doc_with_pending(0);
        // 线条必须带描边。
        let line = add_shape(
            &mut doc,
            crate::ShapeKind::Line,
            crate::FrameTransform::default(),
            None,
            Some(crate::LinearRgb::default()),
            20,
            "",
        )
        .unwrap();
        assert!(doc.validate().is_ok());
        // 文字编辑打到形状节点 → 节点不存在（类型不符）。
        let error = edit_text_node(&mut doc, line, &TextEdit::default());
        assert_eq!(error.unwrap_err(), LayoutDocumentError::FrameNotFound);
        // 无填充无描边的形状加入被拒。
        let error = add_shape(
            &mut doc,
            crate::ShapeKind::Rect,
            crate::FrameTransform::default(),
            None,
            None,
            0,
            "",
        );
        assert_eq!(error.unwrap_err(), LayoutDocumentError::Shape);
    }

    #[test]
    #[allow(clippy::too_many_lines)]
    fn add_and_edit_caption_roundtrip_fields_style_and_missing_policy() {
        let mut doc = doc_with_pending(0);
        empty_frame(&mut doc, 2);
        // 非画框来源被拒。
        let error = add_caption(&mut doc, 99, crate::FrameTransform::default(), "");
        assert_eq!(error.unwrap_err(), LayoutDocumentError::Caption);
        let id = add_caption(
            &mut doc,
            2,
            crate::FrameTransform {
                x: 40,
                y: 300,
                width: 320,
                height: 60,
                ..crate::FrameTransform::default()
            },
            "",
        )
        .unwrap();
        let node = doc.root.children.iter().find(|n| n.node_id == id).unwrap();
        assert_eq!(node.name, format!("题签 {id}"));
        match &node.kind {
            LayoutNodeKind::Caption(caption) => {
                assert_eq!(caption.source_frame_id, 2);
                assert_eq!(
                    caption.fields.iter().map(|f| f.kind).collect::<Vec<_>>(),
                    vec![
                        ExifFieldKind::Camera,
                        ExifFieldKind::FocalLength,
                        ExifFieldKind::Aperture,
                        ExifFieldKind::Shutter,
                        ExifFieldKind::Iso,
                    ]
                );
                assert_eq!(caption.style.font_size, 24);
                assert_eq!(caption.missing, CaptionMissingPolicy::Omit);
            }
            _ => panic!("应为题签"),
        }
        // 编辑字段：增、删、排序、格式与三种取值方式（手动含留空）。
        let fields = vec![
            CaptionField {
                kind: ExifFieldKind::Date,
                format: "{v}".to_string(),
                value: CaptionFieldValue::Auto,
            },
            CaptionField {
                kind: ExifFieldKind::Lens,
                format: String::new(),
                value: CaptionFieldValue::Manual(String::new()),
            },
            CaptionField {
                kind: ExifFieldKind::Iso,
                format: "ISO {v}".to_string(),
                value: CaptionFieldValue::Hidden,
            },
        ];
        edit_caption_node(
            &mut doc,
            id,
            &CaptionEdit {
                fields: Some(fields.clone()),
                font_family: Some("PingFang SC".to_string()),
                font_weight: Some(500),
                font_size: Some(30),
                letter_spacing_permille: Some(10),
                line_height_permille: Some(1300),
                color: Some(crate::LinearRgb {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                }),
                align: Some(crate::TextAlign::Right),
                wrap: Some(false),
                missing: Some(CaptionMissingPolicy::Placeholder("—".to_string())),
                transform: Some(FrameTransformEdit {
                    y: Some(320),
                    ..FrameTransformEdit::default()
                }),
                ..CaptionEdit::default()
            },
        )
        .unwrap();
        let node = doc.root.children.iter().find(|n| n.node_id == id).unwrap();
        assert_eq!(node.transform.y, 320);
        match &node.kind {
            LayoutNodeKind::Caption(caption) => {
                assert_eq!(caption.fields, fields);
                assert_eq!(caption.style.font_family, "PingFang SC");
                assert_eq!(caption.style.font_size, 30);
                assert_eq!(caption.style.align, crate::TextAlign::Right);
                assert_eq!(
                    caption.missing,
                    CaptionMissingPolicy::Placeholder("—".to_string())
                );
            }
            _ => panic!("应为题签"),
        }
        // 空字段表 → 拒绝（失败编辑不提交：在副本上验证）。
        let mut probe = doc.clone();
        let error = edit_caption_node(
            &mut probe,
            id,
            &CaptionEdit {
                fields: Some(Vec::new()),
                ..CaptionEdit::default()
            },
        );
        assert_eq!(error.unwrap_err(), LayoutDocumentError::Caption);
        // 换成不存在的来源框 → 拒绝。
        let mut probe = doc.clone();
        let error = edit_caption_node(
            &mut probe,
            id,
            &CaptionEdit {
                source_frame_id: Some(77),
                ..CaptionEdit::default()
            },
        );
        assert_eq!(error.unwrap_err(), LayoutDocumentError::Caption);
        // 编辑文字节点走题签入口 → 类型不符。
        let text_id = crate::add_shape(
            &mut doc,
            crate::ShapeKind::Rect,
            crate::FrameTransform::default(),
            Some(crate::LinearRgb::default()),
            None,
            0,
            "",
        )
        .unwrap();
        let error = edit_caption_node(&mut doc, text_id, &CaptionEdit::default());
        assert_eq!(error.unwrap_err(), LayoutDocumentError::FrameNotFound);
        assert!(doc.validate().is_ok());
    }
}
