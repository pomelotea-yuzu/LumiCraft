//! C28 T09 · 正式分析入口的真实质量表（本机，不入仓）。
//!
//! 用 `culling_start`（与产品命令同一条正式分析入口）对 T01 已预标的真人睁/闭眼样片
//! 检查一次，逐类核对命中/完成不命中/不判与原因。这里只对已有真实标签的闭眼类出具
//! 证据；模糊/过曝/相似的正例与易混淆对照未在 T01 登记，按止损门记为缺口，不代签。
//! 单独 `-- --ignored --nocapture` 运行，样片用环境变量指定（授权本机输入）。

#![allow(clippy::doc_markdown, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use lumicraft_service::{EditorService, culling_flow::CullingStart};

fn copy_sample(root: &Path, src: &str, name: &str) -> PathBuf {
    let dst = root.join(name);
    fs::copy(src, &dst).unwrap();
    dst
}

#[test]
#[ignore = "本机授权样片 + LUMICRAFT_C28_CLOSED_SAMPLE / LUMICRAFT_C28_OPEN_SAMPLE"]
fn formal_entry_quality_table_closed_eye_category() {
    let closed = std::env::var("LUMICRAFT_C28_CLOSED_SAMPLE").expect("闭眼候选路径");
    let open = std::env::var("LUMICRAFT_C28_OPEN_SAMPLE").expect("睁眼候选路径");
    let root = std::env::temp_dir().join(format!("lumicraft-c28-quality-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let a = copy_sample(&root, &closed, "01_closed.jpg");
    let b = copy_sample(&root, &open, "02_open.jpg");

    let service = EditorService::new();
    // 不接档库：C28 只读分析不依赖档库，也不写项目/编辑。
    service.open_group(&[a, b]).unwrap();
    let ws = service.workspace_snapshot().unwrap();
    let intent = service.culling_alloc_intent();
    service
        .culling_start(&CullingStart {
            workspace_id: ws.id.clone(),
            binding_generation: ws.binding_generation,
            intent,
            refresh: false,
            member_ids: Vec::new(),
            checks: lumicraft_service::culling::rules::CheckOptions::default(),
            retry_failed: false,
        })
        .unwrap();

    let status = service.culling_status().unwrap();
    assert_eq!(status.total, 2);
    assert!(status.has_result);
    assert!(status.group_unavailable.is_empty(), "本机 Vision 应可用");

    let view = service.culling_begin_view(status.run_id).unwrap();
    assert!(service.culling_authorize_view(&view));
    let page = service.culling_page(&view, 32).unwrap();
    assert_eq!(page.items.len(), 2);

    let mut by_id = std::collections::HashMap::new();
    for item in &page.items {
        by_id.insert(item.photo_id.clone(), item);
        eprintln!(
            "item {} suggestions={:?} states={:?}",
            item.photo_id, item.suggestions, item.states
        );
    }
    let id_a = ws.entries[0].photo_id.clone();
    let id_b = ws.entries[1].photo_id.clone();
    let closed_item = by_id.get(&id_a).unwrap();
    let open_item = by_id.get(&id_b).unwrap();

    // T01 标签：01 闭眼应命中；02 睁眼应检查完成不命中。
    assert!(
        closed_item
            .suggestions
            .iter()
            .any(|s| s.kind == "maybe_eyes_closed"),
        "闭眼候选应在闭眼类命中"
    );
    assert!(
        !open_item
            .suggestions
            .iter()
            .any(|s| s.kind == "maybe_eyes_closed"),
        "睁眼候选不应命中闭眼类"
    );
    assert!(service.culling_ack_page(page.page_token));

    let _ = fs::remove_dir_all(&root);
}
