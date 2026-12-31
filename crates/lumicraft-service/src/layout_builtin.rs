//! V4-19 任务2 · 随包内置排版模板与成片示例。
//!
//! 分工：本模块只定义「随包示例是什么」——三件可离线选择的版式
//! （摄影边框、规则拼图、自由排版）的空框模板文档与示例卡描述。
//! 示例小图由 `examples/gen_v4_19_layout_examples.rs` 经正式整幅求值
//! （[`crate::layout_export::export_layout_bytes`]，与预览/导出同一求值器）
//! 预先制作、随包交付；模板本身不含任何照片绑定、待放项或示例文字，
//! 从模板新建的作品与示例素材无关。

use lumicraft_core::{
    CanvasBackground, FrameBorder, FrameFit, FrameFraming, FrameTransform, LayoutDocument,
    LayoutNode, LayoutNodeKind, LinearRgb, ROOT_NODE_ID,
};

/// 随包内置模板卡：示例小图与该卡用于建立的版式。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BuiltinTemplateCard {
    /// 稳定模板 ID；发布后不改名。
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub canvas_width: u32,
    pub canvas_height: u32,
    /// 模板内空画框数；新建作品即得这些空框。
    pub frame_count: usize,
    /// 随包示例小图相对正式前端的路径（只读展示，不进新作）。
    pub example_path: &'static str,
}

/// 三件随包示例的描述（顺序即首屏展示顺序）。
#[must_use]
pub fn builtin_template_cards() -> Vec<BuiltinTemplateCard> {
    vec![
        BuiltinTemplateCard {
            id: "photo-border",
            name: "摄影边框",
            description: "宽留白画框、圆角与投影，适合单张成片",
            canvas_width: 1600,
            canvas_height: 1200,
            frame_count: 1,
            example_path: "assets/layout-examples/photo-border.jpg",
        },
        BuiltinTemplateCard {
            id: "photo-grid",
            name: "规则拼图",
            description: "2×2 网格、留边与间距，可按组序填图",
            canvas_width: 1600,
            canvas_height: 1200,
            frame_count: 4,
            example_path: "assets/layout-examples/photo-grid.jpg",
        },
        BuiltinTemplateCard {
            id: "free-canvas",
            name: "自由排版",
            description: "错开摆放多框，加文字与基础图形",
            canvas_width: 1920,
            canvas_height: 1080,
            frame_count: 2,
            example_path: "assets/layout-examples/free-canvas.jpg",
        },
    ]
}

fn empty_frame(
    node_id: u64,
    name: &str,
    transform: FrameTransform,
    border: FrameBorder,
) -> LayoutNode {
    LayoutNode {
        node_id,
        name: name.to_string(),
        kind: LayoutNodeKind::Frame {
            framing: FrameFraming {
                fit: FrameFit::Fill,
                scale_percent: 100,
                center_x_permille: 500,
                center_y_permille: 500,
            },
            border,
            binding: None,
            mask: None,
        },
        transform,
        visible: true,
        locked: false,
        children: Vec::new(),
    }
}

fn white() -> LinearRgb {
    LinearRgb {
        r: 1.0,
        g: 1.0,
        b: 1.0,
    }
}

/// 按模板 ID 构造空框版式文档；未知 ID 返回 `None`。
///
/// 模板只含空画框与边框样式，不含照片绑定、待放项、文字与切片设置；
/// 从模板新建的作品独立编辑，示例素材与示例文字不进入新作。
#[must_use]
pub fn builtin_template_document(id: &str) -> Option<LayoutDocument> {
    let doc = match id {
        "photo-border" => photo_border_document(),
        "photo-grid" => photo_grid_document(),
        "free-canvas" => free_canvas_document(),
        _ => return None,
    };
    if doc.validate().is_err() {
        return None;
    }
    Some(doc)
}

/// 摄影边框：白底画布 + 单张宽留白圆角大框。
fn photo_border_document() -> LayoutDocument {
    let mut doc = LayoutDocument::blank(1600, 1200);
    doc.background = CanvasBackground::Solid(white());
    doc.margin = 60;
    // 单张大框：宽留白画框（外留白 80‰ 短边 ≈ 96px 的白边），圆角。
    let border = FrameBorder {
        outer_pad_permille: 80,
        radius_permille: 24,
        ..FrameBorder::default()
    };
    doc.root.children.push(empty_frame(
        ROOT_NODE_ID + 1,
        "主图",
        FrameTransform {
            x: 180,
            y: 120,
            width: 1240,
            height: 930,
            ..FrameTransform::default()
        },
        border,
    ));
    doc
}

/// 规则拼图：白底 2×2 网格，留边 40、间距 24，四格等分。
fn photo_grid_document() -> LayoutDocument {
    let mut doc = LayoutDocument::blank(1600, 1200);
    doc.background = CanvasBackground::Solid(white());
    doc.margin = 40;
    doc.gutter = 24;
    let border = FrameBorder {
        radius_permille: 12,
        ..FrameBorder::default()
    };
    let cell_w = (1600_u32 - 2 * 40 - 24) / 2;
    let cell_h = (1200_u32 - 2 * 40 - 24) / 2;
    for index in 0..4 {
        let column = u32::try_from(index % 2).unwrap_or(0);
        let row = u32::try_from(index / 2).unwrap_or(0);
        let x = i32::try_from(40 + column * (cell_w + 24)).unwrap_or(0);
        let y = i32::try_from(40 + row * (cell_h + 24)).unwrap_or(0);
        doc.root.children.push(empty_frame(
            ROOT_NODE_ID + 1 + u64::try_from(index).unwrap_or(u64::MAX),
            &format!("格 {}", index + 1),
            FrameTransform {
                x,
                y,
                width: cell_w,
                height: cell_h,
                ..FrameTransform::default()
            },
            border,
        ));
    }
    doc
}

/// 自由排版：透明底，两框错开放置，小框带细白描边。
fn free_canvas_document() -> LayoutDocument {
    let mut doc = LayoutDocument::blank(1920, 1080);
    doc.background = CanvasBackground::Transparent;
    doc.margin = 0;
    let border = FrameBorder {
        outer_pad_permille: 20,
        radius_permille: 16,
        ..FrameBorder::default()
    };
    let small = FrameBorder {
        outer_pad_permille: 12,
        radius_permille: 16,
        stroke_permille: 12,
        stroke_color: white(),
        ..FrameBorder::default()
    };
    doc.root.children.push(empty_frame(
        ROOT_NODE_ID + 1,
        "主图",
        FrameTransform {
            x: 90,
            y: 120,
            width: 980,
            height: 700,
            ..FrameTransform::default()
        },
        border,
    ));
    doc.root.children.push(empty_frame(
        ROOT_NODE_ID + 2,
        "副图",
        FrameTransform {
            x: 1010,
            y: 420,
            width: 800,
            height: 540,
            ..FrameTransform::default()
        },
        small,
    ));
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_and_documents_match() {
        let cards = builtin_template_cards();
        assert_eq!(cards.len(), 3);
        for card in &cards {
            let doc = builtin_template_document(card.id).expect("内置模板应可构造");
            assert_eq!(doc.canvas_width, card.canvas_width);
            assert_eq!(doc.canvas_height, card.canvas_height);
            assert_eq!(doc.frame_ids().len(), card.frame_count);
            assert!(
                doc.root.children.iter().all(|node| match &node.kind {
                    LayoutNodeKind::Frame { binding, .. } => binding.is_none(),
                    _ => false,
                }),
                "模板只含空框"
            );
            assert!(doc.pending.is_empty(), "模板不带待放项");
            assert!(doc.validate().is_ok());
            assert!(
                card.example_path.starts_with("assets/layout-examples/"),
                "示例小图固定在随包资源目录"
            );
        }
        assert!(builtin_template_document("missing").is_none());
    }

    #[test]
    fn template_documents_survive_json_roundtrip() {
        for card in builtin_template_cards() {
            let doc = builtin_template_document(card.id).unwrap();
            let json = serde_json::to_string(&doc).unwrap();
            let back: LayoutDocument = serde_json::from_str(&json).unwrap();
            assert_eq!(back, doc);
        }
    }
}
