// FIX10 · 任务30：图层树求值工作缓冲估算（按活跃节点、蒙版、效果与持有期）。
use crate::layer_composition::{LayerComposition, LayerKind, LayerNode};

use crate::layer_composition_eval::{TreeInputs, transform_is_identity};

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
struct ChildDesc<'a> {
    node: &'a LayerNode,
    hidden: bool,
    suppress_mask: bool,
}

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
