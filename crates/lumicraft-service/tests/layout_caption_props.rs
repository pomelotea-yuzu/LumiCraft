//! V4-20 任务1 定向验证：正式排版工作区的题签对象与属性。
//!
//! 口径（设计 §2）：
//! - 题签从画框来源建立，字段可增删、排序、格式化并切换自动/手动（含留空）/隐藏；
//! - 文字样式与缺失策略随作品修订保存；旧文档缺省为普通文字默认样式与省略策略；
//! - 一次应用一步历史，可单步撤销/重做；重开后样式与字段不丢。

#![allow(clippy::unwrap_used, clippy::too_many_lines)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{
    CaptionEdit, CaptionField, CaptionFieldValue, CaptionMissingPolicy, ExifFieldKind,
    FrameTransform, LayoutDocument, LayoutNodeKind, TextAlign,
};
use lumicraft_service::{EditorService, LayoutNavigate};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v420-caption-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_service(root: &std::path::Path) -> EditorService {
    let workspace = root.join("data").join("workspace");
    std::fs::create_dir_all(&workspace).unwrap();
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service
}

fn caption_of(document: &LayoutDocument, node_id: u64) -> lumicraft_core::Caption {
    let node = document
        .root
        .children
        .iter()
        .find(|n| n.node_id == node_id)
        .unwrap();
    match &node.kind {
        LayoutNodeKind::Caption(caption) => caption.clone(),
        _ => panic!("节点 {node_id} 应为题签"),
    }
}

#[test]
fn caption_props_add_edit_reopen_undo_redo() {
    let root = temp_dir("props");
    let service = new_service(&root);
    let created = service.layout_create_blank(1200, 900, "题签作品").unwrap();
    let asset_id = created.asset_id.clone();
    let (rev2, frame_id) = service
        .layout_add_empty_frame(&asset_id, created.revision, "题签作品")
        .unwrap();
    let (rev3, caption_id) = service
        .layout_add_caption(
            &asset_id,
            rev2,
            frame_id,
            FrameTransform {
                x: 40,
                y: 300,
                width: 360,
                height: 64,
                ..FrameTransform::default()
            },
            "题签作品",
        )
        .unwrap();
    assert_eq!(rev3, rev2 + 1);
    let opened = service.layout_open(&asset_id).unwrap();
    let caption = caption_of(&opened.document, caption_id);
    assert_eq!(caption.source_frame_id, frame_id);
    assert_eq!(
        caption.fields.iter().map(|f| f.kind).collect::<Vec<_>>(),
        vec![
            ExifFieldKind::Camera,
            ExifFieldKind::FocalLength,
            ExifFieldKind::Aperture,
            ExifFieldKind::Shutter,
            ExifFieldKind::Iso,
        ],
        "默认字段为机身/焦距/光圈/快门/感光度"
    );
    assert_eq!(caption.style.font_size, 24);
    assert_eq!(caption.missing, CaptionMissingPolicy::Omit);

    // 增删、排序、格式化并切换自动/手动（空值）/隐藏；保存样式与缺失策略。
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
        CaptionField {
            kind: ExifFieldKind::Camera,
            format: "机：{v}".to_string(),
            value: CaptionFieldValue::Manual("手动机身".to_string()),
        },
    ];
    let edit = CaptionEdit {
        fields: Some(fields.clone()),
        font_family: Some("PingFang SC".to_string()),
        font_weight: Some(600),
        font_size: Some(30),
        letter_spacing_permille: Some(15),
        line_height_permille: Some(1350),
        align: Some(TextAlign::Center),
        wrap: Some(false),
        missing: Some(CaptionMissingPolicy::Placeholder("—".to_string())),
        transform: Some(lumicraft_core::FrameTransformEdit {
            x: Some(48),
            y: Some(312),
            ..lumicraft_core::FrameTransformEdit::default()
        }),
        ..CaptionEdit::default()
    };
    let rev4 = service
        .layout_edit_caption(&asset_id, rev3, caption_id, &edit, "题签作品")
        .unwrap();
    assert_eq!(rev4, rev3 + 1);

    // 释放旧实例后用全新服务实例重开：样式、字段与缺失策略读回。
    drop(service);
    let reopened = new_service(&root);
    let opened = reopened.layout_open(&asset_id).unwrap();
    assert_eq!(opened.revision, rev4);
    let node = opened
        .document
        .root
        .children
        .iter()
        .find(|n| n.node_id == caption_id)
        .unwrap();
    assert_eq!(node.transform.x, 48);
    assert_eq!(node.transform.y, 312);
    let caption = caption_of(&opened.document, caption_id);
    assert_eq!(caption.fields, fields);
    assert_eq!(caption.style.font_family, "PingFang SC");
    assert_eq!(caption.style.font_weight, 600);
    assert_eq!(caption.style.font_size, 30);
    assert_eq!(caption.style.letter_spacing_permille, 15);
    assert_eq!(caption.style.line_height_permille, 1350);
    assert_eq!(caption.style.align, TextAlign::Center);
    assert!(!caption.style.wrap);
    assert_eq!(
        caption.missing,
        CaptionMissingPolicy::Placeholder("—".to_string())
    );

    // 单步撤销回到加入题签时的默认字段与样式；重做恢复编辑结果。
    let undone = reopened
        .layout_navigate_history(&asset_id, rev4, LayoutNavigate::Undo)
        .unwrap()
        .unwrap();
    assert_eq!(undone.revision, rev3);
    let after_undo = caption_of(&undone.document, caption_id);
    assert_eq!(after_undo.fields.len(), 5, "撤销恢复默认字段");
    assert_eq!(after_undo.style.font_size, 24);
    assert_eq!(after_undo.missing, CaptionMissingPolicy::Omit);
    let redone = reopened
        .layout_navigate_history(&asset_id, rev3, LayoutNavigate::Redo)
        .unwrap()
        .unwrap();
    assert_eq!(redone.revision, rev4);
    assert_eq!(caption_of(&redone.document, caption_id).fields, fields);

    // 非法编辑被拒且修订不变：空字段表、来源改为非画框（题签自身）。
    let empty_fields = reopened.layout_edit_caption(
        &asset_id,
        rev4,
        caption_id,
        &CaptionEdit {
            fields: Some(Vec::new()),
            ..CaptionEdit::default()
        },
        "题签作品",
    );
    assert!(empty_fields.is_err(), "空字段表被拒");
    let non_frame_source = reopened.layout_edit_caption(
        &asset_id,
        rev4,
        caption_id,
        &CaptionEdit {
            source_frame_id: Some(caption_id),
            ..CaptionEdit::default()
        },
        "题签作品",
    );
    assert!(non_frame_source.is_err(), "来源必须是画框");
    assert_eq!(
        reopened.layout_open(&asset_id).unwrap().revision,
        rev4,
        "失败编辑不推进修订"
    );

    // 选择另一来源框：题签仍可编辑保存。
    let (rev5, frame2) = reopened
        .layout_add_empty_frame(&asset_id, rev4, "题签作品")
        .unwrap();
    let rev6 = reopened
        .layout_edit_caption(
            &asset_id,
            rev5,
            caption_id,
            &CaptionEdit {
                source_frame_id: Some(frame2),
                ..CaptionEdit::default()
            },
            "题签作品",
        )
        .unwrap();
    let moved = reopened.layout_open(&asset_id).unwrap();
    assert_eq!(moved.revision, rev6);
    assert_eq!(
        caption_of(&moved.document, caption_id).source_frame_id,
        frame2
    );
}

#[test]
fn legacy_caption_document_reads_defaults_and_commits() {
    // 旧文档（V4-20 之前保存）的题签 JSON 没有 style 与 missing 字段。
    let legacy = serde_json::json!({
        "schema": lumicraft_core::LAYOUT_DOCUMENT_SCHEMA_VERSION,
        "tree_version": lumicraft_core::LAYOUT_TREE_VERSION,
        "canvas_width": 800,
        "canvas_height": 600,
        "background": "Transparent",
        "margin": 0,
        "gutter": 0,
        "root": {
            "node_id": 1,
            "name": "画布",
            "kind": "Root",
            "transform": {
                "x": 0, "y": 0, "width": 100, "height": 100,
                "angle_millideg": 0, "flip_h": false, "flip_v": false
            },
            "visible": true,
            "locked": false,
            "children": [
                {
                    "node_id": 2,
                    "name": "框2",
                    "kind": {
                        "Frame": {
                            "framing": {
                                "fit": "Fill", "scale_percent": 100,
                                "center_x_permille": 500, "center_y_permille": 500
                            },
                            "border": {
                                "outer_pad_permille": 0, "inner_pad_permille": 0,
                                "radius_permille": 0, "stroke_permille": 0,
                                "stroke_color": { "r": 0.0, "g": 0.0, "b": 0.0 },
                                "shadow": null
                            },
                            "binding": null,
                            "mask": null
                        }
                    },
                    "transform": {
                        "x": 20, "y": 20, "width": 400, "height": 300,
                        "angle_millideg": 0, "flip_h": false, "flip_v": false
                    },
                    "visible": true,
                    "locked": false,
                    "children": []
                },
                {
                    "node_id": 3,
                    "name": "题签",
                    "kind": {
                        "Caption": {
                            "source_frame_id": 2,
                            "fields": [
                                { "kind": "Camera", "format": "", "value": "Auto" }
                            ]
                        }
                    },
                    "transform": {
                        "x": 20, "y": 340, "width": 400, "height": 60,
                        "angle_millideg": 0, "flip_h": false, "flip_v": false
                    },
                    "visible": true,
                    "locked": false,
                    "children": []
                }
            ]
        },
        "pending": []
    });
    let document: LayoutDocument = serde_json::from_value(legacy).unwrap();
    assert!(document.validate().is_ok(), "{:?}", document.validate());
    let caption = caption_of(&document, 3);
    let defaults = lumicraft_core::TextContent::default();
    assert_eq!(caption.style.font_family, defaults.font_family);
    assert_eq!(caption.style.font_weight, defaults.font_weight);
    assert_eq!(caption.style.font_size, defaults.font_size);
    assert_eq!(caption.style.color, defaults.color);
    assert_eq!(caption.style.align, defaults.align);
    assert_eq!(caption.style.wrap, defaults.wrap);
    assert_eq!(caption.missing, CaptionMissingPolicy::Omit);

    // 经服务提交并重开：缺省样式与省略策略可读、可继续编辑。
    let root = temp_dir("legacy");
    let service = new_service(&root);
    let created = service.layout_create_blank(800, 600, "旧题签").unwrap();
    let asset_id = created.asset_id.clone();
    let rev = service
        .layout_commit_step(&asset_id, created.revision, "旧题签", &document, "")
        .unwrap();
    let opened = service.layout_open(&asset_id).unwrap();
    assert_eq!(opened.revision, rev);
    let stored = caption_of(&opened.document, 3);
    assert_eq!(stored.style, caption.style);
    assert_eq!(stored.missing, CaptionMissingPolicy::Omit);
    // 继续编辑旧题签：缺失策略改为占位文字、字号改大。
    let rev2 = service
        .layout_edit_caption(
            &asset_id,
            rev,
            3,
            &CaptionEdit {
                font_size: Some(36),
                missing: Some(CaptionMissingPolicy::Placeholder("无".to_string())),
                ..CaptionEdit::default()
            },
            "旧题签",
        )
        .unwrap();
    let after = service.layout_open(&asset_id).unwrap();
    assert_eq!(after.revision, rev2);
    let edited = caption_of(&after.document, 3);
    assert_eq!(edited.style.font_size, 36);
    assert_eq!(
        edited.missing,
        CaptionMissingPolicy::Placeholder("无".to_string())
    );
}
