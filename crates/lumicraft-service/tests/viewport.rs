//! T19：视口先发布、预览只取票；旧会话／旧视口不得写状态。
#![allow(clippy::cast_possible_truncation)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::RenderTarget;
use lumicraft_service::{
    EditorService, Observation, PreviewDecision, PreviewEvent, ServiceError, ViewportSignature,
};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-viewport-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport(width: u32, height: u32, pan: i32) -> ViewportSignature {
    ViewportSignature {
        width,
        height,
        dpr_milli: 2000,
        pan_x: pan,
        pan_y: 0,
    }
}

fn open(dir: &Path) -> EditorService {
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(32, 20, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    service.commit().unwrap();
    service
}

fn fit() -> RenderTarget {
    RenderTarget::Fit {
        width: 8,
        height: 6,
    }
}

fn run(service: &EditorService, seq: u64, published: lumicraft_service::PublishedView) -> bool {
    let decision = service
        .request_preview_published(seq, published, fit(), Observation::After)
        .expect("已发布视图的请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("执行应成功");
    let completion = service.complete_preview(task.token, Ok(frame));
    completion
        .events
        .iter()
        .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
}

#[test]
fn publish_is_monotonic_and_preview_never_writes_the_view() {
    let dir = workdir("monotonic");
    let service = open(&dir);
    let ack1 = service
        .publish_viewport(1, viewport(1600, 1000, 0))
        .unwrap();
    assert!(ack1.generation >= 1, "发布会推进视图代次");
    // 逆序意图直接拒绝
    assert_eq!(
        service.publish_viewport(1, viewport(1600, 1000, 8)),
        Err(ServiceError::Stale("view_intent"))
    );
    assert!(run(&service, 1, ack1));
    // 预览结束后视图代次没有被改写：下一号意图仍按序推进
    let ack2 = service
        .publish_viewport(2, viewport(1600, 1000, 8))
        .unwrap();
    assert_eq!(ack2.generation, ack1.generation + 1);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn stale_viewport_or_old_session_cannot_take_a_preview_ticket() {
    let dir = workdir("stale");
    let service = open(&dir);
    let old = service
        .publish_viewport(1, viewport(1600, 1000, 0))
        .unwrap();
    let fresh = service
        .publish_viewport(2, viewport(1600, 1000, 16))
        .unwrap();
    // 旧视口的票在发布新视图之后必须按 stale_context 结算
    assert_eq!(
        service.request_preview_published(1, old, fit(), Observation::After),
        Err(ServiceError::Stale("stale_context"))
    );
    // 代次对但几何不同样拒绝
    let wrong = lumicraft_service::PublishedView {
        intent: fresh.intent,
        generation: fresh.generation,
        viewport: viewport(1600, 1000, 99),
    };
    assert_eq!(
        service.request_preview_published(2, wrong, fit(), Observation::After),
        Err(ServiceError::Stale("stale_context"))
    );
    assert!(run(&service, 3, fresh));
    // 同内容重开：旧发布与旧意图都不得复活
    service.open(&dir.join("ramp.png")).unwrap();
    service.commit().unwrap();
    assert_eq!(
        service.request_preview_published(4, fresh, fit(), Observation::After),
        Err(ServiceError::Stale("stale_context"))
    );
    let new_session = service
        .publish_viewport(1, viewport(1600, 1000, 0))
        .unwrap();
    assert!(run(&service, 5, new_session));
    std::fs::remove_dir_all(&dir).ok();
}
