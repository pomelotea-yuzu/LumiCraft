//! V4-05 · 3.2 受控恢复：临时帧预算不足时确认值保留且可重试，无需重做编辑。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::{ParamValue, RenderTarget};
use lumicraft_service::budget::BudgetConfig;
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, ServiceError,
    ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn workdir() -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-preview-recovery-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 240,
        height: 200,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn open(dir: &Path) -> EditorService {
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(40, 24, 255)).unwrap();
    let service = EditorService::with_config(
        BudgetConfig {
            // 只够更小适窗帧（20×12×4=960），容不下满幅 40×24×4=3,840。
            max_frame_bytes: 1_000,
            ..BudgetConfig::default()
        },
        FaultInjector::none(),
    );
    service.open(&shot).unwrap();
    service
}

#[test]
fn temporary_frame_budget_shortage_keeps_confirmed_edit_and_allows_retry() {
    let dir = workdir();
    let service = open(&dir);
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(
            token,
            1,
            1,
            &[EditPatch::Global {
                key: "exposure.ev".into(),
                value: ParamValue::F32(0.5),
            }],
        )
        .unwrap();
    let settled = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(settled.status, "confirmed");
    let confirmed_before = service.document().unwrap();

    // 大适窗帧：临时预算不足 → 帧租约拒绝，确认值保持不变。
    let decision = service
        .request_preview_observed(
            1,
            viewport(),
            RenderTarget::Fit {
                width: 40,
                height: 24,
            },
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let error = service.execute_preview(&task).unwrap_err();
    assert_eq!(error, ServiceError::BudgetOverLimit("preview_frame"));
    let completion = service.complete_preview(task.token, Err(error));
    assert!(
        !completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "预算拒绝不得画入"
    );
    assert_eq!(service.revision(), Some(1), "确认修订保留");
    assert_eq!(
        service.document().unwrap().content_key(),
        confirmed_before.content_key(),
        "确认值未被拒绝/失败改动"
    );
    assert_eq!(
        service.budget_snapshot().preview_frame,
        0,
        "拒绝路径不留占用"
    );

    // 较小取景（可负担）：无需重做编辑即可重试成功。
    let decision = service
        .request_preview_observed(
            2,
            viewport(),
            RenderTarget::Fit {
                width: 20,
                height: 12,
            },
            Observation::After,
        )
        .unwrap();
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let frame = service.execute_preview(&task).expect("较小帧应可执行");
    let completion = service.complete_preview(task.token, Ok(frame));
    assert!(
        completion
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_))),
        "重试的清晰帧被接纳"
    );
    assert_eq!(service.revision(), Some(1), "重试不改动确认修订");
    let _ = std::fs::remove_dir_all(dir);
}
