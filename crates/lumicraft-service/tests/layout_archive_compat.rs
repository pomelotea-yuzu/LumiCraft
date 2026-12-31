//! V4-19 任务12 定向验证：存档读回与兼容路径。
//!
//! 口径：重开读回框、文字、背景、切片设置与历史；打开（浏览）不推进修订；
//! 视图状态与作品内容分离（各自持久、互不推进对方）。

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lumicraft_core::{SliceSettings, TextAlign, TextContent};
use lumicraft_service::{EditorService, LayoutNavigate};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v419-compat-{tag}-{nanos}-{}",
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

#[test]
fn reopen_reads_content_and_view_state_stays_separate() {
    let root = temp_dir("compat");
    let service = new_service(&root);
    let created = service.layout_create_blank(1200, 900, "兼容作品").unwrap();
    let asset_id = created.asset_id;
    // 内容：空框、文字、背景、切片设置。
    let (rev2, frame1) = service
        .layout_add_empty_frame(&asset_id, created.revision, "兼容作品")
        .unwrap();
    let (rev3, text_id) = {
        // 文字节点经 edit 接口写入：先经 addTextLayer 等价路径——这里直接通过
        // 文档提交（与服务同一校验入口）。
        let opened = service.layout_open(&asset_id).unwrap();
        let mut document = opened.document;
        let mut max = lumicraft_core::ROOT_NODE_ID;
        for child in &document.root.children {
            max = max.max(child.node_id);
        }
        let node_id = max + 1;
        document.root.children.push(lumicraft_core::LayoutNode {
            node_id,
            name: "标题".to_string(),
            kind: lumicraft_core::LayoutNodeKind::Text(TextContent {
                lines: vec!["山与湖".to_string()],
                font_size: 48,
                align: TextAlign::Right,
                ..TextContent::default()
            }),
            transform: lumicraft_core::FrameTransform {
                x: 600,
                y: 60,
                width: 500,
                height: 80,
                ..lumicraft_core::FrameTransform::default()
            },
            visible: true,
            locked: false,
            children: Vec::new(),
        });
        document.background = lumicraft_core::CanvasBackground::Solid(lumicraft_core::LinearRgb {
            r: 1.0,
            g: 1.0,
            b: 1.0,
        });
        document.slices = Some(SliceSettings::grid(2, 2));
        let revision = service
            .layout_commit_step(&asset_id, rev2, "兼容作品", &document, "")
            .unwrap();
        (revision, node_id)
    };
    // 视图状态单独持久（不推进修订）。
    let view_state = r#"{"selection":[2],"zoom":1.25,"panX":40,"panY":-10}"#;
    let view_revision = {
        let opened = service.layout_open(&asset_id).unwrap();
        service
            .layout_commit_step(&asset_id, rev3, "兼容作品", &opened.document, view_state)
            .unwrap()
    };
    assert_eq!(view_revision, rev3, "等值提交（视图状态变化）不推进修订");

    // 全新服务实例重开：内容与视图状态各自读回（先释放第一个实例的档库锁）。
    drop(service);
    let reopened = new_service(&root);
    let opened = reopened.layout_open(&asset_id).unwrap();
    assert_eq!(opened.revision, rev3, "重开读回修订");
    let document = opened.document;
    assert!(document.frame_ids().contains(&frame1), "画框读回");
    assert!(
        document.root.children.iter().any(|n| n.node_id == text_id),
        "文字节点读回"
    );
    assert!(document.slices.is_some(), "切片设置读回");
    assert!(matches!(
        document.background,
        lumicraft_core::CanvasBackground::Solid(_)
    ));
    assert!(
        opened.view_state.contains("1.25"),
        "视图状态读回（与内容分离持久）"
    );
    // 浏览（再次打开）不推进修订。
    let again = reopened.layout_open(&asset_id).unwrap();
    assert_eq!(again.revision, rev3, "浏览不推进修订");
    // 撤销/重做各一步：回到文本前状态再回来。
    let undone = reopened
        .layout_navigate_history(&asset_id, rev3, LayoutNavigate::Undo)
        .unwrap();
    assert!(undone.is_some(), "撤销一步");
    let after_undo = reopened.layout_open(&asset_id).unwrap();
    assert_eq!(after_undo.revision, rev2, "撤销回到前一步");
    let redone = reopened
        .layout_navigate_history(&asset_id, rev2, LayoutNavigate::Redo)
        .unwrap();
    assert!(redone.is_some(), "重做一步");
    let after_redo = reopened.layout_open(&asset_id).unwrap();
    assert_eq!(after_redo.document.root.children.len(), 2, "重做恢复内容");
}
