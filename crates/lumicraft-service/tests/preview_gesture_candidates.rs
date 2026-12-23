//! V4-05 · 全局手势候选帧接纳（3.1）：同一活跃手势内后续补丁不让早先候选过期；
//! 确认/取消/切换后严格作废；其他工具仍按编辑代次严格校验。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[path = "support/ramp.rs"]
mod ramp;

use lumicraft_core::{ParamValue, RenderTarget};
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, PreviewTask,
    ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);
static REQ_SEQ: AtomicU64 = AtomicU64::new(1000);

fn workdir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-gesture-preview-{tag}-{}-{n}",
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
    let service = EditorService::new();
    service.open(&shot).unwrap();
    service
}

fn exposure(ev: f32) -> EditPatch {
    EditPatch::Global {
        key: "exposure.ev".into(),
        value: ParamValue::F32(ev),
    }
}

fn request(service: &EditorService, intent: Option<u64>) -> Result<PreviewTask, ServiceError> {
    let seq = REQ_SEQ.fetch_add(1, Ordering::SeqCst);
    let decision = service.request_preview_observed_scoped(
        seq,
        viewport(),
        RenderTarget::Fit {
            width: 240,
            height: 200,
        },
        Observation::After,
        intent,
    )?;
    Ok(match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    })
}

fn finish(service: &EditorService, task: &PreviewTask) -> Vec<PreviewEvent> {
    let outcome = service.execute_preview(task);
    let completion = match outcome {
        Ok(frame) => service.complete_preview(task.token, Ok(frame)),
        Err(error) => service.complete_preview(task.token, Err(error)),
    };
    completion.events
}

fn accepted(events: &[PreviewEvent]) -> bool {
    events
        .iter()
        .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
}

#[test]
fn same_gesture_candidates_accepted_after_newer_patch() {
    let dir = workdir("accept");
    let service = open(&dir);
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[exposure(0.3)])
        .unwrap();
    let first = request(&service, Some(1)).expect("活跃手势候选应被接纳");
    let scope1 = first.identity.gesture.as_ref().expect("候选带手势身份");
    assert_eq!(scope1.intent, 1);
    assert_eq!(scope1.patch_seq, 1);

    // 输入端先接纳后续补丁：编辑代次前进。
    service
        .draft_apply_intent(token, 1, 2, &[exposure(0.6)])
        .unwrap();
    let second = request(&service, Some(1)).expect("后续候选应被接纳");
    let scope2 = second.identity.gesture.as_ref().unwrap();
    assert_eq!(scope2.patch_seq, 2);
    assert!(second.identity.edit_generation > first.identity.edit_generation);

    // 早先冻结的候选在后续补丁到达后仍可完成并被接纳（松手前可画多张候选）。
    assert!(
        accepted(&finish(&service, &first)),
        "同手势已接纳补丁的旧候选不得因后续补丁被作废"
    );
    assert!(accepted(&finish(&service, &second)), "最新候选同样被接纳");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn gesture_candidates_invalid_after_cancel_confirm_or_new_intent() {
    let dir = workdir("invalidate");
    let service = open(&dir);
    // 取消
    let t1 = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(t1, 1, 1, &[exposure(0.4)])
        .unwrap();
    let cancelled_candidate = request(&service, Some(1)).unwrap();
    service.draft_cancel_intent(1).unwrap();
    assert!(
        !accepted(&finish(&service, &cancelled_candidate)),
        "取消后旧候选不得画入"
    );

    // 确认
    let t2 = service.begin_gesture_intent(2).unwrap();
    service
        .draft_apply_intent(t2, 2, 1, &[exposure(0.5)])
        .unwrap();
    let confirmed_candidate = request(&service, Some(2)).unwrap();
    let settled = service.draft_commit_intent(t2, 2).unwrap();
    assert_eq!(settled.status, "confirmed");
    assert!(
        !accepted(&finish(&service, &confirmed_candidate)),
        "确认后旧手势候选不得画入"
    );

    // 新手势的不同意图：旧候选作废
    let t3 = service.begin_gesture_intent(3).unwrap();
    service
        .draft_apply_intent(t3, 3, 1, &[exposure(0.7)])
        .unwrap();
    let third_candidate = request(&service, Some(3)).unwrap();
    service.draft_cancel_intent(3).unwrap();
    let t4 = service.begin_gesture_intent(4).unwrap();
    service
        .draft_apply_intent(t4, 4, 1, &[exposure(0.8)])
        .unwrap();
    let fourth = request(&service, Some(4)).unwrap();
    assert!(
        !accepted(&finish(&service, &third_candidate)),
        "新意图开始后旧手势候选作废"
    );
    assert!(accepted(&finish(&service, &fourth)), "当前手势候选正常接纳");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn gesture_scope_requires_active_gesture() {
    let dir = workdir("require");
    let service = open(&dir);
    // 没有登记意图
    let error = request(&service, Some(9)).unwrap_err();
    assert!(
        matches!(error, ServiceError::Stale("gesture")),
        "无活跃手势时拒绝手势候选: {error:?}"
    );
    // 只登记未应用补丁：仍无活跃手势快照
    let _token = service.begin_gesture_intent(1).unwrap();
    let error = request(&service, Some(1)).unwrap_err();
    assert!(matches!(error, ServiceError::Stale("gesture")));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn non_gesture_preview_still_strict_on_edit_generation() {
    let dir = workdir("strict");
    let service = open(&dir);
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[exposure(0.3)])
        .unwrap();
    // 其他工具/普通请求不带手势范围：后续补丁推进编辑代次后旧请求必须作废。
    let plain = request(&service, None).unwrap();
    assert!(plain.identity.gesture.is_none());
    service
        .draft_apply_intent(token, 1, 2, &[exposure(0.6)])
        .unwrap();
    assert!(
        !accepted(&finish(&service, &plain)),
        "非手势请求仍按编辑代次严格校验"
    );
    let _ = std::fs::remove_dir_all(dir);
}
