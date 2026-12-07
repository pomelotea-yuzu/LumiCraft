//! T15：预览帧与 IPC 封包在真实分配前记账，租约随最后一个持有者归还。
#![allow(clippy::cast_possible_truncation)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::RenderTarget;
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditorService, FrameMeta, Observation, PreviewDecision, ServiceError, ViewportSignature,
};

#[path = "support/ramp.rs"]
mod ramp;

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("lumicraft-frame-{tag}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 8,
        height: 6,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn open(dir: &Path, config: BudgetConfig) -> EditorService {
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(32, 20, 255)).unwrap();
    let service = EditorService::with_config(config, FaultInjector::none());
    service.open(&shot).unwrap();
    service.commit().unwrap();
    service
}

fn capture(service: &EditorService) -> lumicraft_service::PreviewFrame {
    let published = service.publish_viewport(1, viewport()).unwrap();
    let decision = service
        .request_preview_published(
            1,
            published,
            RenderTarget::Fit {
                width: 4,
                height: 3,
            },
            Observation::After,
        )
        .expect("已发布视图的请求应被接纳");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    service.execute_preview(&task).expect("执行应成功")
}

fn meta_of(frame: &lumicraft_service::PreviewFrame) -> FrameMeta {
    FrameMeta {
        version: lumicraft_service::FRAME_VERSION,
        source_id: "test".to_string(),
        view_generation: frame.identity.view_generation,
        viewport: frame.identity.viewport,
        edit_generation: frame.identity.edit_generation,
        seq: frame.seq,
        plan_id: frame.plan_id.clone(),
        width: frame.pixels.width,
        height: frame.pixels.height,
        color_space: "srgb".to_string(),
        accepted: true,
        render_us: 0,
        composition: lumicraft_service::CompositionWire::neutral((2, 2), 0),
    }
}

#[test]
fn preview_frame_lease_lives_with_the_frame() {
    let dir = workdir("frame");
    let service = open(&dir, BudgetConfig::default());
    let frame = capture(&service);
    let bytes = u64::try_from(frame.pixels.rgba.len()).unwrap();
    assert_eq!(
        service.budget_snapshot().preview_frame,
        bytes,
        "帧租约必须还在帧上"
    );
    assert!(service.budget_snapshot().peak_frame >= bytes);
    let held = frame.clone();
    drop(frame);
    assert_eq!(
        service.budget_snapshot().preview_frame,
        bytes,
        "还有克隆持有者时不得提前归还"
    );
    drop(held);
    assert_eq!(service.budget_snapshot().preview_frame, 0);

    // 预算太小时在分配前拒绝，且不留占用
    let tight = open(
        &dir,
        BudgetConfig {
            max_frame_bytes: 1,
            ..BudgetConfig::default()
        },
    );
    let published = tight.publish_viewport(1, viewport()).unwrap();
    let decision = tight
        .request_preview_published(
            1,
            published,
            RenderTarget::Fit {
                width: 4,
                height: 3,
            },
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    assert_eq!(
        tight.execute_preview(&task).unwrap_err(),
        ServiceError::BudgetOverLimit("preview_frame")
    );
    assert_eq!(tight.budget_snapshot().preview_frame, 0);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn ipc_copy_is_leased_at_the_packet_boundary_and_released_with_it() {
    let dir = workdir("ipc");
    let service = open(&dir, BudgetConfig::default());
    let frame = capture(&service);
    let meta = meta_of(&frame);
    let packet = service.encode_frame(&meta, &frame.pixels.rgba).unwrap();
    let bytes = u64::try_from(packet.len()).unwrap();
    assert_eq!(service.budget_snapshot().ipc_copy, bytes);
    assert!(service.budget_snapshot().peak_ipc >= bytes);
    drop(packet);
    assert_eq!(
        service.budget_snapshot().ipc_copy,
        0,
        "封包失败/交接后必须归还"
    );

    // IPC 预算拒绝发生在分配前
    let tight = open(
        &dir,
        BudgetConfig {
            max_ipc_bytes: 1,
            ..BudgetConfig::default()
        },
    );
    let frame = capture(&tight);
    let meta = meta_of(&frame);
    assert_eq!(
        tight.encode_frame(&meta, &frame.pixels.rgba).unwrap_err(),
        ServiceError::BudgetOverLimit("ipc_copy")
    );
    assert_eq!(tight.budget_snapshot().ipc_copy, 0);
    std::fs::remove_dir_all(&dir).ok();
}
