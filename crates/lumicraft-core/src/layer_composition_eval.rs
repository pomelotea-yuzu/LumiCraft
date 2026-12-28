//! V3-22 · 图层树求值：把一棵树在 O 网格上求成扩展线性工作图。
//!
//! 分工：本模块只做「几何采样 + 混合 + 剪贴 + 效果写回」，全部数学来自
//! [`crate::layer_composition_ops`]。逐像素的蒙版覆盖、修复供体色与覆盖、调整处理色
//! 由服务按确切修订与已核验对象求值后，以场的形式传入；Core 不读文件、不调用模型。
//!
//! 语义（设计 §5）：
//! - 组先在透明底上合成子层，再作为一个对象与外部混合；
//! - 内容层的放置从自身中心出发：翻转、等比缩放、旋转、平移到父级，反向双线性取样；
//! - 效果行（调整／修复）缩进在作用对象下，顺序作用，保持目标 alpha；
//! - 剪贴层只在指定底层轮廓内生效，连续剪贴共享同一底层；
//! - 预览与导出共用本求值器，不存在第二套成像算法。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    clippy::items_after_statements,
    reason = "O 网格坐标与千分比/毫度换算在安全域内；局部 Layer 类型紧邻使用处声明更清晰"
)]

use crate::layer_composition::{
    LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
};

/// 一份已装配的图层树绑定：树本体（进配方身份）+ 逐像素求值场（素材/覆盖/供体色）。
/// 树内容身份已在节点的 `content_id` 里进入快照身份；注入的场只需与之一致，不改身份。
#[derive(Debug, Clone, PartialEq)]
pub struct LayerTreeBinding {
    pub tree: LayerComposition,
    pub inputs: TreeInputs,
}

impl LayerTreeBinding {
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.tree.is_effective()
    }
}
use crate::layer_composition_ops::{
    apply_stroke_over, blend_channel, clip_writeback, defringe_rgba, soften_rgba, source_over_rgba,
    stroke_alpha,
};

/// 一个节点的已解码素材（非预乘线性 RGBA）。
#[derive(Debug, Clone, PartialEq)]
pub struct NodeAsset {
    pub node_id: u64,
    pub width: u32,
    pub height: u32,
    /// 长度恰为 `width × height × 4`。
    pub samples: Vec<f32>,
}

/// 一个效果行的逐像素求值场（由服务按引用求值后提供）。
#[derive(Debug, Clone, PartialEq)]
pub struct NodeField {
    /// 效果节点 ID。
    pub node_id: u64,
    /// 逐像素有效覆盖 0…1（修复的 `w`，调整的 1 或 0），长度 = 像素数。
    pub coverage: Vec<f32>,
    /// 逐像素未加权处理色（修复的 `s = P/w`、调整的 `s`），长度 = 像素数。
    pub processed: Vec<[f32; 3]>,
}

/// 一个内容节点蒙版的逐像素覆盖（由服务按覆盖对象求值后提供）。
#[derive(Debug, Clone, PartialEq)]
pub struct NodeMask {
    pub node_id: u64,
    /// 逐像素覆盖 0…1，长度 = 像素数。
    pub coverage: Vec<f32>,
}

/// 求值输入：已解码素材、效果场与蒙版场。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TreeInputs {
    pub assets: Vec<NodeAsset>,
    pub fields: Vec<NodeField>,
    pub masks: Vec<NodeMask>,
}

const SAMPLES: usize = 4;

/// 在 O 网格上求值一棵树。`frame` 入参是当前照片已成像的工作图（非预乘线性 RGBA），
/// 出参是整幅作品的合成结果；未启用或空树时原样保留。
///
/// # Errors
///
/// 帧长度与 O 尺寸不符、素材尺寸/长度非法、场长度与像素数不符时返回稳定错误码。
pub fn compose_tree_on_o_grid(
    frame: &mut [f32],
    o_width: u32,
    o_height: u32,
    tree: &LayerComposition,
    inputs: &TreeInputs,
) -> Result<(), &'static str> {
    if !tree.is_effective() {
        return Ok(());
    }
    let pixels = o_width as usize * o_height as usize;
    if o_width == 0 || o_height == 0 || frame.len() != pixels * SAMPLES {
        return Err("layer_eval.frame_length");
    }
    validate_inputs(inputs, pixels)?;
    crate::lens_metrics::tree_compose();
    let mut out = eval_children(&tree.root, o_width, o_height, frame, inputs)?;
    // 根合成完成后执行整幅调整行：与层内/组内调整共用同一算子（设计 §4）。
    for effect in tree.root.children.iter().filter(|n| n.kind.is_effect()) {
        apply_adjustment(&mut out, effect, o_width, o_height, inputs);
    }
    frame.copy_from_slice(&out);
    Ok(())
}

/// 按真实活跃节点、蒙版与效果估算图层树求值新增的 O 网格工作缓冲峰值
/// （不含上层已持有的输入 O 帧）。
/// 隐藏、停用及未激活的受管背景不分配缓冲，也不计入估算；结果供服务层分配前预算。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LayerTreeWorkEstimate {
    pub active_layers: u32,
    pub hidden_layers: u32,
    pub active_masks: u32,
    pub active_effects: u32,
    pub bytes: u64,
}

#[must_use]
pub fn layer_tree_work_estimate(
    tree: &LayerComposition,
    inputs: &TreeInputs,
    ow: u32,
    oh: u32,
) -> Option<LayerTreeWorkEstimate> {
    let pixels = u64::from(ow).checked_mul(u64::from(oh))?;
    if pixels == 0 {
        return Some(LayerTreeWorkEstimate::default());
    }
    let mut out = LayerTreeWorkEstimate::default();
    let root_peak = tree_parent_peak(&tree.root, inputs, pixels, &mut out)?;
    // 输入 O 帧由上层工作图持有并另行计账；这里只统计求值新增的根累计、活动层与瞬时缓冲。
    out.bytes = pixels.checked_mul(root_peak)?;
    Some(out)
}

fn active_effect_count(node: &LayerNode) -> u32 {
    u32::try_from(
        node.children
            .iter()
            .filter(|n| n.kind.is_effect() && n.visible && n.opacity > 0)
            .count(),
    )
    .unwrap_or(u32::MAX)
}

/// 单个活跃层求值时的瞬时附加缓冲（字节/像素）：投影、描边、去边与调整柔化顺序执行，取最大者。
fn layer_node_temps(node: &LayerNode) -> u64 {
    let mut temps = 0u64;
    let has_shadow = node
        .shadow
        .as_ref()
        .is_some_and(|s| s.enabled && s.density_percent > 0);
    let has_stroke = node
        .stroke
        .as_ref()
        .is_some_and(|s| s.enabled && s.width_permille > 0 && s.opacity_percent > 0);
    if has_shadow {
        temps = temps.max(8);
    }
    if has_stroke {
        temps = temps.max(8);
    }
    if has_stroke && has_shadow {
        // 描边标量 alpha 保留到投影就地叠加完成后再合入。
        temps = temps.max(12);
    }
    if node.mask.as_ref().is_some_and(|m| m.enabled && m.defringe) {
        temps = temps.max(16);
    }
    if active_effect_count(node) > 0 {
        temps = temps.max(56);
    }
    temps
}

#[allow(
    clippy::too_many_lines,
    reason = "逐节点核对受管背景、剪贴、蒙版与瞬时缓冲持有期"
)]
fn tree_parent_peak(
    parent: &LayerNode,
    inputs: &TreeInputs,
    pixels: u64,
    out: &mut LayerTreeWorkEstimate,
) -> Option<u64> {
    let mask_nonzero = |subject_id: u64| -> bool {
        inputs.masks.iter().any(|mask| {
            mask.node_id == subject_id
                && mask.coverage.len() as u64 == pixels
                && mask.coverage.iter().any(|weight| *weight > 0.0)
        })
    };
    struct ChildDesc<'a> {
        node: &'a LayerNode,
        hidden: bool,
        suppress_mask: bool,
    }
    let mut children = Vec::new();
    for child in &parent.children {
        if child.kind.is_effect() {
            continue;
        }
        let is_managed_background = child.background_for.is_some();
        let active_background = child.background_for.filter(|subject_id| {
            parent
                .children
                .iter()
                .any(|sibling| sibling.id == *subject_id && sibling.kind.is_content())
                && mask_nonzero(*subject_id)
        });
        let has_any_background = parent
            .children
            .iter()
            .any(|sibling| sibling.kind.is_content() && sibling.background_for == Some(child.id));
        let suppress_mask = has_any_background && !mask_nonzero(child.id);
        let hidden = !child.visible
            || child.opacity == 0
            || (is_managed_background && active_background.is_none());
        children.push(ChildDesc {
            node: child,
            hidden,
            suppress_mask,
        });
    }
    // 有效剪贴层在底层活跃时随底层一起写回，不单独增加峰值。
    let mut handled_clip = vec![false; children.len()];
    for (index, child) in children.iter().enumerate() {
        let Some(base_id) = child.node.clip_to else {
            continue;
        };
        if children
            .iter()
            .position(|item| item.node.id == base_id)
            .is_some_and(|base| base != index)
        {
            handled_clip[index] = true;
        }
    }
    let mut max_child = 0u64;
    for (index, child) in children.iter().enumerate() {
        if child.hidden {
            out.hidden_layers = out.hidden_layers.saturating_add(1);
            continue;
        }
        out.active_layers = out.active_layers.saturating_add(1);
        if !child.suppress_mask
            && inputs
                .masks
                .iter()
                .any(|mask| mask.node_id == child.node.id && mask.coverage.len() as u64 == pixels)
        {
            out.active_masks = out.active_masks.saturating_add(1);
        }
        let effects = active_effect_count(child.node);
        out.active_effects = out.active_effects.saturating_add(effects);
        let temps = layer_node_temps(child.node);
        let own_peak = 16u64.checked_add(temps)?;
        let child_peak = if matches!(child.node.kind, LayerKind::Group) {
            let inner = tree_parent_peak(child.node, inputs, pixels, out)?;
            inner.checked_add(if transform_is_identity(&child.node.transform) {
                0
            } else {
                16
            })?
        } else {
            own_peak
        };
        if handled_clip[index] {
            // 已由底层消费，不单独占峰值（其缓冲和瞬时量已计入底层剪贴峰值）。
            continue;
        }
        let mut peak_for = child_peak;
        for (clip_index, clip) in children.iter().enumerate() {
            if !handled_clip[clip_index] || clip.node.clip_to != Some(child.node.id) || clip.hidden
            {
                continue;
            }
            let clip_peak = 16u64.checked_add(layer_node_temps(clip.node))?;
            // 底层缓冲保持到剪贴写回完成。
            peak_for = peak_for.max(16u64.checked_add(clip_peak)?);
        }
        max_child = max_child.max(peak_for);
    }
    for effect in parent.children.iter().filter(|n| n.kind.is_effect()) {
        if effect.visible && effect.opacity > 0 {
            out.active_effects = out.active_effects.saturating_add(1);
        }
    }
    16u64.checked_add(max_child)
}

fn validate_inputs(inputs: &TreeInputs, pixels: usize) -> Result<(), &'static str> {
    for asset in &inputs.assets {
        if asset.width == 0
            || asset.height == 0
            || asset.samples.len() != asset.width as usize * asset.height as usize * SAMPLES
        {
            return Err("layer_eval.asset_shape");
        }
    }
    for field in &inputs.fields {
        if field.coverage.len() != pixels || field.processed.len() != pixels {
            return Err("layer_eval.field_length");
        }
    }
    for mask in &inputs.masks {
        if mask.coverage.len() != pixels {
            return Err("layer_eval.mask_length");
        }
    }
    Ok(())
}

/// 递归求值一个父节点的内容子层：透明底合成，返回 O 网格非预乘 RGBA。
/// 按活跃节点流式求值：每层缓冲在合成或剪贴写回后立即释放，隐藏层不分配整屏缓冲。
#[allow(
    clippy::too_many_lines,
    reason = "子层求值、受管背景关系与剪贴流式合成集中展开"
)]
fn eval_children(
    parent: &LayerNode,
    ow: u32,
    oh: u32,
    photo: &[f32],
    inputs: &TreeInputs,
) -> Result<Vec<f32>, &'static str> {
    let pixels = ow as usize * oh as usize;
    let mut acc = vec![0.0f32; pixels * SAMPLES];

    struct LayerDesc<'a> {
        node: &'a LayerNode,
        opacity: u8,
        blend: crate::layer_composition::LayerBlendMode,
        clip_to: Option<u64>,
        active_background: Option<u64>,
        hidden: bool,
        suppress_mask: bool,
    }
    let subject_mask_active = |subject_id: u64| -> bool {
        let Some(subject) = parent
            .children
            .iter()
            .find(|child| child.id == subject_id && child.kind.is_content())
        else {
            return false;
        };
        if !subject.mask.as_ref().is_some_and(|mask| mask.enabled) {
            return false;
        }
        inputs.masks.iter().any(|mask| {
            mask.node_id == subject_id
                && mask.coverage.len() == pixels
                && mask.coverage.iter().any(|weight| *weight > 0.0)
        })
    };
    let mut layers: Vec<LayerDesc<'_>> = Vec::new();
    for child in &parent.children {
        if child.kind.is_effect() {
            continue;
        }
        let is_managed_background = child.background_for.is_some();
        let active_background = child.background_for.filter(|subject_id| {
            parent
                .children
                .iter()
                .any(|sibling| sibling.id == *subject_id && sibling.kind.is_content())
                && subject_mask_active(*subject_id)
        });
        let has_any_background = parent
            .children
            .iter()
            .any(|sibling| sibling.kind.is_content() && sibling.background_for == Some(child.id));
        // 作为背景的主体若没有非空有效蒙版：关系未生效，保留其原有不透明/普通蒙版行为。
        let suppress_mask = has_any_background && !subject_mask_active(child.id);
        let hidden = !child.visible
            || child.opacity == 0
            || (is_managed_background && active_background.is_none());
        layers.push(LayerDesc {
            node: child,
            opacity: child.opacity,
            blend: child.blend,
            clip_to: child.clip_to,
            active_background: active_background.filter(|_| !hidden),
            hidden,
            suppress_mask,
        });
    }
    // 生效的受管背景移到对应主体正下方：避免背景层位于主体上方遮住主体，
    // 也保证只从主体裁出的透明区域露出背景。
    let mut cursor = 0;
    while cursor < layers.len() {
        let Some(subject) = layers[cursor].active_background else {
            cursor += 1;
            continue;
        };
        let mut background = layers.remove(cursor);
        background.active_background = None;
        let insert_at = layers
            .iter()
            .position(|layer| layer.node.id == subject)
            .unwrap_or(cursor.min(layers.len()));
        layers.insert(insert_at, background);
        cursor = insert_at + 1;
    }

    // 有效剪贴层在其底层求值时一并写回；无效/自引用的剪贴层按普通层参与合成。
    let mut clip_targets: Vec<Vec<usize>> = vec![Vec::new(); layers.len()];
    let mut handled_clip = vec![false; layers.len()];
    for (index, layer) in layers.iter().enumerate() {
        let Some(base_id) = layer.clip_to else {
            continue;
        };
        if let Some(base_index) = layers.iter().position(|item| item.node.id == base_id)
            && base_index != index
        {
            clip_targets[base_index].push(index);
            handled_clip[index] = true;
        }
    }
    let mut consumed = vec![false; layers.len()];
    for index in 0..layers.len() {
        if consumed[index] || handled_clip[index] {
            continue;
        }
        let desc = &layers[index];
        let mut buf = if desc.hidden {
            Vec::new()
        } else {
            eval_layer_buffer(desc.node, desc.suppress_mask, ow, oh, photo, inputs)?
        };
        if !clip_targets[index].is_empty() {
            if buf.is_empty() {
                // 隐藏或空底层没有轮廓：依赖它的剪贴层保持不可见。
                for &clip_index in &clip_targets[index] {
                    consumed[clip_index] = true;
                }
            } else {
                for &clip_index in &clip_targets[index] {
                    consumed[clip_index] = true;
                    let clip_desc = &layers[clip_index];
                    if clip_desc.hidden {
                        continue;
                    }
                    let clip_buf = eval_layer_buffer(
                        clip_desc.node,
                        clip_desc.suppress_mask,
                        ow,
                        oh,
                        photo,
                        inputs,
                    )?;
                    if clip_buf.is_empty() {
                        continue;
                    }
                    let opacity = f32::from(clip_desc.opacity) / 100.0;
                    let mode = clip_desc.blend;
                    for i in 0..pixels {
                        let w = clip_buf[i * SAMPLES + 3].clamp(0.0, 1.0) * opacity;
                        if w <= 0.0 {
                            continue;
                        }
                        for channel in 0..3 {
                            let bottom = buf[i * SAMPLES + channel];
                            let clip_color = clip_buf[i * SAMPLES + channel];
                            buf[i * SAMPLES + channel] =
                                clip_writeback(bottom, clip_color, w, mode);
                        }
                        // 底层 alpha 不变：保持底层轮廓，连续剪贴不越剪越薄。
                    }
                }
            }
        }
        if !buf.is_empty() {
            composite_layer_into(&mut acc, &buf, pixels, desc.opacity, desc.blend);
        }
    }
    Ok(acc)
}

fn eval_layer_buffer(
    child: &LayerNode,
    suppress_mask: bool,
    ow: u32,
    oh: u32,
    photo: &[f32],
    inputs: &TreeInputs,
) -> Result<Vec<f32>, &'static str> {
    let mut buf = eval_content(child, ow, oh, photo, inputs)?;
    if buf.is_empty() {
        return Ok(buf);
    }
    for effect in child.children.iter().filter(|n| n.kind.is_effect()) {
        apply_effect(&mut buf, effect, ow, oh, inputs);
    }
    if !suppress_mask && let Some(mask) = inputs.masks.iter().find(|m| m.node_id == child.id) {
        for (i, weight) in mask.coverage.iter().enumerate() {
            buf[i * SAMPLES + 3] *= weight.clamp(0.0, 1.0);
        }
    }
    // 去边色：蒙版开启时只在半透明窄边向内色渐变（层蒙版从树节点读取）。
    if child.mask.as_ref().is_some_and(|m| m.enabled && m.defringe) {
        buf = defringe_rgba(&buf, ow, oh, 1.0, 3);
    }
    // 描边与投影都从含蒙版、去边色后的原内容覆盖派生，可独立启停。
    // 描边只保留标量 alpha 场（不物化整屏 RGBA）；投影标量模糊后就地叠到对象下方；
    // 最后描边叠在最上方，保证描边不受投影轮廓影响。
    let stroke_alpha = child
        .stroke
        .as_ref()
        .filter(|s| s.enabled && s.width_permille > 0 && s.opacity_percent > 0)
        .map(|stroke| (stroke, stroke_alpha(&buf, ow, oh, stroke)));
    if let Some(shadow) = child
        .shadow
        .as_ref()
        .filter(|s| s.enabled && s.density_percent > 0)
    {
        crate::layer_composition_ops::apply_shadow_under(&mut buf, ow, oh, shadow);
    }
    if let Some((stroke, alpha)) = stroke_alpha {
        apply_stroke_over(&mut buf, &alpha, ow, stroke);
    }
    Ok(buf)
}

fn composite_layer_into(
    acc: &mut [f32],
    buf: &[f32],
    pixels: usize,
    opacity: u8,
    mode: crate::layer_composition::LayerBlendMode,
) {
    let opacity = f32::from(opacity) / 100.0;
    for i in 0..pixels {
        let src_alpha = buf[i * SAMPLES + 3].clamp(0.0, 1.0) * opacity;
        if src_alpha <= 0.0 {
            continue;
        }
        let below = [acc[i * SAMPLES], acc[i * SAMPLES + 1], acc[i * SAMPLES + 2]];
        let above = [buf[i * SAMPLES], buf[i * SAMPLES + 1], buf[i * SAMPLES + 2]];
        let (rgb, a) = source_over_rgba(below, acc[i * SAMPLES + 3], above, src_alpha, mode);
        acc[i * SAMPLES] = rgb[0];
        acc[i * SAMPLES + 1] = rgb[1];
        acc[i * SAMPLES + 2] = rgb[2];
        acc[i * SAMPLES + 3] = a;
    }
}

/// 求值单个内容节点为 O 网格非预乘 RGBA。纯色铺满；照片采样当前照片工作图；
/// 图片采样已解码素材；组先透明底合成子层。
fn eval_content(
    node: &LayerNode,
    ow: u32,
    oh: u32,
    photo: &[f32],
    inputs: &TreeInputs,
) -> Result<Vec<f32>, &'static str> {
    match &node.kind {
        LayerKind::Solid(color) => {
            let mut buf = vec![0.0f32; ow as usize * oh as usize * SAMPLES];
            for px in buf.as_chunks_mut::<SAMPLES>().0 {
                px[0] = color.color[0];
                px[1] = color.color[1];
                px[2] = color.color[2];
                px[3] = 1.0;
            }
            Ok(buf)
        }
        LayerKind::Photo(source) => match source {
            PhotoSource::CurrentPhoto { .. } => {
                let mut buf = vec![0.0f32; ow as usize * oh as usize * SAMPLES];
                // 当前照片铺满 O，再按节点放置变换反向取样（含翻转/缩放/旋转）。
                for y in 0..oh {
                    for x in 0..ow {
                        let (sx, sy) = inverse_place(x, y, ow, oh, ow, oh, &node.transform);
                        let sample = bilinear(photo, ow, oh, sx, sy);
                        let dst = ((y as usize * ow as usize) + x as usize) * SAMPLES;
                        buf[dst..dst + SAMPLES].copy_from_slice(&sample);
                    }
                }
                Ok(buf)
            }
            PhotoSource::ManagedImage { .. } | PhotoSource::VersionSnapshot { .. } => {
                let asset = inputs
                    .assets
                    .iter()
                    .find(|asset| asset.node_id == node.id)
                    .ok_or("layer_eval.asset_missing")?;
                Ok(sample_asset(asset, ow, oh, &node.transform))
            }
        },
        LayerKind::Group => {
            let buf = eval_children(node, ow, oh, photo, inputs)?;
            if transform_is_identity(&node.transform) {
                Ok(buf)
            } else {
                Ok(resample_o_grid(&buf, ow, oh, &node.transform))
            }
        }
        // 效果行与根不会作为内容节点求值。
        LayerKind::Root | LayerKind::Adjustment(_) | LayerKind::Repair(_) => Ok(Vec::new()),
    }
}

/// 对一个内容层顺序应用其效果行：逐像素 `b + w·(F(b,s) − b)`，保持 alpha。
fn apply_effect(buf: &mut [f32], effect: &LayerNode, ow: u32, oh: u32, inputs: &TreeInputs) {
    let pixels = ow as usize * oh as usize;
    let opacity = match &effect.kind {
        LayerKind::Adjustment(_) | LayerKind::Repair(_) => f32::from(effect.opacity) / 100.0,
        _ => 0.0,
    };
    if !effect.visible || opacity <= 0.0 {
        return;
    }
    // 无装配场时按调整参数直接求值（根调整与未带场的层内调整共用同一路径）。
    if matches!(effect.kind, LayerKind::Adjustment(_))
        && !inputs.fields.iter().any(|f| f.node_id == effect.id)
    {
        apply_adjustment(buf, effect, ow, oh, inputs);
        return;
    }
    for field in inputs
        .fields
        .iter()
        .filter(|field| field.node_id == effect.id)
    {
        // 柔化半径按对象完整画幅短边的千分比换算；邻域按覆盖归一，透明/排除色不渗入。
        let soften_px = match &effect.kind {
            LayerKind::Adjustment(params) if params.soften_permille > 0 => {
                let radius =
                    (ow.min(oh) as f32 * f32::from(params.soften_permille) / 1000.0).ceil() as u32;
                radius.max(1)
            }
            _ => 0,
        };
        if soften_px > 0 {
            let mut tmp = vec![0.0f32; pixels * SAMPLES];
            for i in 0..pixels {
                tmp[i * SAMPLES] = field.processed[i][0];
                tmp[i * SAMPLES + 1] = field.processed[i][1];
                tmp[i * SAMPLES + 2] = field.processed[i][2];
                tmp[i * SAMPLES + 3] = field.coverage[i].clamp(0.0, 1.0);
            }
            let blurred = soften_rgba(&tmp, ow, oh, &field.coverage, soften_px);
            drop(tmp);
            for i in 0..pixels {
                let w = field.coverage[i].clamp(0.0, 1.0) * opacity;
                if w <= 0.0 {
                    continue;
                }
                let b = [buf[i * SAMPLES], buf[i * SAMPLES + 1], buf[i * SAMPLES + 2]];
                let s = [
                    blurred[i * SAMPLES],
                    blurred[i * SAMPLES + 1],
                    blurred[i * SAMPLES + 2],
                ];
                for channel in 0..3 {
                    let mapped = blend_channel(b[channel], s[channel], effect.blend);
                    buf[i * SAMPLES + channel] = b[channel] + w * (mapped - b[channel]);
                }
            }
        } else {
            for i in 0..pixels {
                let w = field.coverage[i].clamp(0.0, 1.0) * opacity;
                if w <= 0.0 {
                    continue;
                }
                let b = [buf[i * SAMPLES], buf[i * SAMPLES + 1], buf[i * SAMPLES + 2]];
                let s = field.processed[i];
                for channel in 0..3 {
                    let mapped = blend_channel(b[channel], s[channel], effect.blend);
                    buf[i * SAMPLES + channel] = b[channel] + w * (mapped - b[channel]);
                }
            }
        }
    }
}

/// 单像素调整映射（曝光、高光、阴影、色温、色调、饱和）。不分配缓冲，供整幅与层内共用。
fn adjust_pixel(b: [f32; 3], params: &crate::AdjustmentParams) -> [f32; 3] {
    let exposure = 2.0_f32.powf(params.exposure_ev);
    let saturation = (1.0 + params.saturation).max(0.0);
    let lum = 0.2126 * b[0] + 0.7152 * b[1] + 0.0722 * b[2];
    let hi = (lum - 0.5).max(0.0) * 2.0;
    let sh = (0.5 - lum).max(0.0) * 2.0;
    let mut rgb = [b[0] * exposure, b[1] * exposure, b[2] * exposure];
    for value in &mut rgb {
        *value += params.highlights * 0.5 * hi + params.shadows * 0.5 * sh;
    }
    rgb[0] += params.temperature * 0.12 + params.tint * 0.04;
    rgb[1] -= params.tint * 0.08;
    rgb[2] -= params.temperature * 0.12 - params.tint * 0.04;
    let gray = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
    for value in &mut rgb {
        *value = gray + (*value - gray) * saturation;
    }
    rgb
}

/// 按调整参数在目标缓冲上求值：曝光、高光、阴影、色温、色调、饱和与柔化。
/// 逐像素 `b + w·(F(b) − b)`，`w` 为不透明度乘调整蒙版覆盖，alpha 不变以保持目标轮廓。
#[allow(clippy::too_many_lines, reason = "调整参数映射与柔化邻域集中展开")]
fn apply_adjustment(buf: &mut [f32], effect: &LayerNode, ow: u32, oh: u32, inputs: &TreeInputs) {
    let LayerKind::Adjustment(params) = &effect.kind else {
        return;
    };
    if !effect.visible || effect.opacity == 0 {
        return;
    }
    let pixels = ow as usize * oh as usize;
    let opacity = f32::from(effect.opacity) / 100.0;
    let coverage = inputs
        .masks
        .iter()
        .find(|m| m.node_id == effect.id)
        .map(|m| m.coverage.as_slice());
    let radius = if params.soften_permille > 0 {
        (ow.min(oh) as f32 * f32::from(params.soften_permille) / 1000.0).ceil() as u32
    } else {
        0
    };
    if radius == 0 {
        // 无柔化时逐像素直接映射，不分配整幅 coverage/processed 全屏缓冲。
        for i in 0..pixels {
            let w = opacity
                * coverage.map_or(1.0, |c| c.get(i).copied().unwrap_or(1.0).clamp(0.0, 1.0));
            if w <= 0.0 || buf[i * SAMPLES + 3] <= 0.0 {
                continue;
            }
            let b = [buf[i * SAMPLES], buf[i * SAMPLES + 1], buf[i * SAMPLES + 2]];
            let processed = adjust_pixel(b, params);
            for channel in 0..3 {
                let mapped = blend_channel(b[channel], processed[channel], effect.blend);
                buf[i * SAMPLES + channel] = b[channel] + w * (mapped - b[channel]);
            }
        }
        return;
    }
    // 柔化需要邻域，按实际像素数一次性准备处理色与覆盖。
    let mut tmp = vec![0.0_f32; pixels * SAMPLES];
    for i in 0..pixels {
        let b = [buf[i * SAMPLES], buf[i * SAMPLES + 1], buf[i * SAMPLES + 2]];
        let processed = adjust_pixel(b, params);
        tmp[i * SAMPLES] = processed[0];
        tmp[i * SAMPLES + 1] = processed[1];
        tmp[i * SAMPLES + 2] = processed[2];
        tmp[i * SAMPLES + 3] =
            coverage.map_or(1.0, |c| c.get(i).copied().unwrap_or(1.0).clamp(0.0, 1.0));
    }
    let cov: Vec<f32> = coverage.map_or_else(
        || vec![1.0; pixels],
        |c| c.iter().map(|v| v.clamp(0.0, 1.0)).collect(),
    );
    let blurred = soften_rgba(&tmp, ow, oh, &cov, radius);
    drop(tmp);
    for i in 0..pixels {
        let w = opacity * cov[i];
        if w <= 0.0 || buf[i * SAMPLES + 3] <= 0.0 {
            continue;
        }
        let b = [buf[i * SAMPLES], buf[i * SAMPLES + 1], buf[i * SAMPLES + 2]];
        let processed = [
            blurred[i * SAMPLES],
            blurred[i * SAMPLES + 1],
            blurred[i * SAMPLES + 2],
        ];
        for channel in 0..3 {
            let mapped = blend_channel(b[channel], processed[channel], effect.blend);
            buf[i * SAMPLES + channel] = b[channel] + w * (mapped - b[channel]);
        }
    }
}

/// 变换是否为单位放置（中心居中、100%、无旋转翻转）。
fn transform_is_identity(t: &NodeTransform) -> bool {
    t.center_x_permille == 500
        && t.center_y_permille == 500
        && t.scale_percent == 100
        && t.angle_millideg == 0
        && !t.flip_h
        && !t.flip_v
}

/// 把组在本地 O 网格合成好的画面按组变换重采样到父级 O 网格。
fn resample_o_grid(buf: &[f32], ow: u32, oh: u32, transform: &NodeTransform) -> Vec<f32> {
    let mut out = vec![0.0f32; buf.len()];
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = inverse_place(x, y, ow, oh, ow, oh, transform);
            let sample = bilinear(buf, ow, oh, sx, sy);
            let dst = ((y as usize * ow as usize) + x as usize) * SAMPLES;
            out[dst..dst + SAMPLES].copy_from_slice(&sample);
        }
    }
    out
}

/// 从 O 网格输出坐标反查内容源坐标：中心平移 → 逆旋转 → 逆翻转 → 逆缩放。
/// 内容先按 contain 等比铺到 O，再按 `scale_percent` 缩放。
fn inverse_place(
    ox: u32,
    oy: u32,
    ow: u32,
    oh: u32,
    sw: u32,
    sh: u32,
    t: &NodeTransform,
) -> (f32, f32) {
    let (owf, ohf, swf, shf) = (ow as f32, oh as f32, sw as f32, sh as f32);
    let base = (owf / swf).min(ohf / shf);
    let scale = base * f32::from(t.scale_percent) / 100.0;
    let cx = t.center_x_permille as f32 / 1000.0 * owf;
    let cy = t.center_y_permille as f32 / 1000.0 * ohf;
    let dx = ox as f32 + 0.5 - cx;
    let dy = oy as f32 + 0.5 - cy;
    let angle = t.angle_millideg as f32 / 1000.0 * core::f32::consts::PI / 180.0;
    let (sin, cos) = angle.sin_cos();
    // 逆旋转（顺时针放置的反变换）。
    let mut rx = dx * cos + dy * sin;
    let mut ry = -dx * sin + dy * cos;
    if t.flip_h {
        rx = -rx;
    }
    if t.flip_v {
        ry = -ry;
    }
    // 像素中心口径：源中心是 (sw−1)/2，与 composition.rs 的 −0.5 对齐一致。
    let sx = (swf - 1.0) * 0.5 + rx / scale;
    let sy = (shf - 1.0) * 0.5 + ry / scale;
    (sx, sy)
}

/// 对一份素材按放置变换采样到 O 网格。
fn sample_asset(asset: &NodeAsset, ow: u32, oh: u32, transform: &NodeTransform) -> Vec<f32> {
    let mut buf = vec![0.0f32; ow as usize * oh as usize * SAMPLES];
    for y in 0..oh {
        for x in 0..ow {
            let (sx, sy) = inverse_place(x, y, ow, oh, asset.width, asset.height, transform);
            let sample = bilinear(&asset.samples, asset.width, asset.height, sx, sy);
            let dst = ((y as usize * ow as usize) + x as usize) * SAMPLES;
            buf[dst..dst + SAMPLES].copy_from_slice(&sample);
        }
    }
    buf
}

/// 双线性采样，先在预乘域插值再按有效 alpha 还原；越界返回透明黑。
fn bilinear(samples: &[f32], w: u32, h: u32, x: f32, y: f32) -> [f32; 4] {
    if !(0.0..=w.saturating_sub(1) as f32).contains(&x)
        || !(0.0..=h.saturating_sub(1) as f32).contains(&y)
    {
        return [0.0; 4];
    }
    let x0 = x.floor() as u32;
    let y0 = y.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let at = |px: u32, py: u32| -> [f32; 4] {
        let i = (py as usize * w as usize + px as usize) * SAMPLES;
        let a = samples[i + 3];
        [samples[i] * a, samples[i + 1] * a, samples[i + 2] * a, a]
    };
    let p00 = at(x0, y0);
    let p10 = at(x1, y0);
    let p01 = at(x0, y1);
    let p11 = at(x1, y1);
    let mut out = [0.0; 4];
    for c in 0..4 {
        let top = p00[c] * (1.0 - fx) + p10[c] * fx;
        let bottom = p01[c] * (1.0 - fx) + p11[c] * fx;
        out[c] = top * (1.0 - fy) + bottom * fy;
    }
    if out[3] > 0.0 {
        for c in 0..3 {
            out[c] /= out[3];
        }
    } else {
        out[0] = 0.0;
        out[1] = 0.0;
        out[2] = 0.0;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layer_composition::{
        AdjustmentParams, LayerBlendMode, LayerKind, LayerNode, PhotoSource, RepairRef,
        ShadowParams, SolidColor, StrokeParams,
    };

    fn photo_tree(layers: Vec<LayerNode>) -> LayerComposition {
        let mut tree = LayerComposition::new();
        tree.root.children = layers;
        tree
    }

    fn solid_node(id: u64, color: [f32; 3], opacity: u8) -> LayerNode {
        LayerNode {
            id,
            name: format!("solid-{id}"),
            kind: LayerKind::Solid(SolidColor {
                color,
                interpretation: 1,
            }),
            visible: true,
            locked: false,
            opacity,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        }
    }

    fn photo_node(id: u64) -> LayerNode {
        LayerNode {
            id,
            name: format!("photo-{id}"),
            kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
                instance: false,
                subject_cutout: false,
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        }
    }

    #[test]
    fn empty_tree_leaves_frame_untouched() {
        let mut frame = vec![0.2, 0.3, 0.4, 1.0];
        compose_tree_on_o_grid(
            &mut frame,
            1,
            1,
            &LayerComposition::new(),
            &TreeInputs::default(),
        )
        .unwrap();
        assert_eq!(frame, vec![0.2, 0.3, 0.4, 1.0]);
    }

    #[test]
    fn solid_covers_photo() {
        let tree = photo_tree(vec![photo_node(2), solid_node(3, [0.1, 0.2, 0.3], 100)]);
        let mut frame = vec![0.9, 0.9, 0.9, 1.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &TreeInputs::default()).unwrap();
        assert!((frame[0] - 0.1).abs() < 1e-5, "{frame:?}");
        assert!((frame[1] - 0.2).abs() < 1e-5);
        assert!((frame[2] - 0.3).abs() < 1e-5);
        assert!((frame[3] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn half_opacity_solid_blends_with_photo() {
        let tree = photo_tree(vec![photo_node(2), solid_node(3, [0.0, 0.0, 0.0], 50)]);
        let mut frame = vec![0.8, 0.8, 0.8, 1.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &TreeInputs::default()).unwrap();
        assert!((frame[0] - 0.4).abs() < 1e-5, "{frame:?}");
    }

    #[test]
    fn group_opacity_does_not_leak_occluded_sibling() {
        // 组内两片互相遮挡；组不透明度 50%，重叠处由上方片与组外背景混合，
        // 不透出组内被遮挡的下方片。
        let mut group = LayerNode {
            id: 3,
            name: "group".into(),
            kind: LayerKind::Group,
            visible: true,
            locked: false,
            opacity: 50,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: vec![
                solid_node(4, [0.0, 0.0, 0.0], 100),
                solid_node(5, [1.0, 1.0, 1.0], 50),
            ],
        };
        // 当前照片作黑底；组内合成黑底上半透明白 → 0.5。
        let tree = photo_tree(vec![photo_node(2), group.clone()]);
        let mut frame = vec![0.0, 0.0, 0.0, 1.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &TreeInputs::default()).unwrap();
        // 组内结果 0.5，组不透明度 50% 与组外黑底混合 → 0.25，不透出组内黑底之外的东西。
        assert!((frame[0] - 0.25).abs() < 1e-5, "group={frame:?}");
        group.opacity = 100;
        let tree2 = photo_tree(vec![photo_node(2), group]);
        let mut frame2 = vec![0.0, 0.0, 0.0, 1.0];
        compose_tree_on_o_grid(&mut frame2, 1, 1, &tree2, &TreeInputs::default()).unwrap();
        assert!((frame2[0] - 0.5).abs() < 1e-5, "group full={frame2:?}");
    }

    #[test]
    fn clip_stays_within_bottom_contour() {
        // 底层半透明 0.4，满覆盖纹理剪贴其上 → 只改变底层内部颜色，alpha 不变。
        let bottom = solid_node(3, [0.2, 0.2, 0.2], 100);
        // 用蒙版场把底层 alpha 调到 0.4。
        let tree = photo_tree(vec![bottom, {
            let mut clip = solid_node(4, [0.8, 0.8, 0.8], 100);
            clip.clip_to = Some(3);
            clip
        }]);
        let inputs = TreeInputs {
            masks: vec![NodeMask {
                node_id: 3,
                coverage: vec![0.4],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![0.0, 0.0, 0.0, 0.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
        // 底层 alpha 0.4，纹理被剪贴到 0.4；叠到透明底 → alpha 0.4，颜色接近纹理。
        assert!((frame[3] - 0.4).abs() < 1e-5, "alpha={}", frame[3]);
        assert!((frame[0] - 0.8).abs() < 1e-5, "rgb={frame:?}");
    }

    #[test]
    fn effect_field_writes_back_without_alpha_change() {
        let mut adjusted = photo_node(3);
        adjusted.children.push(LayerNode {
            id: 4,
            name: "adjust".into(),
            kind: LayerKind::Adjustment(crate::AdjustmentParams {
                exposure_ev: 0.3,
                ..crate::AdjustmentParams::default()
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        let tree = photo_tree(vec![adjusted]);
        let inputs = TreeInputs {
            fields: vec![NodeField {
                node_id: 4,
                coverage: vec![0.5],
                processed: vec![[1.0, 1.0, 1.0]],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![0.0, 0.0, 0.0, 1.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
        // 正常模式：0 + 0.5·(1−0) = 0.5；alpha 不变。
        assert!((frame[0] - 0.5).abs() < 1e-5, "rgb={frame:?}");
        assert!((frame[3] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn bad_field_length_rejected() {
        let tree = photo_tree(vec![photo_node(2)]);
        let inputs = TreeInputs {
            fields: vec![NodeField {
                node_id: 9,
                coverage: vec![],
                processed: vec![],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![0.0, 0.0, 0.0, 1.0];
        assert_eq!(
            compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs),
            Err("layer_eval.field_length")
        );
    }

    #[test]
    fn consecutive_clip_shares_bottom_contour() {
        // 底层 alpha 0.4，两层满覆盖纹理连续剪贴到底层；底层轮廓不变（alpha 仍 0.4），
        // 连续剪贴不越剪越薄；第二层用正片叠底在第一层结果上继续改色。
        let bottom = solid_node(3, [0.8, 0.8, 0.8], 100);
        let mut c1 = solid_node(4, [0.5, 0.5, 0.5], 100);
        c1.clip_to = Some(3);
        c1.blend = LayerBlendMode::Normal;
        let mut c2 = solid_node(5, [0.5, 0.5, 0.5], 100);
        c2.clip_to = Some(3);
        c2.blend = LayerBlendMode::Multiply;
        let tree = photo_tree(vec![bottom, c1, c2]);
        let inputs = TreeInputs {
            masks: vec![NodeMask {
                node_id: 3,
                coverage: vec![0.4],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![0.0, 0.0, 0.0, 0.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
        assert!(
            (frame[3] - 0.4).abs() < 1e-5,
            "连续剪贴 alpha 不变={}",
            frame[3]
        );
        // 底层 0.8 → 剪贴1 正常 0.5 → 剪贴2 正片叠底 0.5 = 0.25。
        assert!((frame[0] - 0.25).abs() < 1e-5, "rgb={frame:?}");
    }

    #[test]
    fn hidden_clip_bottom_drops_clip_content() {
        // 底层隐藏（alpha 0），剪贴层失去轮廓，不显示；整幅只剩底色透明。
        let mut bottom = solid_node(3, [0.9, 0.9, 0.9], 100);
        bottom.visible = false;
        let mut clip = solid_node(4, [0.2, 0.2, 0.2], 100);
        clip.clip_to = Some(3);
        let tree = photo_tree(vec![bottom, clip]);
        let mut frame = vec![0.0, 0.0, 0.0, 0.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &TreeInputs::default()).unwrap();
        assert!(frame[3].abs() < 1e-6, "隐藏底层时剪贴内容消失={frame:?}");
    }

    #[test]
    fn shadow_follows_object_and_updates() {
        use crate::ShadowParams;
        // 主体（照片）带向右投影；投影落在主体下方，移动主体（变换中心）后跟随。
        let mut photo = photo_node(3);
        photo.shadow = Some(ShadowParams {
            enabled: true,
            offset_x_permille: 500,
            offset_y_permille: 0,
            blur_permille: 0,
            color: [0.0, 0.0, 0.0],
            density_percent: 100,
        });
        let tree = photo_tree(vec![photo]);
        let mut frame = vec![0.9, 0.9, 0.9, 1.0, 0.0, 0.0, 0.0, 0.0];
        compose_tree_on_o_grid(&mut frame, 2, 1, &tree, &TreeInputs::default()).unwrap();
        // 右像素被投影覆盖；主体仍保留。
        assert!(frame[0] > 0.5, "主体保留 {:?}", &frame[..4]);
        assert!(frame[7] > 0.5, "投影出现在偏移处 {:?}", &frame[4..8]);
    }

    #[test]
    fn repair_field_uses_donor_and_coverage() {
        // 修复层字段：供体色 0.9、覆盖 0.5，叠在照片 0.2 上（正常模式）。
        // 写回 0.2 + 0.5·(0.9−0.2) = 0.55，alpha 不变。
        let mut photo = photo_node(3);
        photo.children.push(LayerNode {
            id: 4,
            name: "修复".into(),
            kind: LayerKind::Repair(RepairRef {
                photo_id: 3,
                object_id: "repair-1".into(),
                content_id: "c-repair-1".into(),
                enabled: true,
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        let tree = photo_tree(vec![photo]);
        let inputs = TreeInputs {
            fields: vec![NodeField {
                node_id: 4,
                coverage: vec![0.5],
                processed: vec![[0.9, 0.9, 0.9]],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![0.2, 0.2, 0.2, 1.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
        assert!((frame[0] - 0.55).abs() < 1e-5, "修复写回={frame:?}");
        assert!((frame[3] - 1.0).abs() < 1e-5, "alpha 不变");
    }

    #[test]
    fn adjustment_soften_respects_alpha() {
        // 柔化调整：处理色场左亮右暗，覆盖右半为 0（排除），柔化后右侧不渗入亮色。
        use crate::AdjustmentParams;
        let mut adjusted = photo_node(3);
        adjusted.children.push(LayerNode {
            id: 4,
            name: "柔化".into(),
            kind: LayerKind::Adjustment(AdjustmentParams {
                soften_permille: 500,
                ..AdjustmentParams::default()
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        let tree = photo_tree(vec![adjusted]);
        let inputs = TreeInputs {
            fields: vec![NodeField {
                node_id: 4,
                coverage: vec![1.0, 1.0, 0.0, 0.0],
                processed: vec![
                    [1.0, 1.0, 1.0],
                    [1.0, 1.0, 1.0],
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 0.0],
                ],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![
            0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0,
        ];
        compose_tree_on_o_grid(&mut frame, 2, 2, &tree, &inputs).unwrap();
        // 全覆盖处变亮，零覆盖处保持底色；值都在 0..1 且有限。
        assert!(frame[0] > 0.0 && frame[0] <= 1.0, "全覆盖变亮={}", frame[0]);
        assert!(frame[8].is_finite() && frame[11].is_finite());
    }

    #[test]
    fn adjustment_target_is_parent_scope() {
        // 效果行挂在人物组下只影响组整体，不影响组外街景。
        use crate::AdjustmentParams;
        let mut group = LayerNode {
            id: 5,
            name: "人物组".into(),
            kind: LayerKind::Group,
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: vec![solid_node(6, [0.3, 0.3, 0.3], 100)],
        };
        group.children.push(LayerNode {
            id: 7,
            name: "调整".into(),
            kind: LayerKind::Adjustment(AdjustmentParams::default()),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        let tree = photo_tree(vec![group]);
        let inputs = TreeInputs {
            fields: vec![NodeField {
                node_id: 7,
                coverage: vec![1.0],
                processed: vec![[1.0, 1.0, 1.0]],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![0.0, 0.0, 0.0, 0.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
        // 效果行作用在父组：组内 0.3 被提到处理色 1.0，证明目标选择是父对象。
        assert!((frame[0] - 1.0).abs() < 1e-5, "组调整作用于父组={frame:?}");
        // 同处理色场若挂在街景层（不同父），街景才被改；组的场不被街景树消费。
        let mut street_only = photo_tree(vec![solid_node(8, [0.3, 0.3, 0.3], 100)]);
        street_only.root.children[0].children.push(LayerNode {
            id: 9,
            name: "街景调整".into(),
            kind: LayerKind::Adjustment(AdjustmentParams::default()),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        let mut f2 = vec![0.0, 0.0, 0.0, 0.0];
        compose_tree_on_o_grid(
            &mut f2,
            1,
            1,
            &street_only,
            &TreeInputs {
                fields: vec![NodeField {
                    node_id: 9,
                    coverage: vec![1.0],
                    processed: vec![[0.9, 0.9, 0.9]],
                }],
                ..TreeInputs::default()
            },
        )
        .unwrap();
        assert!(f2[0] > 0.3 && f2[0] < 1.0, "街景自身调整生效={f2:?}");
        assert!((f2[0] - 1.0).abs() > 1e-5, "组调整不外溢到街景");
    }

    #[test]
    fn multiply_screen_with_known_colors() {
        // 正常/正片叠底/滤色在已知颜色上的结果（设计 §5 公式）。
        for (mode, expect) in [
            (LayerBlendMode::Normal, 0.8),
            (LayerBlendMode::Multiply, 0.16), // 0.2×0.8
            (LayerBlendMode::Screen, 0.84),   // 1−0.8×0.2
        ] {
            let mut top = solid_node(3, [0.8, 0.8, 0.8], 100);
            top.blend = mode;
            let tree = photo_tree(vec![solid_node(2, [0.2, 0.2, 0.2], 100), top]);
            let mut frame = vec![0.0, 0.0, 0.0, 0.0];
            compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &TreeInputs::default()).unwrap();
            assert!(
                (frame[0] - expect).abs() < 1e-5,
                "mode={mode:?} got={} expect={expect}",
                frame[0]
            );
        }
    }
    fn masked_photo_node(id: u64) -> LayerNode {
        let mut node = photo_node(id);
        node.mask = Some(crate::LayerMaskRef {
            object_id: "mask-1".to_string(),
            content_id: "mask-content".to_string(),
            enabled: true,
            inset: 0,
            smooth: 0,
            feather: 0,
            defringe: false,
            detached_transform: None,
            relative_transform: None,
        });
        node
    }

    fn background_node(id: u64, subject: u64, color: [f32; 3]) -> LayerNode {
        let mut node = solid_node(id, color, 100);
        node.background_for = Some(subject);
        node
    }

    #[test]
    fn managed_background_sits_under_subject_cutout_and_skips_when_mask_missing() {
        // 背景层写在主体之后（上方），生效时应移到主体正下方，仅从主体透明处露出。
        let tree = photo_tree(vec![
            masked_photo_node(2),
            background_node(3, 2, [0.0, 0.0, 1.0]),
        ]);
        let inputs = TreeInputs {
            masks: vec![NodeMask {
                node_id: 2,
                coverage: vec![0.25],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![0.8, 0.8, 0.8, 1.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
        // 背景蓝 0.75 + 主体灰 0.25 → (0.2, 0.2, 0.95)，alpha 保持 1。
        assert!((frame[0] - 0.2).abs() < 1e-5, "frame={frame:?}");
        assert!((frame[2] - 0.95).abs() < 1e-5, "frame={frame:?}");
        assert!((frame[3] - 1.0).abs() < 1e-5);

        // 蒙版失联（无覆盖输入）：背景不参与，主体保持原样，不出现空缺。
        let mut original = vec![0.8, 0.8, 0.8, 1.0];
        compose_tree_on_o_grid(&mut original, 1, 1, &tree, &TreeInputs::default()).unwrap();
        assert_eq!(original, vec![0.8, 0.8, 0.8, 1.0]);

        // 空选（覆盖全零）：同样保留原合成，主体不被切空。
        let empty = TreeInputs {
            masks: vec![NodeMask {
                node_id: 2,
                coverage: vec![0.0],
            }],
            ..TreeInputs::default()
        };
        let mut blank = vec![0.8, 0.8, 0.8, 1.0];
        compose_tree_on_o_grid(&mut blank, 1, 1, &tree, &empty).unwrap();
        assert_eq!(blank, vec![0.8, 0.8, 0.8, 1.0]);
    }

    #[test]
    fn managed_background_uses_soft_mask_partial_coverage() {
        let tree = photo_tree(vec![
            background_node(3, 2, [0.0, 0.0, 1.0]),
            masked_photo_node(2),
        ]);
        let inputs = TreeInputs {
            masks: vec![NodeMask {
                node_id: 2,
                coverage: vec![0.5],
            }],
            ..TreeInputs::default()
        };
        let mut frame = vec![1.0, 1.0, 1.0, 1.0];
        compose_tree_on_o_grid(&mut frame, 1, 1, &tree, &inputs).unwrap();
        assert!((frame[0] - 0.5).abs() < 1e-5, "frame={frame:?}");
        assert!((frame[2] - 1.0).abs() < 1e-5, "frame={frame:?}");
    }

    #[test]
    fn group_transform_scales_and_moves_composite() {
        let mut group = LayerNode {
            id: 3,
            name: "group".into(),
            kind: LayerKind::Group,
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform {
                center_x_permille: 500,
                center_y_permille: 500,
                scale_percent: 50,
                angle_millideg: 0,
                flip_h: false,
                flip_v: false,
                mask_linked: true,
            },
            mask: None,
            shadow: None,
            stroke: None,
            clip_to: None,
            background_for: None,
            children: vec![solid_node(4, [1.0, 1.0, 1.0], 100)],
        };
        group.visible = true;
        let tree = photo_tree(vec![photo_node(2), group]);
        let mut frame = vec![0.0; 4 * 4 * 4];
        for pixel in frame.as_chunks_mut::<4>().0 {
            pixel[3] = 1.0;
        }
        compose_tree_on_o_grid(&mut frame, 4, 4, &tree, &TreeInputs::default()).unwrap();
        let at = |x: usize, y: usize| frame[(y * 4 + x) * 4];
        assert_eq!(at(0, 0), 0.0, "缩放后角落不应被组覆盖");
        assert!(at(2, 2) > 0.9, "组中心应保留白色：{}", at(2, 2));
    }

    fn adjustment_node(id: u64, exposure_ev: f32) -> LayerNode {
        let mut node = solid_node(id, [0.0, 0.0, 0.0], 100);
        node.kind = LayerKind::Adjustment(AdjustmentParams {
            exposure_ev,
            highlights: 0.0,
            shadows: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            soften_permille: 0,
            match_source: String::new(),
        });
        node
    }

    #[test]
    fn root_adjustment_executes_after_root_composition() {
        let mut tree = LayerComposition::new();
        let mut content = solid_node(2, [0.25, 0.25, 0.25], 80);
        content.opacity = 80;
        tree.root.children.push(content);
        tree.root.children.push(adjustment_node(3, 1.0));
        let mut frame = vec![0.0; 4 * 4 * 4];
        for pixel in frame.as_chunks_mut::<4>().0 {
            pixel[3] = 1.0;
        }
        compose_tree_on_o_grid(&mut frame, 4, 4, &tree, &TreeInputs::default()).unwrap();
        assert!((frame[0] - 0.5).abs() < 1e-5, "整幅曝光 +1EV：{}", frame[0]);
        assert!(
            (frame[3] - 0.8).abs() < 1e-5,
            "保持目标轮廓 alpha：{}",
            frame[3]
        );
    }

    #[test]
    fn layer_adjustment_and_mask_coverage_respect_target_and_blend() {
        let mut under = solid_node(2, [0.25, 0.25, 0.25], 100);
        under.children.push(adjustment_node(3, 1.0));
        let over = solid_node(4, [0.25, 0.25, 0.25], 100);
        let tree = photo_tree(vec![under, over]);
        let mut frame = vec![0.0; 4 * 4 * 4];
        for pixel in frame.as_chunks_mut::<4>().0 {
            pixel[3] = 1.0;
        }
        compose_tree_on_o_grid(&mut frame, 4, 4, &tree, &TreeInputs::default()).unwrap();
        assert!(
            (frame[0] - 0.25).abs() < 1e-5,
            "上方不透明层遮住已提亮的底层"
        );

        let mut inputs = TreeInputs::default();
        inputs.masks.push(NodeMask {
            node_id: 3,
            coverage: vec![0.0; 16],
        });
        let mut alone = solid_node(2, [0.25, 0.25, 0.25], 100);
        alone.children.push(adjustment_node(3, 1.0));
        let tree = photo_tree(vec![alone]);
        let mut frame0 = vec![0.0; 4 * 4 * 4];
        for pixel in frame0.as_chunks_mut::<4>().0 {
            pixel[3] = 1.0;
        }
        compose_tree_on_o_grid(&mut frame0, 4, 4, &tree, &inputs).unwrap();
        assert!((frame0[0] - 0.25).abs() < 1e-5, "空调整蒙版不改变画面");
        inputs.masks[0].coverage = vec![0.5; 16];
        let mut frame_half = frame0.clone();
        compose_tree_on_o_grid(&mut frame_half, 4, 4, &tree, &inputs).unwrap();
        assert!((frame_half[0] - 0.375).abs() < 1e-5, "半覆盖只引入一半变化");
        inputs.masks[0].coverage = vec![1.0; 16];
        let mut frame_full = frame0.clone();
        compose_tree_on_o_grid(&mut frame_full, 4, 4, &tree, &inputs).unwrap();
        assert!((frame_full[0] - 0.5).abs() < 1e-5, "全覆盖引入完整变化");
    }

    #[test]
    fn stroke_and_shadow_independent_and_shadow_below() {
        let w = 16u32;
        let h = 16u32;
        let pixels = (w * h) as usize;
        let center_coverage: Vec<f32> = (0..pixels)
            .map(|i| {
                let x = i % w as usize;
                let y = i / w as usize;
                if (5..=10).contains(&x) && (5..=10).contains(&y) {
                    1.0
                } else {
                    0.0
                }
            })
            .collect();
        let mut inputs = TreeInputs::default();
        inputs.masks.push(NodeMask {
            node_id: 2,
            coverage: center_coverage,
        });
        let make_tree = |stroke: bool, shadow: bool| {
            let mut subject = solid_node(2, [1.0, 0.0, 0.0], 100);
            subject.stroke = Some(StrokeParams {
                enabled: stroke,
                color: [0.0, 0.0, 1.0],
                width_permille: 125,
                opacity_percent: 100,
            });
            subject.shadow = Some(ShadowParams {
                enabled: shadow,
                offset_x_permille: 60,
                offset_y_permille: 0,
                blur_permille: 0,
                color: [0.0, 1.0, 0.0],
                density_percent: 100,
            });
            photo_tree(vec![subject])
        };
        let eval = |tree: &LayerComposition| {
            let mut frame = vec![0.0; pixels * 4];
            for px in frame.as_chunks_mut::<4>().0 {
                px[3] = 1.0;
            }
            compose_tree_on_o_grid(&mut frame, w, h, tree, &inputs).unwrap();
            frame
        };
        let both = eval(&make_tree(true, true));
        let stroke_only_frame = eval(&make_tree(true, false));
        let shadow_only_frame = eval(&make_tree(false, true));
        // 主体右侧 1px 处：描边（蓝）与投影（绿）都不在主体覆盖内。
        let at = |frame: &[f32], x: usize, y: usize| {
            let i = (y * w as usize + x) * 4;
            [frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]
        };
        assert!(at(&stroke_only_frame, 11, 7)[2] > 0.9, "外描边为蓝色");
        assert!(at(&stroke_only_frame, 11, 7)[1] < 0.1, "只开描边时无投影");
        assert!(at(&shadow_only_frame, 11, 7)[1] > 0.9, "投影为绿色");
        assert!(at(&shadow_only_frame, 11, 7)[2] < 0.1, "只开投影时无描边");
        assert_eq!(
            at(&both, 11, 7),
            at(&stroke_only_frame, 11, 7),
            "描边在投影之上"
        );
        // 主体内部不被效果覆盖。
        assert_eq!(at(&both, 7, 7), [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn hidden_layers_do_not_allocate_or_inflate_work_estimate() {
        let visible = solid_node(2, [1.0, 0.0, 0.0], 100);
        let mut hidden = solid_node(3, [0.0, 1.0, 0.0], 100);
        hidden.visible = false;
        hidden.stroke = Some(StrokeParams {
            enabled: true,
            color: [0.0, 0.0, 1.0],
            width_permille: 100,
            opacity_percent: 100,
        });
        hidden.shadow = Some(ShadowParams {
            enabled: true,
            offset_x_permille: 20,
            offset_y_permille: 0,
            blur_permille: 100,
            color: [0.0, 1.0, 0.0],
            density_percent: 100,
        });
        let active_only = photo_tree(vec![visible.clone()]);
        let with_hidden = photo_tree(vec![visible, hidden]);
        let e_active =
            layer_tree_work_estimate(&active_only, &TreeInputs::default(), 16, 16).unwrap();
        let e_hidden =
            layer_tree_work_estimate(&with_hidden, &TreeInputs::default(), 16, 16).unwrap();
        assert_eq!(e_hidden.active_layers, 1);
        assert_eq!(e_hidden.hidden_layers, 1);
        assert_eq!(e_hidden.bytes, e_active.bytes, "隐藏层不分配整屏缓冲");
        assert_eq!(e_active.bytes, 16 * 16 * 32);

        // 隐藏层仍参与剪贴语义：隐藏底层使剪贴层失去轮廓并保持透明。
        let mut clip = solid_node(4, [0.0, 0.0, 1.0], 100);
        clip.clip_to = Some(3);
        let mut tree = photo_tree(vec![solid_node(3, [0.0, 1.0, 0.0], 100), clip]);
        tree.root.children[0].visible = false;
        let mut frame = vec![1.0; 16 * 16 * 4];
        compose_tree_on_o_grid(&mut frame, 16, 16, &tree, &TreeInputs::default()).unwrap();
        assert!(
            frame.iter().all(|v| *v == 0.0),
            "隐藏底层上的剪贴层保持透明"
        );
    }

    #[test]
    fn work_estimate_tracks_active_masks_effects_and_looks() {
        let mut node = solid_node(2, [1.0, 0.0, 0.0], 100);
        node.stroke = Some(StrokeParams {
            enabled: true,
            color: [0.0, 0.0, 1.0],
            width_permille: 100,
            opacity_percent: 100,
        });
        node.shadow = Some(ShadowParams {
            enabled: true,
            offset_x_permille: 30,
            offset_y_permille: 30,
            blur_permille: 100,
            color: [0.0, 0.0, 0.0],
            density_percent: 50,
        });
        node.children.push(adjustment_node(3, 0.5));
        let tree = photo_tree(vec![node]);
        let mut inputs = TreeInputs::default();
        inputs.masks.push(NodeMask {
            node_id: 2,
            coverage: vec![1.0; 16 * 16],
        });
        let e = layer_tree_work_estimate(&tree, &inputs, 16, 16).unwrap();
        assert_eq!(e.active_layers, 1);
        assert_eq!(e.active_masks, 1);
        assert_eq!(e.active_effects, 1);
        assert_eq!(e.bytes, 16 * 16 * 88);
    }
}
