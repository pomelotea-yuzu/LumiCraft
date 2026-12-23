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
        kind: lumicraft_service::FRAME_KIND_COMPOSITE.to_string(),
        activation: 0,
        revision: 0,
        has_layer_transform: false,
        display_generation: 0,
        histogram: None,
        gesture_intent: None,
        gesture_patch_seq: None,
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

/// C31/T08（D3/R02）：租约在前端 ack 前一直挂着，命令返回不等于消费；按身份
/// 归还、重复 ack 幂等、错身份不能释放别人的包。
#[test]
fn frame_lease_is_held_until_frontend_ack() {
    let dir = workdir("frame-ack");
    let service = open(&dir, BudgetConfig::default());
    let frame = capture(&service);
    let meta = meta_of(&frame);

    let packet = service.encode_frame(&meta, &frame.pixels.rgba).unwrap();
    let bytes = u64::try_from(packet.len()).unwrap();
    // 桌面桥在移交字节前登记：租约转入待确认表，不随命令返回释放。
    let _out = service.hold_frame(packet, "preview:7".to_string());
    assert_eq!(service.budget_snapshot().ipc_copy, bytes);
    assert_eq!(service.frame_lease_outstanding(), 1);

    // 错身份 / 重复之前：不能释放这份租约。
    assert!(!service.release_frame("preview:8"));
    assert_eq!(service.budget_snapshot().ipc_copy, bytes);
    // 正确身份归还一次；再 ack 幂等返回 false。
    assert!(service.release_frame("preview:7"));
    assert_eq!(service.budget_snapshot().ipc_copy, 0);
    assert!(!service.release_frame("preview:7"));
    assert_eq!(service.frame_lease_outstanding(), 0);
    std::fs::remove_dir_all(&dir).ok();
}

/// 同一身份被迟到请求再次登记时保留**原租约**，立即归还新租（D3/R03）。
/// 两份封包用不同额度，避免“随便退掉一份也会通过”的假证据。
#[test]
fn frame_lease_rehold_keeps_original_lease() {
    let dir = workdir("frame-rehold");
    let service = open(&dir, BudgetConfig::default());
    let frame = capture(&service);
    let meta = meta_of(&frame);

    let first = service.encode_frame(&meta, &frame.pixels.rgba).unwrap();
    let original_bytes = u64::try_from(first.len()).unwrap();
    let _ = service.hold_frame(first, "preview:9".to_string());
    assert_eq!(service.frame_lease_outstanding(), 1);
    assert_eq!(service.budget_snapshot().ipc_copy, original_bytes);

    // 第二份封包故意只装 2×2 像素，额度必须与原租不同。
    let mut smaller = meta.clone();
    smaller.width = 2;
    smaller.height = 2;
    let second = service
        .encode_frame(&smaller, &frame.pixels.rgba[..16])
        .unwrap();
    let late_bytes = u64::try_from(second.len()).unwrap();
    assert_ne!(late_bytes, original_bytes);
    let _ = service.hold_frame(second, "preview:9".to_string());
    assert_eq!(service.frame_lease_outstanding(), 1, "只保留一份在途租约");
    assert_eq!(
        service.budget_snapshot().ipc_copy,
        original_bytes,
        "迟到登记退新租，原租仍在"
    );

    // 正确 ACK 只退原租一次；过期的同 key 晚 ACK 不再动任何租约。
    assert!(service.release_frame("preview:9"));
    assert_eq!(service.budget_snapshot().ipc_copy, 0);
    assert!(!service.release_frame("preview:9"));
    std::fs::remove_dir_all(&dir).ok();
}

/// C31/T08：真实封包从未应答时只隔离本实例的新帧接纳，不靠超时退租；
/// 新实例从干净状态启动，旧实例的 ack key 不能影响新实例的任何租约。
#[test]
fn unanswered_frame_quarantines_instance_without_releasing_lease() {
    let dir = workdir("frame-quarantine");
    let service = open(&dir, BudgetConfig::default());
    let frame = capture(&service);
    let meta = meta_of(&frame);
    let packet = service.encode_frame(&meta, &frame.pixels.rgba).unwrap();
    let bytes = u64::try_from(packet.len()).unwrap();
    let _ = service.hold_frame(packet, "preview:1".to_string());
    assert!(!service.frames_quarantined());

    // 第一次置位生效，重复置位幂等。
    assert!(!service.quarantine_frames());
    assert!(service.quarantine_frames());
    assert!(service.frames_quarantined());
    // 未应答不释放：账本与待确认表都保持原样。
    assert_eq!(service.budget_snapshot().ipc_copy, bytes);
    assert_eq!(service.frame_lease_outstanding(), 1);
    assert!(
        !service.release_frame("preview:999"),
        "错 key 不能释放被隔离实例的在途帧"
    );
    assert_eq!(service.frame_lease_outstanding(), 1);

    // 进程级恢复：新实例干净启动，不接受旧回执。
    let fresh = EditorService::with_config(BudgetConfig::default(), FaultInjector::none());
    assert!(!fresh.frames_quarantined());
    assert_eq!(fresh.frame_lease_outstanding(), 0);
    assert!(!fresh.release_frame("preview:1"));
    assert_eq!(fresh.frame_lease_outstanding(), 0);
    std::fs::remove_dir_all(&dir).ok();
}
