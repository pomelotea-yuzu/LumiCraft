//! V4-17/14 · 统一手势结算与后台资源预算：人像滑杆/部位参数/形变笔迹的末值、一次确认与补清重试。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{BrushStroke, GradientEnd, RenderTarget};
use lumicraft_service::budget::{BudgetConfig, BudgetKind};
use lumicraft_service::faults::FaultInjector;
use lumicraft_service::mask_overlay::MaskOverlayViewSpec;
use lumicraft_service::shaping_support::ShapingPartAdjust;
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, PreviewTask,
    ServiceError, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);
static REQ_SEQ: AtomicU64 = AtomicU64::new(4000);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-gesture-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png() -> Vec<u8> {
    let image = RgbaImage::from_fn(64, 48, |x, y| {
        image::Rgba([
            40 + ((x * 7 + y * 3) % 180) as u8,
            50 + ((y * 9 + x * 2) % 170) as u8,
            90 + ((x * 5) % 120) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn stroke(x: f32, y: f32, radius: f32, erase: bool) -> BrushStroke {
    BrushStroke {
        erase,
        radius,
        feather: 0.1,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(!service.has_unsaved_edits());
}

/// 单人夹具：本人边界 + 皮肤范围 + 一条人像条目。
fn fixture_service_with(root: &Path, config: BudgetConfig) -> (EditorService, String, String) {
    let source = root.join("sample.png");
    fs::write(&source, fixture_png()).unwrap();
    let service = EditorService::with_config(config, FaultInjector::none());
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let person = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 9.0, false)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 8.0, false)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    (service, person.object_id, entry_id)
}

fn fixture_service(root: &Path) -> (EditorService, String, String) {
    fixture_service_with(root, BudgetConfig::default())
}

fn portrait_patch(service: &EditorService, entry_id: &str, smooth: f32) -> EditPatch {
    let mut segment = service.document().unwrap().portrait.clone().unwrap();
    let entry = segment
        .entries
        .iter_mut()
        .find(|entry| entry.entry_id == entry_id)
        .unwrap();
    entry.texture.smooth = smooth;
    EditPatch::Portrait(Some(segment))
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

fn task_of(decision: PreviewDecision) -> PreviewTask {
    match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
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

fn view_spec(activation: u64, revision: u64) -> MaskOverlayViewSpec {
    MaskOverlayViewSpec {
        view_key: "frame-v417-gesture".to_string(),
        activation,
        revision,
        grid_width: 64,
        grid_height: 48,
        origin_x: 0,
        origin_y: 0,
        crop_view: false,
        max_side: Some(64),
        mode: Some("gray".to_string()),
        mask_id: None,
        component_id: None,
    }
}

#[test]
fn portrait_intent_gesture_merges_reverse_settles_once_and_continues() {
    let root = dir("portrait-intent");
    let (service, _person, entry_id) = fixture_service(&root);
    settle_saves(&service);
    let base_rev = service.revision().unwrap();
    let base_undo = service.undo_depth();

    // 连续反向：中间补丁只留在草稿，末值进一次提交。
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[portrait_patch(&service, &entry_id, 0.8)])
        .unwrap();
    service
        .draft_apply_intent(token, 1, 2, &[portrait_patch(&service, &entry_id, 0.4)])
        .unwrap();
    service
        .draft_apply_intent(token, 1, 3, &[portrait_patch(&service, &entry_id, 0.2)])
        .unwrap();
    assert_eq!(service.revision(), Some(base_rev), "拖动中不推进修订");
    let settled = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(settled.status, "confirmed");
    assert_eq!(settled.revision, Some(base_rev + 1));
    assert_eq!(service.undo_depth(), base_undo + 1, "只记一步历史");
    assert_eq!(
        service.document().unwrap().portrait.unwrap().entries[0]
            .texture
            .smooth,
        0.2
    );

    // 回执丢失后按原身份重试/查询：复用结算，不重复写历史。
    let retry = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(retry.status, "confirmed");
    assert_eq!(retry.revision, Some(base_rev + 1));
    assert_eq!(service.undo_depth(), base_undo + 1);
    let queried = service.intent_settlement(Some(token), 1, None);
    assert_eq!(queried.status, "confirmed");
    assert!(queried.published);

    // 取消未确认草稿：不写历史，迟到确认按取消结算。
    let cancel_token = service.begin_gesture_intent(2).unwrap();
    service
        .draft_apply_intent(
            cancel_token,
            2,
            1,
            &[portrait_patch(&service, &entry_id, 0.9)],
        )
        .unwrap();
    service.draft_cancel_intent(2).unwrap();
    let late = service.draft_commit_intent(cancel_token, 2).unwrap();
    assert_eq!(late.status, "cancelled");
    assert_eq!(service.undo_depth(), base_undo + 1);
    assert_eq!(
        service.document().unwrap().portrait.unwrap().entries[0]
            .texture
            .smooth,
        0.2
    );

    // 取消后继续：新手势基于当前确认修订一次写入。
    let next_token = service.begin_gesture_intent(3).unwrap();
    service
        .draft_apply_intent(
            next_token,
            3,
            1,
            &[portrait_patch(&service, &entry_id, 0.55)],
        )
        .unwrap();
    let next = service.draft_commit_intent(next_token, 3).unwrap();
    assert_eq!(next.status, "confirmed");
    assert_eq!(next.revision, Some(base_rev + 2));
    assert_eq!(service.undo_depth(), base_undo + 2);
    assert_eq!(
        service.document().unwrap().portrait.unwrap().entries[0]
            .texture
            .smooth,
        0.55
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn portrait_gesture_preview_invalidates_and_low_budget_retries() {
    let root = dir("portrait-budget");
    let (service, _person, entry_id) = fixture_service_with(
        &root,
        BudgetConfig {
            // 满幅 64×48×4=12,288 装不下，小适窗 32×24×4=3,072 装得下。
            max_frame_bytes: 4_000,
            ..BudgetConfig::default()
        },
    );
    settle_saves(&service);
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[portrait_patch(&service, &entry_id, 0.45)])
        .unwrap();
    assert_eq!(
        service.draft_commit_intent(token, 1).unwrap().status,
        "confirmed"
    );
    let confirmed = service.document().unwrap();
    let revision = service.revision().unwrap();

    // 低预算：大适窗帧被拒，确认编辑保留、预算无泄漏。
    let seq = REQ_SEQ.fetch_add(1, Ordering::SeqCst);
    let task = task_of(
        service
            .request_preview_observed(
                seq,
                viewport(),
                RenderTarget::Fit {
                    width: 64,
                    height: 48,
                },
                Observation::After,
            )
            .unwrap(),
    );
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
    assert_eq!(service.revision(), Some(revision));
    assert_eq!(
        service.document().unwrap().content_key(),
        confirmed.content_key(),
        "确认值未被预算失败改动"
    );
    assert_eq!(service.budget_snapshot().preview_frame, 0, "拒绝不留占用");

    // 预算释放/缩小取景后可重试补清，无需重做编辑。
    let seq = REQ_SEQ.fetch_add(1, Ordering::SeqCst);
    let retry = task_of(
        service
            .request_preview_observed(
                seq,
                viewport(),
                RenderTarget::Fit {
                    width: 32,
                    height: 24,
                },
                Observation::After,
            )
            .unwrap(),
    );
    let frame = service.execute_preview(&retry).expect("较小帧应可执行");
    let completion = service.complete_preview(retry.token, Ok(frame));
    assert!(accepted(&completion.events), "补清帧被接纳");
    drop(completion);
    assert_eq!(service.revision(), Some(revision));
    assert_eq!(service.budget_snapshot().preview_frame, 0);

    // 预览失效：取消后旧手势候选帧作废；新意图候选正常接纳。
    let cancelled_token = service.begin_gesture_intent(2).unwrap();
    service
        .draft_apply_intent(
            cancelled_token,
            2,
            1,
            &[portrait_patch(&service, &entry_id, 0.6)],
        )
        .unwrap();
    let seq = REQ_SEQ.fetch_add(1, Ordering::SeqCst);
    let stale = task_of(
        service
            .request_preview_observed_scoped(
                seq,
                viewport(),
                RenderTarget::Fit {
                    width: 32,
                    height: 24,
                },
                Observation::After,
                Some(2),
            )
            .unwrap(),
    );
    service.draft_cancel_intent(2).unwrap();
    assert!(
        !accepted(&finish(&service, &stale)),
        "取消后旧手势候选不得画入"
    );
    let live_token = service.begin_gesture_intent(3).unwrap();
    service
        .draft_apply_intent(
            live_token,
            3,
            1,
            &[portrait_patch(&service, &entry_id, 0.7)],
        )
        .unwrap();
    let seq = REQ_SEQ.fetch_add(1, Ordering::SeqCst);
    let live = task_of(
        service
            .request_preview_observed_scoped(
                seq,
                viewport(),
                RenderTarget::Fit {
                    width: 32,
                    height: 24,
                },
                Observation::After,
                Some(3),
            )
            .unwrap(),
    );
    assert!(accepted(&finish(&service, &live)), "当前手势候选正常接纳");
    assert_eq!(
        service.draft_commit_intent(live_token, 3).unwrap().status,
        "confirmed"
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn shaping_adjust_preview_validates_and_unified_gesture_commits_once() {
    let root = dir("shape-preview");
    let (service, person, entry_id) = fixture_service(&root);
    settle_saves(&service);
    let wire = service
        .calibrate_shaping_part(
            &lumicraft_service::shaping_support::ShapingCalibrateRequest {
                entry_id: entry_id.clone(),
                person_object_id: person.clone(),
                part_id: "shoulder_left".to_string(),
                start: [15.5, 24.5],
                end: [25.5, 24.5],
                boundary: None,
                inner: None,
                outer: Some(12.0),
            },
        )
        .unwrap();
    assert!(wire.ok, "标定应成功: {wire:?}");
    let shape_entry = wire.entry_id;
    settle_saves(&service);
    let base_rev = service.revision().unwrap();
    let base_undo = service.undo_depth();

    // 预检不写文档，只返回候选整段。
    let preview = service
        .preview_shaping_adjust(
            &shape_entry,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.4),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(preview.action.ok, "合法参数预检应通过");
    let segment = preview.segment.expect("通过时应附候选整段");
    assert_eq!(service.revision(), Some(base_rev), "预检不写文档");
    assert_eq!(service.undo_depth(), base_undo);

    // 预检结果走统一手势：一次确认、一步历史。
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[EditPatch::Refine(Some(segment))])
        .unwrap();
    let settled = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(settled.status, "confirmed");
    assert_eq!(settled.revision, Some(base_rev + 1));
    assert_eq!(service.undo_depth(), base_undo + 1);
    let part = &service.document().unwrap().refine.unwrap().shaping.entries[0].parts[0];
    assert!((part.params.amount - 0.4).abs() < 1e-6);
    let retry = service.draft_commit_intent(token, 1).unwrap();
    assert_eq!(retry.status, "confirmed");
    assert_eq!(service.undo_depth(), base_undo + 1, "重复结束不新增历史");

    // 折叠风险与过渡不足：预检拒绝、给上限/原因，不写文档。
    let fold = service
        .preview_shaping_adjust(
            &shape_entry,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(1.0),
                inner: Some(2.5),
                outer: Some(3.2),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(!fold.action.ok);
    assert_eq!(fold.action.reason, "fold_risk");
    assert!(fold.action.limit.is_some());
    assert!(fold.segment.is_none());
    assert_eq!(service.revision(), Some(base_rev + 1));
    assert_eq!(service.undo_depth(), base_undo + 1);

    let transition = service
        .preview_shaping_adjust(
            &shape_entry,
            "shoulder_left",
            &ShapingPartAdjust {
                inner: Some(4.9),
                outer: Some(5.0),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(!transition.action.ok);
    assert_eq!(transition.action.reason, "transition_insufficient");
    assert!(transition.segment.is_none());
    assert_eq!(service.revision(), Some(base_rev + 1));

    // 继续操作：新合法值预检通过并可再次一步确认。
    let ok = service
        .preview_shaping_adjust(
            &shape_entry,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.25),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(ok.action.ok);
    let token2 = service.begin_gesture_intent(2).unwrap();
    service
        .draft_apply_intent(
            token2,
            2,
            1,
            &[EditPatch::Refine(Some(ok.segment.unwrap()))],
        )
        .unwrap();
    assert_eq!(
        service.draft_commit_intent(token2, 2).unwrap().status,
        "confirmed"
    );
    assert_eq!(service.undo_depth(), base_undo + 2);
    let part = &service.document().unwrap().refine.unwrap().shaping.entries[0].parts[0];
    assert!((part.params.amount - 0.25).abs() < 1e-6);
    let _ = fs::remove_dir_all(root);
}

#[test]
fn budget_squeeze_keeps_edits_releases_and_retries_for_portrait_and_shaping() {
    let root = dir("budget-squeeze");
    let config = BudgetConfig {
        max_external_bytes: 200_000,
        ..BudgetConfig::default()
    };
    let (service, person, entry_id) = fixture_service_with(&root, config);
    settle_saves(&service);
    let activation = service.activation_id();

    // 形变标定需要生成支撑覆盖（External 预算）：挤占时失败且不写文档、不泄漏租约。
    let revision_before = service.revision().unwrap();
    let hold = service
        .budget()
        .try_acquire(BudgetKind::External, 199_000)
        .unwrap();
    let error = service
        .calibrate_shaping_part(
            &lumicraft_service::shaping_support::ShapingCalibrateRequest {
                entry_id: entry_id.clone(),
                person_object_id: person.clone(),
                part_id: "jaw".to_string(),
                start: [15.5, 24.5],
                end: [25.5, 24.5],
                boundary: None,
                inner: None,
                outer: Some(12.0),
            },
        )
        .unwrap_err();
    assert!(
        matches!(error, ServiceError::Budget("external")),
        "支撑覆盖应受预算挤占: {error:?}"
    );
    assert_eq!(service.revision(), Some(revision_before));
    assert!(service.document().unwrap().refine.is_none());
    assert_eq!(
        service.budget_snapshot().external,
        199_000,
        "失败路径不留额外占用"
    );
    drop(hold);
    let wire = service
        .calibrate_shaping_part(
            &lumicraft_service::shaping_support::ShapingCalibrateRequest {
                entry_id: entry_id.clone(),
                person_object_id: person.clone(),
                part_id: "jaw".to_string(),
                start: [15.5, 24.5],
                end: [25.5, 24.5],
                boundary: None,
                inner: None,
                outer: Some(12.0),
            },
        )
        .expect("预算释放后重试应成功");
    assert!(wire.ok);
    assert_eq!(service.budget_snapshot().external, 0, "成功后租约已归还");
    let shape_entry = wire.entry_id;
    settle_saves(&service);
    let revision_after_calibrate = service.revision().unwrap();

    // 部位支撑/保护补画同样先租后算：挤占失败保留旧编辑，释放后重试成功。
    let hold = service
        .budget()
        .try_acquire(BudgetKind::External, 199_000)
        .unwrap();
    let error = service
        .paint_shaping_range(
            &shape_entry,
            "jaw",
            "protect",
            &[stroke(20.0, 24.0, 4.0, false)],
        )
        .unwrap_err();
    assert!(matches!(error, ServiceError::Budget("external")));
    assert_eq!(service.revision(), Some(revision_after_calibrate));
    assert_eq!(service.budget_snapshot().external, 199_000);
    drop(hold);
    let cover = service
        .paint_shaping_range(
            &shape_entry,
            "jaw",
            "protect",
            &[stroke(20.0, 24.0, 4.0, false)],
        )
        .expect("预算释放后补画应成功");
    service
        .bind_shaping_range(&shape_entry, "jaw", &cover.object_id, "protect")
        .unwrap();
    assert_eq!(service.budget_snapshot().external, 0);
    settle_saves(&service);
    let revision = service.revision().unwrap();

    // 覆盖视图预算挤占：保留旧修订，释放后可补清重试。
    let spec = view_spec(activation, revision);
    let hold = service
        .budget()
        .try_acquire(BudgetKind::External, 199_000)
        .unwrap();
    let error = service
        .shaping_overlay_view(&shape_entry, "jaw", "action", &spec)
        .unwrap_err();
    assert!(matches!(error, ServiceError::Budget("external")));
    let error = service
        .portrait_overlay_view(&entry_id, "skin", &spec)
        .unwrap_err();
    assert!(matches!(error, ServiceError::Budget("external")));
    assert_eq!(service.revision(), Some(revision));
    assert_eq!(service.budget_snapshot().external, 199_000);
    drop(hold);
    let shape_view = service
        .shaping_overlay_view(&shape_entry, "jaw", "action", &spec)
        .expect("释放后形变覆盖视图应可重试");
    assert_eq!((shape_view.width, shape_view.height), (64, 48));
    let portrait_view = service
        .portrait_overlay_view(&entry_id, "skin", &spec)
        .expect("释放后人像覆盖视图应可重试");
    assert_eq!((portrait_view.width, portrait_view.height), (64, 48));
    assert_eq!(service.budget_snapshot().external, 0);
    assert_eq!(service.revision(), Some(revision), "覆盖视图不写文档");
    let _ = fs::remove_dir_all(root);
}
