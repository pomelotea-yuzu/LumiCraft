//! C10 定向自动化：按项补丁、组图同步、本机预设与试用分离。
//! 只跑 C10 新增语义；C04/C05/C07/C09 的成像与写入矩阵沿用各自既有证据。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::ParamKey;
use lumicraft_service::{CommitOutcome, EditorService, ParamValue, ServiceError, SyncRequest};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-c10-{tag}-{nanos}-{seq}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let image = RgbaImage::from_fn(8, 8, |_, _| image::Rgba([r, g, b, 255]));
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut out, ImageFormat::Png)
        .unwrap();
    out.into_inner()
}

fn group(dir: &Path) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service.open_group(&[dir.to_path_buf()]).unwrap();
    service
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn set_and_commit(service: &EditorService, key: &str, value: f32) {
    service.set_param(key, ParamValue::F32(value)).unwrap();
    service.commit().unwrap();
}

fn value_of(service: &EditorService, key: &str) -> f32 {
    let spec = lumicraft_core::spec_for_str(key).unwrap();
    service.document().unwrap().global.f32(&spec.key)
}

fn has_key(service: &EditorService, key: &str) -> bool {
    service.document().unwrap().global.contains(&ParamKey::new(
        match key.split('.').next().unwrap() {
            "exposure" => lumicraft_core::Domain::Exposure,
            "color" => lumicraft_core::Domain::Color,
            "tone" => lumicraft_core::Domain::Tone,
            _ => lumicraft_core::Domain::Detail,
        },
        key.split('.').nth(1).unwrap(),
    ))
}

fn sync_request(service: &EditorService, targets: Vec<String>, keys: &[&str]) -> SyncRequest {
    let group = service.workspace_snapshot().unwrap();
    SyncRequest {
        workspace_id: group.id.clone(),
        source_photo_id: group.current.clone().unwrap(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: targets,
        keys: keys.iter().map(|key| (*key).to_string()).collect(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: None,
        target_variants: Vec::new(),
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

#[test]
fn c10_01_selected_default_resets_and_unselected_stays() {
    let dir = temp_dir("patch");
    std::fs::write(dir.join("a.png"), png(20, 30, 40)).unwrap();
    let service = group(&dir);
    set_and_commit(&service, "tone.contrast", 0.4);
    set_and_commit(&service, "color.vibrance", 0.0);

    let patch = service
        .capture_confirmed_patch(
            &["tone.contrast".into(), "color.vibrance".into()],
            Some(service.activation_id()),
            Some(service.edit_context().unwrap()),
        )
        .unwrap();
    assert_eq!(patch.entries.len(), 2);
    assert_eq!(
        patch.entries["tone.contrast"],
        lumicraft_service::PatchValue::Set(ParamValue::F32(0.4))
    );
    // 勾选但源为默认：必须编码成复位，而不是缺席。
    assert_eq!(
        patch.entries["color.vibrance"],
        lumicraft_service::PatchValue::UseDefault
    );

    let empty = service
        .capture_confirmed_patch(&[], None, None)
        .unwrap_err();
    assert_eq!(empty.stable_code(), "service.patch.empty");
    let outside = service
        .capture_confirmed_patch(&["detail.sharpen".into()], None, None)
        .unwrap_err();
    assert_eq!(outside.stable_code(), "service.patch.unknown_key");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn c10_02_sync_to_selected_then_independent_continuation() {
    let dir = temp_dir("sync");
    for (name, color) in [("a.png", 20), ("b.png", 60), ("c.png", 100), ("d.png", 140)] {
        std::fs::write(dir.join(name), png(color, 30, 40)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    let c = photo_id(&service, 2);
    let d = photo_id(&service, 3);

    set_and_commit(&service, "tone.contrast", 0.4);
    let a_revision = service.revision().unwrap();
    service.activate_photo(&b).unwrap();
    set_and_commit(&service, "exposure.ev", 0.3);
    set_and_commit(&service, "color.vibrance", 0.3);
    service.activate_photo(&c).unwrap();
    set_and_commit(&service, "exposure.ev", -0.2);
    service.activate_photo(&a).unwrap();

    // 也勾选源 A，未勾选 D；服务按组内顺序排除源并去重。
    let mut req = sync_request(
        &service,
        vec![a.clone(), c.clone(), b.clone(), b.clone()],
        &["tone.contrast", "color.vibrance"],
    );
    req.row_actions = vec![lumicraft_service::sync::SyncRowChoice {
        photo_id: b.clone(),
        variant_id: None,
        action: lumicraft_service::sync::SyncRowConflictAction::Replace,
    }];
    let job = service.sync_begin(req).unwrap();
    assert_eq!(job.targets.len(), 2);
    assert_eq!(job.targets[0].photo_id, b);
    assert_eq!(job.targets[1].photo_id, c);

    // 占用中的目标不得以旧档激活，也不标坏。
    let busy = service.activate_photo(&b).unwrap_err();
    assert_eq!(busy.stable_code(), "service.busy.sync.target");
    let batch = service.sync_drive(job.id).unwrap();
    assert!(batch.done);
    assert_eq!(batch.items.len(), 2);
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, lumicraft_service::SyncOutcome::Saved { .. })),
        "{:?}",
        batch.items
    );
    assert!(!service.sync_busy());

    service.activate_photo(&a).unwrap();
    assert_eq!(
        service.revision().unwrap(),
        a_revision,
        "来源不因同步新增修订"
    );
    service.activate_photo(&d).unwrap();
    assert_eq!(service.revision().unwrap(), 0, "未勾选照片不变");
    service.activate_photo(&c).unwrap();
    assert!((value_of(&service, "tone.contrast") - 0.4).abs() < f32::EPSILON);
    assert!((value_of(&service, "exposure.ev") + 0.2).abs() < f32::EPSILON);
    service.activate_photo(&b).unwrap();
    assert!((value_of(&service, "tone.contrast") - 0.4).abs() < f32::EPSILON);
    assert!(!has_key(&service, "color.vibrance"), "勾选复位覆盖目标旧值");
    assert!(
        (value_of(&service, "exposure.ev") - 0.3).abs() < f32::EPSILON,
        "未选项保留"
    );
    let b_revision = service.revision().unwrap();
    set_and_commit(&service, "color.saturation", 0.2);
    assert_eq!(
        service.revision().unwrap(),
        b_revision + 1,
        "各自的续编不传播"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn c10_03_stop_source_change_and_occupied_target_are_not_reported_as_saved() {
    let dir = temp_dir("failure");
    for (name, color) in [("a.png", 20), ("b.png", 60), ("c.png", 100)] {
        std::fs::write(dir.join(name), png(color, 30, 40)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    let c = photo_id(&service, 2);
    // 先给 B 建一份旧档，稍后替换原片才能走 SourceChanged 分支。
    service.activate_photo(&b).unwrap();
    set_and_commit(&service, "tone.contrast", 0.1);
    service.activate_photo(&a).unwrap();
    set_and_commit(&service, "tone.contrast", 0.5);

    // 停止剩余：已提交的不回滚，未执行的明确报未执行。
    let job = service
        .sync_begin(sync_request(
            &service,
            vec![b.clone(), c.clone()],
            &["tone.contrast"],
        ))
        .unwrap();
    service.sync_stop(job.id).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert_eq!(
        batch.items[0].outcome,
        lumicraft_service::SyncOutcome::NotRun
    );
    assert_eq!(
        batch.items[1].outcome,
        lumicraft_service::SyncOutcome::NotRun
    );
    assert!(batch.stopped);

    // 原片替换：提交前源复核拒绝，不写新档也不改当前保存状态。
    std::fs::write(dir.join("b.png"), png(61, 30, 40)).unwrap();
    let job = service
        .sync_begin(sync_request(&service, vec![b.clone()], &["tone.contrast"]))
        .unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        batch.items[0].outcome,
        lumicraft_service::SyncOutcome::Skipped { .. }
    ));
    assert_eq!(
        service.save_state(),
        lumicraft_service::SaveState::Saved {
            revision: service.revision().unwrap()
        }
    );

    // 接纳后未落定前不得换组或正常退出。
    let job = service
        .sync_begin(sync_request(&service, vec![c.clone()], &["tone.contrast"]))
        .unwrap();
    assert_eq!(
        service
            .open_group(std::slice::from_ref(&dir))
            .unwrap_err()
            .stable_code(),
        "service.busy.sync.batch"
    );
    assert!(matches!(
        service.request_leave(),
        lumicraft_service::LeaveStatus::Waiting { .. }
    ));
    let batch = service.sync_drive(job.id).unwrap();
    assert!(
        matches!(
            batch.items[0].outcome,
            lumicraft_service::SyncOutcome::Saved { .. }
        ),
        "{:?}",
        batch.items
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn c10_04_preset_survives_restart_and_other_folder() {
    let dir = temp_dir("preset");
    std::fs::write(dir.join("a.png"), png(20, 30, 40)).unwrap();
    let service = group(&dir);
    set_and_commit(&service, "tone.contrast", 0.6);
    let saved = service
        .save_preset("晴天", &["tone.contrast".into()], None, None)
        .unwrap();
    assert_eq!(service.revision().unwrap(), 1, "保存预设不写照片修订");
    assert!(service.list_presets().unwrap()[0].usable);
    service.close_archive().unwrap();
    drop(service);

    // 彻底重开，且换到另一个文件夹的照片上取用。
    let reopened = group(&dir);
    let entries = reopened.list_presets().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].name, "晴天");
    let other = temp_dir("other-folder");
    std::fs::write(other.join("z.png"), png(200, 210, 220)).unwrap();
    reopened.open_group(std::slice::from_ref(&other)).unwrap();
    let record = reopened.load_preset(&saved.id).unwrap();
    assert_eq!(record.patch.entries.len(), 1);
    let ack = reopened
        .trial_begin(1, &saved.id, &[], None, None, None)
        .unwrap();
    assert!(
        (reopened
            .candidate_document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Tone, "contrast"))
            - 0.6)
            .abs()
            < f32::EPSILON
    );
    reopened
        .trial_apply(ack.intent, ack.token, None, None, None)
        .unwrap();
    assert!((value_of(&reopened, "tone.contrast") - 0.6).abs() < f32::EPSILON);
    assert_eq!(reopened.revision().unwrap(), 1, "预设应用只影响当前图一次");
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(other).unwrap();
}

#[test]
fn c10_05_trial_is_cancelable_and_late_commands_cannot_revive_or_clear() {
    let dir = temp_dir("trial");
    std::fs::write(dir.join("a.png"), png(20, 30, 40)).unwrap();
    std::fs::write(dir.join("b.png"), png(60, 30, 40)).unwrap();
    let service = group(&dir);
    set_and_commit(&service, "tone.contrast", 0.6);
    service
        .save_preset("强对比", &["tone.contrast".into()], None, None)
        .unwrap();
    set_and_commit(&service, "tone.contrast", 0.2);
    let id = service.list_presets().unwrap()[0].id.clone();
    let before_revision = service.revision().unwrap();
    let before_generation = service.render_generation().unwrap();

    let first = service.trial_begin(1, &id, &[], None, None, None).unwrap();
    assert!(service.render_generation().unwrap() > before_generation);
    assert_eq!(
        service.revision().unwrap(),
        before_revision,
        "试用不产生修订"
    );
    assert!(
        (service
            .document()
            .unwrap()
            .global
            .f32(&ParamKey::new(lumicraft_core::Domain::Tone, "contrast"))
            - 0.2)
            .abs()
            < f32::EPSILON,
        "确认态保持原值"
    );

    // 先取消，再放行旧开始：仍是确认态。
    service.trial_cancel(2, None, None).unwrap();
    assert_eq!(
        service
            .trial_begin(1, &id, &[], None, None, None)
            .unwrap_err()
            .stable_code(),
        "service.stale.trial.intent"
    );
    assert_eq!(
        service
            .trial_apply(first.intent, first.token, None, None, None)
            .unwrap_err()
            .stable_code(),
        "service.stale.trial.token"
    );

    // 新候选开始后，迟到的旧取消不得撤掉它。
    let current = service.trial_begin(3, &id, &[], None, None, None).unwrap();
    assert_eq!(
        service
            .trial_cancel(1, None, None)
            .unwrap_err()
            .stable_code(),
        "service.stale.trial.intent"
    );
    // 切图作废试用；旧应用不能提交到另一张图。
    service.activate_photo(&photo_id(&service, 1)).unwrap();
    assert_eq!(
        service
            .trial_apply(current.intent, current.token, None, None, None)
            .unwrap_err()
            .stable_code(),
        "service.stale.trial.token"
    );
    service.activate_photo(&photo_id(&service, 0)).unwrap();

    let applied = service.trial_begin(4, &id, &[], None, None, None).unwrap();
    assert!(matches!(
        service
            .trial_apply(applied.intent, applied.token, None, None, None)
            .unwrap(),
        CommitOutcome::Committed { .. }
    ));
    assert_eq!(service.revision().unwrap(), before_revision + 1);
    assert_eq!(
        service
            .trial_apply(applied.intent, applied.token, None, None, None)
            .unwrap_err()
            .stable_code(),
        "service.stale.trial.token"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn c10_03_invalid_envelopes_are_rejected_before_activation_or_write() {
    let service = EditorService::new();
    let error = service
        .capture_confirmed_patch(&[], None, None)
        .unwrap_err();
    assert_eq!(error.stable_code(), "service.session.none");
    let error: ServiceError = lumicraft_service::PatchError::UnsupportedVersion(9).into();
    assert_eq!(error.stable_code(), "service.patch.unsupported_version");
}

#[test]
fn sync_project_combo_keys_take_values_from_each_confirmed_source() {
    let dir = temp_dir("sync-combo");
    for (name, shade) in [("a.png", 20), ("b.png", 60), ("c.png", 100)] {
        std::fs::write(dir.join(name), png(shade, 30, 40)).unwrap();
    }
    let service = group(&dir);
    let b = photo_id(&service, 1);
    let c = photo_id(&service, 2);

    // 同一组项目键先由来源 A 的值同步，再由参数不同的来源 C 同步。
    set_and_commit(&service, "exposure.ev", 0.5);
    let job = service
        .sync_begin(sync_request(&service, vec![b.clone()], &["exposure.ev"]))
        .unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        batch.items[0].outcome,
        lumicraft_service::SyncOutcome::Saved { .. }
    ));
    service.activate_photo(&b).unwrap();
    assert!((value_of(&service, "exposure.ev") - 0.5).abs() < f32::EPSILON);

    service.activate_photo(&c).unwrap();
    set_and_commit(&service, "exposure.ev", -0.75);
    let mut req = sync_request(&service, vec![b.clone()], &["exposure.ev"]);
    req.row_actions = vec![lumicraft_service::sync::SyncRowChoice {
        photo_id: b.clone(),
        variant_id: None,
        action: lumicraft_service::sync::SyncRowConflictAction::Replace,
    }];
    let job = service.sync_begin(req).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        batch.items[0].outcome,
        lumicraft_service::SyncOutcome::Saved { .. }
    ));
    service.activate_photo(&b).unwrap();
    assert!(
        (value_of(&service, "exposure.ev") + 0.75).abs() < f32::EPSILON,
        "同一组合键取本次确认来源的值"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
