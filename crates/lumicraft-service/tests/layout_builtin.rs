//! V4-19 任务2 定向验证：随包内置模板卡与从内置模板新建作品。
//!
//! 口径：模板卡离线可列（不依赖活动工作区）；从模板新建得到独立作品，
//! 空框版式原样带入，无照片绑定、无待放项（示例素材不进新作）。

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::LayoutNodeKind;
use lumicraft_service::EditorService;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_root(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v419-builtin-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn builtin_cards_listed_without_workspace() {
    // 模板卡是随包静态定义：不接档库也可列（离线可选）。
    let cards = lumicraft_service::layout_builtin::builtin_template_cards();
    assert_eq!(cards.len(), 3);
    let ids: Vec<&str> = cards.iter().map(|c| c.id).collect();
    assert_eq!(ids, ["photo-border", "photo-grid", "free-canvas"]);
    for card in &cards {
        assert!(!card.example_path.is_empty());
        assert!(card.frame_count >= 1);
    }
}

#[test]
fn create_from_builtin_brings_empty_frames_only() {
    let root = temp_root("create");
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    for card in lumicraft_service::layout_builtin::builtin_template_cards() {
        let opened = service
            .layout_create_from_builtin(card.id, "内置模板作品")
            .unwrap();
        assert_eq!(opened.revision, 1);
        assert_eq!(opened.document.canvas_width, card.canvas_width);
        assert_eq!(opened.document.canvas_height, card.canvas_height);
        let frames: Vec<&lumicraft_core::LayoutNode> = opened
            .document
            .root
            .children
            .iter()
            .filter(|n| n.kind.is_frame())
            .collect();
        assert_eq!(frames.len(), card.frame_count, "{}", card.id);
        for frame in &frames {
            let LayoutNodeKind::Frame { binding, mask, .. } = &frame.kind else {
                unreachable!()
            };
            assert!(binding.is_none(), "{} 模板框无照片绑定", card.id);
            assert!(mask.is_none(), "{} 模板框无布局蒙版", card.id);
        }
        assert!(opened.document.pending.is_empty(), "模板不带待放项");
        assert!(opened.document.slices.is_none(), "模板不带切片设置");
        // 重开读回同一份文档（存档持久化成立）。
        let reopened = service.layout_open(&opened.asset_id).unwrap();
        assert_eq!(reopened.document, opened.document);
    }
}

#[test]
fn unknown_builtin_template_rejected() {
    let root = temp_root("unknown");
    let service = EditorService::new();
    service
        .attach_archive(&root.join("data").join("workspace"))
        .unwrap();
    let error = service
        .layout_create_from_builtin("missing-template", "x")
        .unwrap_err();
    assert!(
        error.stable_code().contains("builtin_template_missing"),
        "未知模板返回稳定诊断: {error}"
    );
}
