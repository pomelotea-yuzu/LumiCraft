//! V3-10 定向：可继续导出队列的持久化与未完成列表。
//! 只验证新增的队列语义；发布原子性与重试矩阵沿用 c11/c32 的既有证据。
#![allow(
    clippy::manual_let_else,
    clippy::match_wildcard_for_single_variants,
    clippy::nonminimal_bool,
    reason = "测试夹具按可读的断言式风格展开，不追求产品代码的控制流紧凑写法"
)]

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat};
use lumicraft_service::batch_export::{BatchExportRequest, ExportScope, OutputSize};
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::{EditorService, OutputFormat};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-v310-queue-{tag}-{nanos}-{}",
        SEQ.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let img = DynamicImage::new_rgb8(w, h);
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png).unwrap();
    out.into_inner()
}

fn service(dir: &Path) -> EditorService {
    let s = EditorService::new();
    s.attach_archive(&dir.join("workspace")).unwrap();
    s.open_group(&[dir.to_path_buf()]).unwrap();
    s
}

fn all_request(s: &EditorService, out: &Path) -> BatchExportRequest {
    let ws = s.workspace_snapshot().unwrap();
    let manifest = s
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: ws.id.clone(),
            current_photo_id: ws.current.clone().unwrap(),
            activation_id: s.activation_id(),
            scope: ExportScope::All,
            intent: SEQ.fetch_add(1, Ordering::SeqCst) + 1,
        })
        .unwrap();
    let variant = s.variant_info();
    BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: s.activation_id(),
        base_revision: s.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::All,
        format: OutputFormat::Png,
        size: OutputSize::Fit2048,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    }
}

#[test]
fn unfinished_queue_persists_across_reopen() {
    let dir = temp_dir("reopen");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    for name in ["a.png", "b.png"] {
        std::fs::write(dir.join(name), png(32, 24)).unwrap();
    }
    let s = service(&dir);
    assert_eq!(s.export_unfinished().unwrap().len(), 0);

    let req = all_request(&s, &out);
    let batch = match s.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(batch) => batch,
        _ => panic!("首批应被接纳"),
    };
    // 立即停止，驱动会把余项标未执行；队列应保留为可续跑。
    s.export_stop(batch.id);
    let _ = s.export_drive(batch.id).unwrap();

    let queues = s.export_unfinished().unwrap();
    assert_eq!(queues.len(), 1, "停止后应有一条未完成队列");
    assert_eq!(queues[0].items.len(), 2);
    assert_eq!(queues[0].format, "png");

    // 新服务实例（模拟重开）读取同一档库，仍见未完成队列。
    s.close_archive().unwrap();
    drop(s);
    let reopened = service(&dir);
    let queues2 = reopened.export_unfinished().unwrap();
    assert_eq!(queues2.len(), 1, "重开后队列应仍在");
    assert_eq!(queues2[0].batch_id, queues[0].batch_id);

    // 手动继续：只重派未完成项，返回新批次可驱动。
    let qid = queues2[0].batch_id.clone();
    let new_id = reopened.export_continue(&qid).unwrap();
    let done = reopened.export_drive(new_id).unwrap();
    assert!(done.done);
    assert!(done.items.iter().all(|i| matches!(
        i.state,
        lumicraft_service::batch_export::BatchItemState::Published { .. }
    )));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn completed_queue_is_removed_from_unfinished_list() {
    let dir = temp_dir("done");
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(dir.join("a.png"), png(32, 24)).unwrap();
    let s = service(&dir);
    let ws = s.workspace_snapshot().unwrap();
    let variant = s.variant_info();
    let req = BatchExportRequest {
        workspace_id: ws.id,
        current_photo_id: ws.current.clone().unwrap(),
        activation_id: s.activation_id(),
        base_revision: s.revision().unwrap_or(0),
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        base_revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Current,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.clone(),
        target_file: None,
        manifest_id: None,
        naming: None,
        privacy: None,
    };
    let batch = match s.export_begin(&req).unwrap() {
        lumicraft_service::batch_export::BatchStart::Accepted(b) => b,
        _ => panic!("首批应被接纳"),
    };
    let result = s.export_drive(batch.id).unwrap();
    assert!(result.done);
    assert_eq!(
        s.export_unfinished().unwrap().len(),
        0,
        "全项完成后队列应结束"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
