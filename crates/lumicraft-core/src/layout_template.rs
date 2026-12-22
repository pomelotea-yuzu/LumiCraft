//! V3-23 · 个人模板的派生与清理。
//!
//! 分工：本模块只定义「从一份作品怎样清理出可复用模板」与「模板怎样套用占位」。
//! 不读文件、不解析材质、不碰存档（这些在 service 层）。
//!
//! 口径（设计 §5、审阅 R5）：
//! - 模板只保留用户确认留用的内容：画布、空框、框内取景设置、布局蒙版参数、
//!   题签来源槽与格式、可复用文字/形状/样式、经标识入口导入并确认留用的图像。
//! - 一律去掉：照片绑定（变空占位）、待放列表、原片路径、画面快照、照片专属蒙版
//!   对象本体、读出的自动 EXIF 值；手动 EXIF 覆盖按用户勾选逐项保留。
//! - 模板缩略图与文字排版缓存必须从清理后的占位场景重新生成，不能沿用作品缩略图。
//! - 延展背景重映到模板占位（无照片时显示选定底色）。
//! - 套用时把模板的空框按槽放入照片，作品此后独立编辑，模板后续改动不影响它。

#![allow(clippy::too_many_lines)]

use crate::photo_layout::{
    CanvasBackground, CaptionField, CaptionFieldValue, LayoutDocument, LayoutNode, LayoutNodeKind,
    PendingPhoto,
};

/// 另存模板时用户的逐项取舍。
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateSaveOptions {
    /// 节点 ID → 是否作为标识留用（仅对含受管图像引用的节点有意义）。
    pub keep_badge_nodes: Vec<u64>,
    /// 节点 ID → 是否保留该节点（普通文字/形状可从清单排除）。
    pub keep_nodes: Vec<u64>,
    /// 题签中保留的手动覆盖字段（按节点 ID + 字段序号）。
    pub keep_manual_overrides: Vec<(u64, usize)>,
    /// 无照片时延展背景显示的底色；保留延展设置但重映到占位。
    pub fallback_background: CanvasBackground,
}

impl Default for TemplateSaveOptions {
    fn default() -> Self {
        Self {
            keep_badge_nodes: Vec::new(),
            keep_nodes: Vec::new(),
            keep_manual_overrides: Vec::new(),
            fallback_background: CanvasBackground::Transparent,
        }
    }
}

/// 另存模板的结果：清理后的文档与逐项清单（供确认面板展示）。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateDerivation {
    pub document: LayoutDocument,
    /// 被清空照片绑定的框节点 ID。
    pub emptied_frames: Vec<u64>,
    /// 被移除的节点 ID（用户排除的内容）。
    pub removed_nodes: Vec<u64>,
    /// 被清掉的自动 EXIF 字段数。
    pub cleared_auto_fields: usize,
    /// 被清掉的待放照片数。
    pub cleared_pending: usize,
}

/// 从作品派生模板文档。
///
/// 全程只构造新的 `LayoutDocument`，不修改入参；所有私人引用按口径清理。
/// 调用方（service）负责把确认留用的标识资源引用接入返回文档的节点。
#[must_use]
pub fn derive_template(
    source: &LayoutDocument,
    options: &TemplateSaveOptions,
) -> TemplateDerivation {
    let mut result = source.clone();
    result.pending.clear();
    let cleared_pending = source.pending.len();
    let mut emptied_frames = Vec::new();
    let mut removed_nodes = Vec::new();
    let mut cleared_auto_fields = 0;

    let kept_badges: std::collections::BTreeSet<u64> =
        options.keep_badge_nodes.iter().copied().collect();
    let kept_nodes: std::collections::BTreeSet<u64> = options.keep_nodes.iter().copied().collect();
    let kept_overrides: std::collections::BTreeSet<(u64, usize)> =
        options.keep_manual_overrides.iter().copied().collect();

    // 保留集若非空，则只保留列出的节点；空集表示全部保留（默认不自作主张删除）。
    let keep_all = kept_nodes.is_empty() && kept_badges.is_empty();
    clean_children(
        &mut result.root,
        &kept_badges,
        &kept_nodes,
        &kept_overrides,
        keep_all,
        &mut emptied_frames,
        &mut removed_nodes,
        &mut cleared_auto_fields,
    );

    // 前景来源框若被清理掉，前景也不保留，避免模板出现悬空引用。
    let frame_ids = result.frame_ids();
    prune_orphan_foregrounds(&mut result.root, &frame_ids, &mut removed_nodes);

    // 延展背景重映到占位：设置保持，但无照片时用底色；这里记录原意图由服务
    // 在套用时按新框照片重新求值。模板内不保留任何具体照片内容身份。
    if matches!(result.background, CanvasBackground::Extend { .. }) {
        result.background = options.fallback_background.clone();
    }

    TemplateDerivation {
        document: result,
        emptied_frames,
        removed_nodes,
        cleared_auto_fields,
        cleared_pending,
    }
}

/// 移除来源框已不存在的前景节点。
fn prune_orphan_foregrounds(node: &mut LayoutNode, frame_ids: &[u64], removed: &mut Vec<u64>) {
    node.children.retain(|child| {
        if let LayoutNodeKind::Foreground(fg) = &child.kind
            && !frame_ids.contains(&fg.source_frame_id)
        {
            removed.push(child.node_id);
            return false;
        }
        true
    });
    for child in &mut node.children {
        prune_orphan_foregrounds(child, frame_ids, removed);
    }
}

#[allow(clippy::too_many_arguments)]
fn clean_children(
    node: &mut LayoutNode,
    kept_badges: &std::collections::BTreeSet<u64>,
    kept_nodes: &std::collections::BTreeSet<u64>,
    kept_overrides: &std::collections::BTreeSet<(u64, usize)>,
    keep_all: bool,
    emptied: &mut Vec<u64>,
    removed: &mut Vec<u64>,
    cleared_auto: &mut usize,
) {
    let mut kept = Vec::with_capacity(node.children.len());
    for child in std::mem::take(&mut node.children) {
        let badge_kept = kept_badges.contains(&child.node_id);
        let node_kept = kept_nodes.contains(&child.node_id);
        if !keep_all && !badge_kept && !node_kept {
            removed.push(child.node_id);
            continue;
        }
        let mut child = child;
        match &mut child.kind {
            LayoutNodeKind::Frame { binding, mask, .. } => {
                if binding.is_some() {
                    emptied.push(child.node_id);
                    *binding = None;
                }
                // 照片专属布局蒙版对象本体不进模板：只保留参数意图；内容身份清空。
                if let Some(mask) = mask.as_mut() {
                    mask.content_id.clear();
                    mask.object_id.clear();
                }
            }
            LayoutNodeKind::Caption(caption) => {
                let src = caption.source_frame_id;
                for (i, field) in caption.fields.iter_mut().enumerate() {
                    match field.value {
                        CaptionFieldValue::Auto => {
                            *cleared_auto += 1;
                        }
                        CaptionFieldValue::Manual(_) => {
                            if !kept_overrides.contains(&(src, i)) {
                                field.value = CaptionFieldValue::Auto;
                                *cleared_auto += 1;
                            }
                        }
                        CaptionFieldValue::Hidden => {}
                    }
                }
            }
            LayoutNodeKind::Foreground(fg) => {
                // 前景是私人照片引用：模板一律清除绑定与覆盖对象本体，只保留
                // 采用时的取景/内边距/投影参数作为可复用意图。
                emptied.push(child.node_id);
                fg.binding = None;
                fg.mask.content_id.clear();
                fg.mask.object_id.clear();
            }
            LayoutNodeKind::Text(_)
            | LayoutNodeKind::Shape(_)
            | LayoutNodeKind::Group
            | LayoutNodeKind::Root => {}
        }
        clean_children(
            &mut child,
            kept_badges,
            kept_nodes,
            kept_overrides,
            keep_all,
            emptied,
            removed,
            cleared_auto,
        );
        kept.push(child);
    }
    node.children = kept;
}

/// 套用模板：把一条照片绑定按槽填入空框（第 `slot` 个空框，按节点 ID 升序）。
///
/// 返回被填入的节点 ID；模板本身不变。槽不存在或框已有绑定时返回 `None`。
#[must_use]
pub fn apply_template_slot(
    template: &LayoutDocument,
    slot: usize,
    binding: crate::PhotoBinding,
    out: &mut LayoutDocument,
) -> Option<u64> {
    let mut frame_ids = template.frame_ids();
    frame_ids.sort_unstable();
    let target = *frame_ids.get(slot)?;
    set_frame_binding(&mut out.root, target, binding)
}

fn set_frame_binding(
    node: &mut LayoutNode,
    target: u64,
    binding: crate::PhotoBinding,
) -> Option<u64> {
    if node.node_id == target {
        if let LayoutNodeKind::Frame { binding: slot, .. } = &mut node.kind {
            if slot.is_some() {
                return None;
            }
            *slot = Some(binding);
            return Some(target);
        }
        return None;
    }
    for child in &mut node.children {
        if let Some(found) = set_frame_binding(child, target, binding.clone()) {
            return Some(found);
        }
    }
    None
}

/// 模板清单里的一条待放条目（不含原片路径，只含身份与显示名）。
#[must_use]
pub fn pending_from_candidate(cid: &str, variant: &str, revision: u64, name: &str) -> PendingPhoto {
    PendingPhoto {
        content_id: cid.to_string(),
        variant_id: variant.to_string(),
        revision,
        display_name: name.to_string(),
        ..PendingPhoto::default()
    }
}

/// 题签字段的模板槽：只保留来源框 ID、类别与格式，不保留任何读出值。
#[must_use]
pub fn caption_slot(field: &CaptionField) -> CaptionField {
    CaptionField {
        kind: field.kind,
        format: field.format.clone(),
        value: CaptionFieldValue::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::photo_layout::{
        Caption, ExifFieldKind, FrameBorder, FrameFraming, FrameTransform, PhotoBinding,
    };

    fn frame(node_id: u64, with_binding: bool, with_mask: bool) -> LayoutNode {
        LayoutNode {
            node_id,
            name: format!("框{node_id}"),
            kind: LayoutNodeKind::Frame {
                framing: FrameFraming::default(),
                border: FrameBorder::default(),
                binding: if with_binding {
                    Some(PhotoBinding {
                        content_id: "private".to_string(),
                        variant_id: "v1".to_string(),
                        revision: 3,
                        crop_width: 6000,
                        crop_height: 4000,
                        input_interpretation: "6000:4000".to_string(),
                        imaging_deps: "dep".to_string(),
                    })
                } else {
                    None
                },
                mask: if with_mask {
                    Some(crate::LayoutMaskRef {
                        object_id: "obj".to_string(),
                        content_id: "secret".to_string(),
                        enabled: true,
                        inset: 0,
                        feather: 2,
                    })
                } else {
                    None
                },
            },
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        }
    }

    fn caption_node(node_id: u64, source: u64) -> LayoutNode {
        LayoutNode {
            node_id,
            name: "题签".to_string(),
            kind: LayoutNodeKind::Caption(Caption {
                source_frame_id: source,
                fields: vec![
                    CaptionField {
                        kind: ExifFieldKind::Camera,
                        format: String::new(),
                        value: CaptionFieldValue::Auto,
                    },
                    CaptionField {
                        kind: ExifFieldKind::Lens,
                        format: String::new(),
                        value: CaptionFieldValue::Manual("我的镜头".to_string()),
                    },
                ],
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        }
    }

    fn work() -> LayoutDocument {
        let mut doc = LayoutDocument::blank(1000, 800);
        doc.root.children.push(frame(2, true, true));
        doc.root.children.push(caption_node(3, 2));
        doc.pending
            .push(pending_from_candidate("cid", "v", 1, "x.jpg"));
        doc
    }

    #[test]
    fn template_strips_private_bindings_pending_and_auto_exif() {
        let src = work();
        let derived = derive_template(&src, &TemplateSaveOptions::default());
        assert_eq!(derived.emptied_frames, vec![2]);
        assert_eq!(derived.cleared_pending, 1);
        assert_eq!(
            derived.cleared_auto_fields, 2,
            "自动 + 未勾选的手动覆盖都清掉"
        );
        let frame = derived
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == 2)
            .unwrap();
        match &frame.kind {
            LayoutNodeKind::Frame { binding, mask, .. } => {
                assert!(binding.is_none(), "照片绑定变空占位");
                let mask = mask.as_ref().unwrap();
                assert!(mask.object_id.is_empty() && mask.content_id.is_empty());
            }
            _ => panic!("应为画框"),
        }
        assert_eq!(derived.document.pending.len(), 0);
        // 原作品未被修改。
        assert_eq!(src.root.children[0].node_id, 2);
        match &src.root.children[0].kind {
            LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_some()),
            _ => panic!(),
        }
    }

    #[test]
    fn template_document_carries_no_generative_items() {
        let derived = derive_template(&work(), &TemplateSaveOptions::default());
        let json = serde_json::to_string(&derived.document).unwrap();
        assert!(!json.contains("generative"));
    }

    #[test]
    fn manual_override_can_be_kept() {
        let src = work();
        let derived = derive_template(
            &src,
            &TemplateSaveOptions {
                keep_manual_overrides: vec![(2, 1)],
                ..TemplateSaveOptions::default()
            },
        );
        assert_eq!(derived.cleared_auto_fields, 1, "只清掉自动字段");
        match &derived.document.root.children[1].kind {
            LayoutNodeKind::Caption(caption) => match caption.fields[1].value {
                CaptionFieldValue::Manual(ref text) => assert_eq!(text, "我的镜头"),
                _ => panic!("手动覆盖应保留"),
            },
            _ => panic!(),
        }
    }

    #[test]
    fn excluded_nodes_are_removed() {
        let src = work();
        let derived = derive_template(
            &src,
            &TemplateSaveOptions {
                keep_nodes: vec![2],
                ..TemplateSaveOptions::default()
            },
        );
        assert_eq!(derived.removed_nodes, vec![3]);
        assert_eq!(derived.document.root.children.len(), 1);
    }

    #[test]
    fn extend_background_replaced_with_fallback() {
        let mut src = work();
        src.background = CanvasBackground::Extend {
            frame_id: 2,
            fit: crate::FrameFit::Fill,
            soften_permille: 5,
        };
        let derived = derive_template(
            &src,
            &TemplateSaveOptions {
                fallback_background: CanvasBackground::Solid(crate::LinearRgb {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                }),
                ..TemplateSaveOptions::default()
            },
        );
        assert!(matches!(
            derived.document.background,
            CanvasBackground::Solid(_)
        ));
    }

    #[test]
    fn apply_template_slot_fills_only_empty_frame() {
        let derived = derive_template(&work(), &TemplateSaveOptions::default());
        let mut out = derived.document.clone();
        let binding = PhotoBinding {
            content_id: "new".to_string(),
            variant_id: String::new(),
            revision: 1,
            crop_width: 100,
            crop_height: 100,
            input_interpretation: "100:100".to_string(),
            imaging_deps: "d".to_string(),
        };
        assert_eq!(
            apply_template_slot(&derived.document, 0, binding.clone(), &mut out),
            Some(2)
        );
        // 再次填入同一槽应失败（已有绑定），且模板本体不变。
        let mut again = derived.document.clone();
        let _ = apply_template_slot(&derived.document, 0, binding, &mut again);
        let filled = out.clone();
        let mut filled_again = out.clone();
        assert!(apply_template_slot(&filled, 0, binding_for_retry(), &mut filled_again).is_none());
        match &derived.document.root.children[0].kind {
            LayoutNodeKind::Frame { binding, .. } => assert!(binding.is_none(), "模板本体保持空框"),
            _ => panic!(),
        }
    }

    fn binding_for_retry() -> PhotoBinding {
        PhotoBinding {
            content_id: "retry".to_string(),
            variant_id: String::new(),
            revision: 1,
            crop_width: 10,
            crop_height: 10,
            input_interpretation: "10:10".to_string(),
            imaging_deps: "d".to_string(),
        }
    }

    #[test]
    fn template_document_is_valid() {
        let derived = derive_template(&work(), &TemplateSaveOptions::default());
        assert!(
            derived.document.validate().is_ok(),
            "{:?}",
            derived.document.validate()
        );
        assert_eq!(derived.document.frame_ids().len(), 1);
    }

    #[test]
    fn template_preserves_slice_geometry_and_order() {
        let mut source = work();
        let mut slices = crate::SliceSettings::grid(2, 3);
        slices.order = vec![5, 4, 3, 2, 1, 0]; // 手动出片顺序
        source.slices = Some(slices.clone());
        let derived = derive_template(&source, &TemplateSaveOptions::default());
        assert_eq!(
            derived.document.slices,
            Some(slices),
            "切片几何与出片顺序随模板保留"
        );
        assert!(derived.document.validate().is_ok());
    }
}
