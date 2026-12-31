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
    CanvasBackground, CaptionFieldValue, LayoutDocument, LayoutNode, LayoutNodeKind, PendingPhoto,
};

/// 另存模板时用户的逐项取舍。
#[derive(Debug, Clone, PartialEq)]
pub struct TemplateSaveOptions {
    /// 明确留用的本机标识节点 ID（默认关闭）。
    pub keep_badge_nodes: Vec<u64>,
    /// 明确留用的普通文字节点 ID（默认关闭）。
    pub keep_nodes: Vec<u64>,
    /// 题签中保留的手动覆盖字段（按题签节点 ID + 字段序号；同源框的两个题签分别识别）。
    pub keep_manual_overrides: Vec<(u64, usize)>,
    /// 延展背景来源槽被清除时只保留的底色（透明或实色）。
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
    /// 被移除的节点 ID（未留用的文字/标识与被清理的前景）。
    pub removed_nodes: Vec<u64>,
    /// 被清掉的自动 EXIF 字段数（含未留用的手动覆盖）。
    pub cleared_auto_fields: usize,
    /// 被清掉的待放照片数。
    pub cleared_pending: usize,
    /// 被清理的跨格前景节点数。
    pub cleared_foregrounds: usize,
    /// 延展背景来源槽被清除（只保留底色）时为真。
    pub cleared_extend_source: bool,
}

/// 从作品派生模板文档。
///
/// 口径（设计 §3）：
/// - 默认留用画布、画框占位、几何、装饰形状、边框风格、取景规则、题签来源槽和格式、
///   切片设置与手动顺序；普通文字、本机标识与题签手动覆盖逐项选择留用，默认关闭。
/// - 一律清理：原片绑定与路径、待放栏、照片快照、读出的自动值、照片专属蒙版对象本体、
///   跨格前景节点。框形状等通用样式保留。
/// - 延展背景保留来源槽、填充方式、柔化与空槽底色；来源槽被清除时只保留底色。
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
    let mut cleared_foregrounds = 0;

    let kept_badges: std::collections::BTreeSet<u64> =
        options.keep_badge_nodes.iter().copied().collect();
    let kept_nodes: std::collections::BTreeSet<u64> = options.keep_nodes.iter().copied().collect();
    let kept_overrides: std::collections::BTreeSet<(u64, usize)> =
        options.keep_manual_overrides.iter().copied().collect();

    clean_children(
        &mut result.root,
        &kept_badges,
        &kept_nodes,
        &kept_overrides,
        &mut emptied_frames,
        &mut removed_nodes,
        &mut cleared_auto_fields,
        &mut cleared_foregrounds,
    );

    // 延展背景：来源槽仍在则连空槽底色原样保留；槽被清除时只保留底色并在清单说明。
    let mut cleared_extend_source = false;
    if let CanvasBackground::Extend { frame_id, .. } = &result.background
        && !result.frame_ids().contains(frame_id)
    {
        result.background = options.fallback_background.clone();
        cleared_extend_source = true;
    }

    TemplateDerivation {
        document: result,
        emptied_frames,
        removed_nodes,
        cleared_auto_fields,
        cleared_pending,
        cleared_foregrounds,
        cleared_extend_source,
    }
}

#[allow(clippy::too_many_arguments)]
fn clean_children(
    node: &mut LayoutNode,
    kept_badges: &std::collections::BTreeSet<u64>,
    kept_nodes: &std::collections::BTreeSet<u64>,
    kept_overrides: &std::collections::BTreeSet<(u64, usize)>,
    emptied: &mut Vec<u64>,
    removed: &mut Vec<u64>,
    cleared_auto: &mut usize,
    cleared_foregrounds: &mut usize,
) {
    let mut kept = Vec::with_capacity(node.children.len());
    for mut child in std::mem::take(&mut node.children) {
        match &mut child.kind {
            LayoutNodeKind::Foreground(_) => {
                // 照片专属前景（含覆盖引用）不进模板：整个节点清理。
                removed.push(child.node_id);
                *cleared_foregrounds += 1;
                continue;
            }
            LayoutNodeKind::Text(_) => {
                if !kept_nodes.contains(&child.node_id) {
                    removed.push(child.node_id);
                    continue;
                }
            }
            LayoutNodeKind::Badge(_) => {
                if !kept_badges.contains(&child.node_id) {
                    removed.push(child.node_id);
                    continue;
                }
            }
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
                let caption_id = child.node_id;
                for (i, field) in caption.fields.iter_mut().enumerate() {
                    match field.value {
                        CaptionFieldValue::Auto => {
                            *cleared_auto += 1;
                        }
                        CaptionFieldValue::Manual(_) => {
                            if !kept_overrides.contains(&(caption_id, i)) {
                                field.value = CaptionFieldValue::Auto;
                                *cleared_auto += 1;
                            }
                        }
                        CaptionFieldValue::Hidden => {}
                    }
                }
            }
            LayoutNodeKind::Shape(_) | LayoutNodeKind::Group | LayoutNodeKind::Root => {}
        }
        clean_children(
            &mut child,
            kept_badges,
            kept_nodes,
            kept_overrides,
            emptied,
            removed,
            cleared_auto,
            cleared_foregrounds,
        );
        kept.push(child);
    }
    node.children = kept;
}

/// V4-20 · 旧模板是否仍含具体照片引用（原片绑定、待放栏、已绑定蒙版或前景）。
#[must_use]
pub fn template_has_photo_refs(document: &LayoutDocument) -> bool {
    fn walk(node: &LayoutNode) -> bool {
        match &node.kind {
            LayoutNodeKind::Frame { binding, mask, .. } => {
                binding.is_some()
                    || mask.as_ref().is_some_and(|mask| {
                        !mask.object_id.is_empty() || !mask.content_id.is_empty()
                    })
            }
            LayoutNodeKind::Foreground(_) => true,
            _ => node.children.iter().any(walk),
        }
    }
    !document.pending.is_empty() || walk(&document.root)
}

/// V4-20 · 清理旧模板时的留用选项：保留全部版式/文字/标识与手动覆盖，只清照片引用。
#[must_use]
pub fn cleanup_template_options(document: &LayoutDocument) -> TemplateSaveOptions {
    fn walk(
        node: &LayoutNode,
        nodes: &mut Vec<u64>,
        badges: &mut Vec<u64>,
        overrides: &mut Vec<(u64, usize)>,
    ) {
        match &node.kind {
            LayoutNodeKind::Text(_) => nodes.push(node.node_id),
            LayoutNodeKind::Badge(_) => badges.push(node.node_id),
            LayoutNodeKind::Caption(caption) => {
                for (index, field) in caption.fields.iter().enumerate() {
                    if matches!(field.value, CaptionFieldValue::Manual(_)) {
                        overrides.push((node.node_id, index));
                    }
                }
            }
            _ => {}
        }
        for child in &node.children {
            walk(child, nodes, badges, overrides);
        }
    }
    let mut keep_nodes = Vec::new();
    let mut keep_badge_nodes = Vec::new();
    let mut keep_manual_overrides = Vec::new();
    walk(
        &document.root,
        &mut keep_nodes,
        &mut keep_badge_nodes,
        &mut keep_manual_overrides,
    );
    TemplateSaveOptions {
        keep_badge_nodes,
        keep_nodes,
        keep_manual_overrides,
        fallback_background: CanvasBackground::Transparent,
    }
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
pub fn caption_slot(field: &crate::CaptionField) -> crate::CaptionField {
    crate::CaptionField {
        kind: field.kind,
        format: field.format.clone(),
        value: CaptionFieldValue::Auto,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::photo_layout::{
        Caption, CaptionField, ExifFieldKind, FrameBorder, FrameFraming, FrameTransform,
        PhotoBinding,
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
                style: crate::CaptionStyle::default(),
                missing: crate::CaptionMissingPolicy::default(),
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
                keep_manual_overrides: vec![(3, 1)],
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

    fn badge_asset() -> crate::CompositionAssetRef {
        crate::CompositionAssetRef {
            content_id: "badgecontent".to_string(),
            width: 120,
            height: 40,
            interpretation: 1,
            operator_version: 1,
            byte_sha256: "sha".to_string(),
            locator: "composition-assets/badgecontent.png".to_string(),
            builtin: String::new(),
        }
    }

    fn rich_work() -> LayoutDocument {
        let mut doc = work();
        doc.root.children.push(LayoutNode {
            node_id: 4,
            name: "署名文字".to_string(),
            kind: LayoutNodeKind::Text(crate::TextContent {
                lines: vec!["© LumiCraft".to_string()],
                ..crate::TextContent::default()
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        doc.root.children.push(LayoutNode {
            node_id: 5,
            name: "本机标识".to_string(),
            kind: LayoutNodeKind::Badge(crate::BadgeContent {
                asset: badge_asset(),
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        doc.root.children.push(LayoutNode {
            node_id: 6,
            name: "跨格主体".to_string(),
            kind: LayoutNodeKind::Foreground(crate::ForegroundContent {
                source_frame_id: 2,
                binding: None,
                mask: crate::LayoutMaskRef {
                    object_id: "obj".to_string(),
                    content_id: "secret".to_string(),
                    enabled: true,
                    inset: 0,
                    feather: 0,
                },
                framing: FrameFraming::default(),
                inner_pad_permille: 0,
                shadow: None,
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        doc.root.children.push(LayoutNode {
            node_id: 7,
            name: "装饰".to_string(),
            kind: LayoutNodeKind::Shape(crate::ShapeContent::default()),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        doc
    }

    #[test]
    fn all_unchecked_keeps_layout_and_strips_optional_and_photo_content() {
        let src = rich_work();
        let derived = derive_template(&src, &TemplateSaveOptions::default());
        // 前景清理、文字与标识未勾选即移除。
        assert_eq!(derived.cleared_foregrounds, 1);
        assert_eq!(derived.removed_nodes, vec![4, 5, 6]);
        let ids: Vec<u64> = derived
            .document
            .root
            .children
            .iter()
            .map(|n| n.node_id)
            .collect();
        assert_eq!(ids, vec![2, 3, 7], "框/题签槽/装饰形状默认留用");
        assert!(matches!(
            derived.document.root.children[1].kind,
            LayoutNodeKind::Caption(_)
        ));
        // 手动覆盖默认关闭 → 回落自动并计数。
        assert_eq!(derived.cleared_auto_fields, 2);
        // 原作品未被修改。
        assert_eq!(src.root.children.len(), 6);
    }

    #[test]
    fn explicitly_kept_text_badge_and_manual_overrides_survive() {
        let src = rich_work();
        let derived = derive_template(
            &src,
            &TemplateSaveOptions {
                keep_nodes: vec![4],
                keep_badge_nodes: vec![5],
                keep_manual_overrides: vec![(3, 1)],
                ..TemplateSaveOptions::default()
            },
        );
        assert_eq!(derived.cleared_foregrounds, 1);
        assert_eq!(derived.removed_nodes, vec![6], "只清理前景");
        let ids: Vec<u64> = derived
            .document
            .root
            .children
            .iter()
            .map(|n| n.node_id)
            .collect();
        assert_eq!(ids, vec![2, 3, 4, 5, 7]);
        // 留用的标识保留受管素材引用。
        let badge = derived
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == 5)
            .unwrap();
        match &badge.kind {
            LayoutNodeKind::Badge(content) => {
                assert_eq!(content.asset, badge_asset(), "标识引用原样保留");
            }
            _ => panic!("应为标识"),
        }
        // 手动覆盖按题签节点 ID 与字段序号留用。
        assert_eq!(derived.cleared_auto_fields, 1);
        assert!(derived.document.validate().is_ok());
    }

    #[test]
    fn same_source_two_captions_keep_manual_overrides_independently() {
        let mut src = work();
        // 第二个题签来自同一来源框，也有一个手动覆盖字段。
        src.root.children.push(LayoutNode {
            node_id: 8,
            name: "题签二".to_string(),
            kind: LayoutNodeKind::Caption(Caption {
                source_frame_id: 2,
                fields: vec![crate::CaptionField {
                    kind: ExifFieldKind::Iso,
                    format: String::new(),
                    value: CaptionFieldValue::Manual("ISO 400 二".to_string()),
                }],
                style: crate::CaptionStyle::default(),
                missing: crate::CaptionMissingPolicy::default(),
            }),
            transform: FrameTransform::default(),
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        let derived = derive_template(
            &src,
            &TemplateSaveOptions {
                keep_manual_overrides: vec![(8, 0)],
                ..TemplateSaveOptions::default()
            },
        );
        // 题签 3 的手动覆盖被清，题签 8 的保留：同源框也不互相牵连。
        let caption3 = derived
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == 3)
            .unwrap();
        match &caption3.kind {
            LayoutNodeKind::Caption(caption) => {
                assert!(matches!(caption.fields[1].value, CaptionFieldValue::Auto));
            }
            _ => panic!(),
        }
        let caption8 = derived
            .document
            .root
            .children
            .iter()
            .find(|n| n.node_id == 8)
            .unwrap();
        match &caption8.kind {
            LayoutNodeKind::Caption(caption) => {
                assert_eq!(
                    caption.fields[0].value,
                    CaptionFieldValue::Manual("ISO 400 二".to_string())
                );
            }
            _ => panic!(),
        }
    }

    #[test]
    fn extend_background_keeps_slot_and_empty_color_or_falls_back_to_color_only() {
        let mut src = work();
        src.background = CanvasBackground::Extend {
            frame_id: 2,
            fit: crate::FrameFit::Fill,
            soften_permille: 5,
            empty_color: Some(crate::LinearRgb {
                r: 0.9,
                g: 0.8,
                b: 0.7,
            }),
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
        assert!(!derived.cleared_extend_source);
        match &derived.document.background {
            CanvasBackground::Extend {
                frame_id,
                fit,
                soften_permille,
                empty_color,
            } => {
                assert_eq!(*frame_id, 2, "来源槽随模板保留");
                assert_eq!(*fit, crate::FrameFit::Fill);
                assert_eq!(*soften_permille, 5);
                assert_eq!(*empty_color, src_background_color(&src));
            }
            other => panic!("期望保留延展背景: {other:?}"),
        }
        // 保存重开（序列化往返）后槽与空槽底色仍可读。
        let json = serde_json::to_string(&derived.document).unwrap();
        let back: LayoutDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(back.background, derived.document.background);
        assert!(back.validate().is_ok());
        // 来源槽被清除（文档里的来源框不存在）→ 只保留底色并记录在清单。
        let mut orphan = src.clone();
        orphan.background = CanvasBackground::Extend {
            frame_id: 99,
            fit: crate::FrameFit::Adapt,
            soften_permille: 0,
            empty_color: None,
        };
        let derived = derive_template(
            &orphan,
            &TemplateSaveOptions {
                fallback_background: CanvasBackground::Solid(crate::LinearRgb {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                }),
                ..TemplateSaveOptions::default()
            },
        );
        assert!(derived.cleared_extend_source);
        assert!(matches!(
            derived.document.background,
            CanvasBackground::Solid(_)
        ));
    }

    fn src_background_color(src: &LayoutDocument) -> Option<crate::LinearRgb> {
        match &src.background {
            CanvasBackground::Extend { empty_color, .. } => *empty_color,
            _ => None,
        }
    }

    #[test]
    fn old_template_photo_refs_are_detected_and_cleaned() {
        let old = rich_work();
        assert!(template_has_photo_refs(&old), "旧模板含照片绑定/前景/蒙版");
        let options = cleanup_template_options(&old);
        let derived = derive_template(&old, &options);
        assert!(!template_has_photo_refs(&derived.document));
        assert!(derived.emptied_frames.contains(&2));
        assert_eq!(derived.cleared_foregrounds, 1);
        assert_eq!(derived.cleared_pending, 1);
        // 文本/标识/手动覆盖全部保留。
        let ids: Vec<u64> = derived
            .document
            .root
            .children
            .iter()
            .map(|n| n.node_id)
            .collect();
        assert_eq!(ids, vec![2, 3, 4, 5, 7]);
        assert_eq!(derived.cleared_auto_fields, 1, "只清自动字段，手动覆盖保留");
        assert!(derived.document.validate().is_ok());
        let clean = derive_template(&old, &TemplateSaveOptions::default());
        assert!(
            !template_has_photo_refs(&clean.document),
            "普通派生同样清理照片引用"
        );
    }

    #[test]
    fn badge_asset_ref_enters_identity_without_locator_or_byte_hash() {
        let mut a = rich_work();
        let mut b = rich_work();
        if let LayoutNodeKind::Badge(content) = &mut b.root.children[3].kind {
            content.asset.locator = "composition-assets/moved.png".to_string();
            content.asset.byte_sha256 = "other-sha".to_string();
        }
        assert_eq!(a.identity(), b.identity(), "定位与原字节摘要不进成像身份");
        if let LayoutNodeKind::Badge(content) = &mut b.root.children[3].kind {
            content.asset.content_id = "different".to_string();
        }
        assert_ne!(a.identity(), b.identity());
        // 非法尺寸被拒。
        let mut bad = rich_work();
        if let LayoutNodeKind::Badge(content) = &mut bad.root.children[3].kind {
            content.asset.width = 0;
        }
        assert_eq!(bad.validate(), Err(crate::LayoutDocumentError::Badge));
        let _ = &mut a;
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
