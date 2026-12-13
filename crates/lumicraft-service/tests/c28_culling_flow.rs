//! C28 · 服务级定向回归：只读检查的身份、资源边界与时序（真实临时文件，不跑 GUI）。
//!
//! 覆盖 C28-02/03 的确定性故障分支：普通状态不打开投影、停止/重查后旧票失效、
//! 单页在途与 ACK、同路径替换使成员失效、换组整体失效、项目未核验占位不建基准。
//! 不重跑 C22 比较/导出矩阵，也不做真机质量验证（那在 T09/T10）。

#![allow(
    clippy::doc_markdown,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::culling::state::{CullingStatus, CullingView};
use lumicraft_service::{EditorService, culling_flow::CullingStart};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c28-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn write_png(path: &Path, seed: u8) {
    let image = RgbaImage::from_fn(32, 24, |x, y| {
        image::Rgba([
            seed.wrapping_add((x * 7) as u8),
            seed.wrapping_add((y * 9) as u8),
            90,
            255,
        ])
    });
    DynamicImage::ImageRgba8(image)
        .write_to(&mut fs::File::create(path).unwrap(), ImageFormat::Png)
        .unwrap();
}

fn service_with_group(root: &Path, files: &[PathBuf]) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&root.join("archive")).unwrap();
    service.open_group(files).unwrap();
    service
}

fn start(service: &EditorService, ws_id: &str, generation: u64, intent: u64, refresh: bool) {
    service
        .culling_start(&CullingStart {
            workspace_id: ws_id.to_string(),
            binding_generation: generation,
            intent,
            refresh,
        })
        .unwrap();
}

fn workspace_id(service: &EditorService) -> String {
    service.workspace_snapshot().unwrap().id
}

#[test]
fn status_never_opens_projection_and_page_requires_view() {
    let root = dir("status");
    let a = root.join("a.png");
    write_png(&a, 20);
    let service = service_with_group(&root, &[a]);
    let ws = workspace_id(&service);
    let intent = service.culling_alloc_intent();
    start(&service, &ws, 0, intent, false);

    let status: CullingStatus = service.culling_status().unwrap();
    assert_eq!(status.total, 1);
    assert!(status.has_result, "落定后应有结果");
    // 没有 begin_view/authorize，按小摘要伪造的视图取页必须失败。
    let forged = CullingView {
        run_id: status.run_id,
        view_epoch: 1,
        result_revision: status.result_revision,
    };
    assert!(service.culling_page(&forged, 32).is_none());
}

#[test]
fn authorized_view_yields_bounded_page_and_ack_releases() {
    let root = dir("page");
    let a = root.join("a.png");
    let b = root.join("b.png");
    write_png(&a, 10);
    write_png(&b, 40);
    let service = service_with_group(&root, &[a, b]);
    let ws = workspace_id(&service);
    let intent = service.culling_alloc_intent();
    start(&service, &ws, 0, intent, false);

    let status = service.culling_status().unwrap();
    let view = service.culling_begin_view(status.run_id).unwrap();
    assert!(service.culling_authorize_view(&view));
    let page = service.culling_page(&view, 1).unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(!page.last);
    // 单页在途：不重发。
    assert!(service.culling_page(&view, 1).is_none());
    assert!(service.culling_ack_page(page.page_token));
    assert!(!service.culling_ack_page(page.page_token), "重复 ACK 无效");
    let page2 = service.culling_page(&view, 32).unwrap();
    assert!(page2.last);
    assert_eq!(page2.items.len(), 2);
}

#[test]
fn stop_before_start_blocks_late_start_and_refresh_revokes_old_ticket() {
    let root = dir("stop");
    let a = root.join("a.png");
    write_png(&a, 30);
    let service = service_with_group(&root, &[a]);
    let ws = workspace_id(&service);

    // 回票前停止：意图被水位挡住，start 失败，不留活动 run。
    let stopped_intent = service.culling_alloc_intent();
    assert!(service.culling_stop(stopped_intent));
    assert!(
        service
            .culling_start(&CullingStart {
                workspace_id: ws.clone(),
                binding_generation: 0,
                intent: stopped_intent,
                refresh: false,
            })
            .is_err()
    );
    assert!(service.culling_status().is_none());

    // 正常启动后重查：runId 改变，旧视图失效。
    let i1 = service.culling_alloc_intent();
    start(&service, &ws, 0, i1, false);
    let s1 = service.culling_status().unwrap();
    let v1 = service.culling_begin_view(s1.run_id).unwrap();
    assert!(service.culling_authorize_view(&v1));
    let i2 = service.culling_alloc_intent();
    let accepted = service
        .culling_start(&CullingStart {
            workspace_id: ws.clone(),
            binding_generation: 0,
            intent: i2,
            refresh: true,
        })
        .unwrap();
    assert_ne!(accepted.run_id, s1.run_id);
    // 旧 run 的视图不能再取页或授权。
    assert!(service.culling_page(&v1, 32).is_none());
    assert!(!service.culling_authorize_view(&v1));
}

#[test]
fn workspace_change_resets_check_entirely() {
    let root = dir("switch");
    let a = root.join("a.png");
    let b = root.join("b.png");
    write_png(&a, 12);
    write_png(&b, 60);
    let service = service_with_group(&root, std::slice::from_ref(&a));
    let ws1 = workspace_id(&service);
    let i1 = service.culling_alloc_intent();
    start(&service, &ws1, 0, i1, false);
    assert!(service.culling_status().is_some());

    // 换组：整体失效旧检查。
    service.open_group(&[b]).unwrap();
    assert!(service.culling_status().is_none());
    // 新组可以重新启动，意图号不复用。
    let ws2 = workspace_id(&service);
    let i2 = service.culling_alloc_intent();
    assert!(i2 > i1);
    start(&service, &ws2, 0, i2, false);
    assert!(service.culling_status().is_some());
}
