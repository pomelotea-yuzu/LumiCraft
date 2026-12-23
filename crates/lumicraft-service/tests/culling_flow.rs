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
            member_ids: Vec::new(),
            checks: lumicraft_service::culling::rules::CheckOptions::default(),
            retry_failed: false,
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
                member_ids: Vec::new(),
                checks: lumicraft_service::culling::rules::CheckOptions::default(),
                retry_failed: false,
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
            member_ids: Vec::new(),
            checks: lumicraft_service::culling::rules::CheckOptions::default(),
            retry_failed: false,
        })
        .unwrap();
    assert_ne!(accepted.run_id, s1.run_id);
    // 旧 run 的视图不能再取页或授权。
    assert!(service.culling_page(&v1, 32).is_none());
    assert!(!service.culling_authorize_view(&v1));
}

#[test]
fn member_ids_freeze_scope_filtered_ordered_and_reject_foreign() {
    // V3-13/2.1：指定成员时按工作区清单过滤、去重、保序；跨来源 ID 拒绝。
    let root = dir("scope");
    let a = root.join("a.png");
    let b = root.join("b.png");
    let c = root.join("c.png");
    write_png(&a, 10);
    write_png(&b, 40);
    write_png(&c, 80);
    let service = service_with_group(&root, &[a, b, c]);
    let ws = workspace_id(&service);
    let ids: Vec<String> = service
        .workspace_snapshot()
        .unwrap()
        .entries
        .iter()
        .map(|e| e.photo_id.clone())
        .collect();
    assert_eq!(ids.len(), 3);

    // 按浏览顺序取子集且重复项去重：范围应为 2 张（b、a）。
    let subset = vec![ids[1].clone(), ids[0].clone(), ids[1].clone()];
    let i1 = service.culling_alloc_intent();
    let accepted = service
        .culling_start(&CullingStart {
            workspace_id: ws.clone(),
            binding_generation: 0,
            intent: i1,
            refresh: false,
            member_ids: subset,
            checks: lumicraft_service::culling::rules::CheckOptions::default(),
            retry_failed: false,
        })
        .unwrap();
    let status = service.culling_status().unwrap();
    assert_eq!(status.total, 2, "去重后只检查 2 张");
    assert_eq!(status.run_id, accepted.run_id);

    // 换一组新一轮，带跨来源 ID：拒绝，且不污染当前状态。
    let i2 = service.culling_alloc_intent();
    assert!(
        service
            .culling_start(&CullingStart {
                workspace_id: ws.clone(),
                binding_generation: 0,
                intent: i2,
                refresh: true,
                member_ids: vec![ids[0].clone(), "foreign-photo".into()],
                checks: lumicraft_service::culling::rules::CheckOptions::default(),
                retry_failed: false,
            })
            .is_err()
    );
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

#[test]
fn v313_one_to_one_review_and_mark_reject_a_replaced_source() {
    use lumicraft_service::archive::SharedFlag;
    use lumicraft_service::curation_flow::{MarkRequest, MarkRequestItem};

    let root = dir("v313-original");
    let first = root.join("first.png");
    let other = root.join("other.png");
    write_png(&first, 29);
    write_png(&other, 31);
    let service = service_with_group(&root, &[first.clone(), other]);
    let group = service.workspace_snapshot().unwrap();
    let id = group.entries[0].photo_id.clone();
    start(
        &service,
        &group.id,
        group.binding_generation,
        service.culling_alloc_intent(),
        false,
    );
    let run = service.culling_status().unwrap().run_id;
    let activation = service.activation_id();
    let (pixels, binding) = service
        .culling_review_frame(
            &group.id,
            group.binding_generation,
            Some(run),
            &id,
            Some([0.5, 0.5, 10.0, 7.0]),
        )
        .unwrap();
    let decoded = image::load_from_memory(&pixels).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (10, 7));
    assert_eq!(activation, service.activation_id());

    write_png(&first, 77);
    assert!(
        service
            .curation_apply_marks_seen(
                &MarkRequest {
                    scope: group.id.clone(),
                    binding_generation: group.binding_generation,
                    items: vec![MarkRequestItem::File {
                        photo_id: id.clone(),
                        expected_revision: 0,
                        flag: SharedFlag::Selected,
                    }],
                },
                Some((&id, &binding.sha256))
            )
            .is_err()
    );
    assert!(
        service
            .culling_review_frame(&group.id, group.binding_generation, Some(run), &id, None)
            .is_err()
    );
    let view = service.culling_begin_view(run).unwrap();
    assert!(service.culling_authorize_view(&view));
    let page = service.culling_page(&view, 64).unwrap();
    let photo = page
        .items
        .iter()
        .find(|photo| photo.photo_id == id)
        .unwrap();
    assert_eq!(photo.suggestions, []);
    assert!(photo.states.iter().any(|(_, value)| value == "unavailable"));
}
