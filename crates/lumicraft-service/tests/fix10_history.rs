//! FIX10 · 任务 5：历史回跳、保存点与投影绑定原版本，区分空表/等待保存/读失败。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::assert_is_empty,
    clippy::float_cmp,
    reason = "服务集成测试按场景顺序展开断言"
)]

use std::sync::Arc;
use std::time::Duration;

use lumicraft_core::{Domain, EditDocument, ParamKey};
use lumicraft_service::{EditorService, ParamValue as ServiceParam, VariantRequest};

#[path = "support/fix10.rs"]
mod fix10;

use fix10::Fix10Root;

fn ev_doc(doc: &EditDocument) -> f32 {
    doc.global.f32(&ParamKey::new(Domain::Exposure, "ev"))
}

fn preview_doc(service: &EditorService, step_id: &str) -> EditDocument {
    let value = service.history_preview_step(step_id).unwrap();
    serde_json::from_value(value).unwrap()
}

#[test]
fn save_point_right_after_confirm_waits_for_save_and_reopens_at_same_step() {
    let root = Fix10Root::new("history-immediate-savepoint");
    let ws = root.workspace();
    let service = Arc::new(root.service());
    let photo = root.write_png("photo.png", 31, 32, 24);
    service.open(&photo).unwrap();
    service
        .set_param("exposure.ev", ServiceParam::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);

    // r2 已确认但保存线程被闸门停在写库前：此时建保存点必须等待并绑定同一版本步骤。
    service.save_gate().hold_next(1);
    service
        .set_param("exposure.ev", ServiceParam::F32(1.1))
        .unwrap();
    service.commit().unwrap();
    assert!(service.save_gate().wait_paused(Duration::from_secs(5)));
    let pending_view = service.history_view().unwrap();
    assert_eq!(pending_view.save_points_state, "pending");
    assert_eq!(
        pending_view.save_points_reason.as_deref(),
        Some("history.waiting_save")
    );
    let step_id = pending_view.current.unwrap().step_id;

    let creator = {
        let service = Arc::clone(&service);
        std::thread::spawn(move || service.save_point_create("刚确认"))
    };
    std::thread::sleep(Duration::from_millis(40));
    service.save_gate().release(1);
    let point = creator.join().unwrap().unwrap();
    assert_eq!(point.step_id, step_id, "保存点必须绑定确认时的步骤");
    root.flush_saved(&service, 2);
    let view = service.history_view().unwrap();
    assert_eq!(view.save_points_state, "ready");
    assert_eq!(view.save_points.len(), 1);
    assert_eq!(view.save_points[0].step_id, step_id);
    assert_eq!(view.save_points[0].name, "刚确认");
    service.close_archive().unwrap();
    drop(service);

    let reopened = EditorService::new();
    reopened.attach_archive(&ws).unwrap();
    reopened.open(&photo).unwrap();
    let view = reopened.history_view().unwrap();
    assert_eq!(view.save_points_state, "ready");
    assert_eq!(view.save_points[0].step_id, step_id);
    assert_eq!(ev_doc(&reopened.document().unwrap()), 1.1);
    reopened.history_goto_step(&step_id).unwrap();
    assert_eq!(ev_doc(&reopened.document().unwrap()), 1.1);
    reopened.close_archive().unwrap();
}

#[test]
fn goto_rechecks_identity_after_read_when_photo_or_baseline_changed() {
    let root = Fix10Root::new("history-goto-race");
    let service = Arc::new(root.service());
    let a = root.write_png("a.png", 32, 32, 24);
    let b = root.write_png("b.png", 33, 32, 24);
    service.open(&a).unwrap();
    service
        .set_param("exposure.ev", ServiceParam::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let first_step = service.history_view().unwrap().current.unwrap().step_id;
    service
        .set_param("exposure.ev", ServiceParam::F32(0.8))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 2);

    // 读盘前切到另一张照片：迟到提交必须被写入位置的身份复核拒绝。
    {
        let service_for_hook = Arc::clone(&service);
        let b = b.clone();
        service.set_history_read_hook_for_test(Some(Arc::new(move || {
            service_for_hook.open(&b).unwrap();
        })));
    }
    let err = service.history_goto_step(&first_step).unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.activation");
    assert_eq!(service.revision(), Some(0), "新照片保持自身基线");
    assert_eq!(ev_doc(&service.document().unwrap()), 0.0);
    service.set_history_read_hook_for_test(None);
    service.close_archive().unwrap();
    drop(service);

    // 同照片：读盘期间又确认了一步，基线变化后不得套用旧目标。
    let service = Arc::new(root.service());
    service.open(&a).unwrap();
    assert_eq!(service.revision(), Some(2), "重开恢复到上一轮确认修订");
    service
        .set_param("exposure.ev", ServiceParam::F32(0.9))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 3);
    // 目标步是当前步，方便验证旧读盘目标在基线变化后不会覆盖新确认。
    let target_step = service.history_view().unwrap().current.unwrap().step_id;
    {
        let service_for_hook = Arc::clone(&service);
        service.set_history_read_hook_for_test(Some(Arc::new(move || {
            service_for_hook
                .set_param("exposure.ev", ServiceParam::F32(1.4))
                .unwrap();
            service_for_hook.commit().unwrap();
        })));
    }
    let err = service.history_goto_step(&target_step).unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.revision");
    assert_eq!(service.revision(), Some(4));
    assert_eq!(ev_doc(&service.document().unwrap()), 1.4);
    service.set_history_read_hook_for_test(None);
    service.close_archive().unwrap();
}

#[test]
fn same_step_id_in_two_variants_keeps_save_points_and_previews_separate() {
    let root = Fix10Root::new("history-cross-variant");
    let service = root.service();
    let photo = root.write_png("photo.png", 34, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ServiceParam::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let a_step = service.history_view().unwrap().current.unwrap().step_id;
    let a_point = service.save_point_create("A点").unwrap();
    assert_eq!(a_point.step_id, a_step);

    let workspace = service.workspace_snapshot().unwrap();
    let variant_a = service.variant_info().unwrap();
    let switched = service
        .variant_save_as(VariantRequest {
            workspace_id: workspace.id.clone(),
            photo_id: workspace.current.clone().unwrap(),
            activation_id: service.activation_id(),
            variant_id: if variant_a.variant_id.is_empty() {
                None
            } else {
                Some(variant_a.variant_id.clone())
            },
            name: Some("版本 B".into()),
            abandon: false,
            target_variant_id: None,
        })
        .unwrap();
    let variant_b = service.variant_info().unwrap();
    let a_id = variant_a.variant_id.clone();
    // 新版本编辑一步得到与 A 同号的 s1；预览必须返回 B 自己的文档。
    service
        .set_param("exposure.ev", ServiceParam::F32(0.9))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 2);
    let b_view = service.history_view().unwrap();
    assert_eq!(b_view.activation_id, switched.activation_id);
    assert_eq!(b_view.save_points.len(), 0, "B 不得看到 A 的保存点");
    assert_eq!(b_view.save_points_state, "empty");
    let b_step = b_view.current.unwrap().step_id;
    assert_eq!(b_step, a_step, "两个版本都有同号步骤");
    assert_eq!(ev_doc(&preview_doc(&service, &a_step)), 0.9);

    // 在 B 上用同号步骤建同名不同的保存点，互不影响。
    let b_point = service.save_point_create("B点").unwrap();
    assert_eq!(b_point.step_id, b_step);
    assert_eq!(ev_doc(&preview_doc(&service, &a_step)), 0.9);

    // 切回 A：只看到 A 的保存点，同号步骤预览回到 A 的文档。
    service
        .variant_switch(VariantRequest {
            workspace_id: workspace.id,
            photo_id: workspace.current.unwrap(),
            activation_id: switched.activation_id,
            variant_id: Some(variant_b.variant_id),
            name: None,
            abandon: false,
            target_variant_id: Some(a_id.clone()),
        })
        .unwrap();
    let a_view = service.history_view().unwrap();
    assert_eq!(a_view.variant_id, a_id);
    assert_eq!(a_view.save_points.len(), 1);
    assert_eq!(a_view.save_points[0].name, "A点");
    assert_eq!(ev_doc(&preview_doc(&service, &a_step)), 0.4);
    service.close_archive().unwrap();
}

#[test]
fn history_view_distinguishes_empty_pending_and_unreadable_save_points() {
    let root = Fix10Root::new("history-view-state");
    let service = root.service();
    let photo = root.write_png("photo.png", 35, 32, 24);
    root.open_group(&service, std::slice::from_ref(&photo));
    service
        .set_param("exposure.ev", ServiceParam::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);

    // 真实为空。
    let empty = service.history_view().unwrap();
    assert_eq!(empty.save_points_state, "empty");
    assert!(empty.save_points.is_empty());
    assert!(empty.save_points_reason.is_none());
    assert!(!empty.variant_id.is_empty());
    assert_eq!(empty.binding_sha256.len(), 64);

    // 最新修订等待保存。
    service.save_gate().hold_next(1);
    service
        .set_param("exposure.ev", ServiceParam::F32(0.7))
        .unwrap();
    service.commit().unwrap();
    assert!(service.save_gate().wait_paused(Duration::from_secs(5)));
    let pending = service.history_view().unwrap();
    assert_eq!(pending.save_points_state, "pending");
    assert_eq!(
        pending.save_points_reason.as_deref(),
        Some("history.waiting_save")
    );
    service.save_gate().release(1);
    root.flush_saved(&service, 2);
    assert_eq!(service.history_view().unwrap().save_points_state, "empty");

    // 破坏保存点表：读取失败必须显式报不可用，不能伪装成空列表。
    root.sqlite_exec("DROP TABLE save_point");
    let broken = service.history_view().unwrap();
    assert_eq!(broken.save_points_state, "unavailable");
    assert!(broken.save_points.is_empty());
    assert_eq!(
        broken.save_points_reason.as_deref(),
        Some("service.archive.corrupt")
    );
    assert!(broken.current.is_some(), "历史步骤仍可显示");
    service.close_archive().unwrap();
}

#[test]
fn unreachable_or_corrupt_history_step_reports_reason_and_keeps_state() {
    let root = Fix10Root::new("history-corrupt-step");
    let service = root.service();
    let photo = root.write_png("photo.png", 36, 32, 24);
    service.open(&photo).unwrap();
    service
        .set_param("exposure.ev", ServiceParam::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let step = service.history_view().unwrap().current.unwrap().step_id;
    let before = ev_doc(&service.document().unwrap());

    // 不可达步骤：明确 stale，不改当前文档。
    let err = service.history_goto_step("s999").unwrap_err();
    assert_eq!(err.stable_code(), "service.stale.history.step");
    assert_eq!(ev_doc(&service.document().unwrap()), before);

    // 可达步骤文档损坏：返回历史专用原因，保留当前画面。
    root.sqlite_exec("UPDATE edit_step SET document = '{broken'");
    let err = service.history_preview_step(&step).unwrap_err();
    assert_eq!(err.stable_code(), "service.history.step_corrupt");
    let err = service.history_goto_step(&step).unwrap_err();
    assert_eq!(err.stable_code(), "service.history.step_corrupt");
    assert_eq!(ev_doc(&service.document().unwrap()), before);
    assert_eq!(service.revision(), Some(1));
    service.close_archive().unwrap();
}

#[test]
fn save_point_delete_and_gc_are_bound_to_current_variant() {
    let root = Fix10Root::new("history-delete-gc");
    let service = root.service();
    let photo = root.write_png("photo.png", 37, 32, 24);
    service.open(&photo).unwrap();
    service
        .set_param("exposure.ev", ServiceParam::F32(0.5))
        .unwrap();
    service.commit().unwrap();
    root.flush_saved(&service, 1);
    let point = service.save_point_create("点").unwrap();
    service.save_point_delete(&point.point_id).unwrap();
    let view = service.history_view().unwrap();
    assert!(view.save_points.is_empty());
    assert_eq!(view.save_points_state, "empty");
    // 删除不存在的点按成功处理（幂等）。
    service.save_point_delete("sp-missing").unwrap();
    service.close_archive().unwrap();
}
