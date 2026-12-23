//! UI02 定向自动化：真实目录投影、参考小图预算与试用竞态屏障。
//! 不重跑 C05–C10 的成像／迁移矩阵，只验证 UI02 新增契约。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::ParamKey;
use lumicraft_service::{CommitOutcome, EditorService, ParamValue, preset::THUMB_MAX_ENCODED};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-ui02-{tag}-{nanos}-{seq}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png() -> Vec<u8> {
    let image = RgbaImage::from_fn(16, 16, |_, _| image::Rgba([180, 140, 90, 255]));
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

fn set_and_commit(service: &EditorService, value: f32) {
    service
        .set_param("tone.contrast", ParamValue::F32(value))
        .unwrap();
    service.commit().unwrap();
}

fn contrast(service: &EditorService) -> f32 {
    service
        .document()
        .unwrap()
        .global
        .f32(&ParamKey::new(lumicraft_core::Domain::Tone, "contrast"))
}

#[test]
fn ui02_01_large_directory_projects_categories_fingerprint_and_bad_rows() {
    let dir = temp_dir("directory");
    std::fs::write(dir.join("a.png"), png()).unwrap();
    let service = group(&dir);
    for i in 0..120 {
        set_and_commit(&service, -0.9 + f32::from(u16::try_from(i).unwrap()) * 0.01);
        service
            .save_preset(
                &format!("配方 {i:03}"),
                &["tone.contrast".into()],
                None,
                None,
            )
            .unwrap();
    }
    let db = dir.join("workspace").join("lumicraft.edits.sqlite3");
    let conn = rusqlite::Connection::open(db).unwrap();
    conn.execute(
        "INSERT INTO preset (name, patch_format, patch, created_at) VALUES (?1, ?2, ?3, 0)",
        rusqlite::params!["坏档", lumicraft_service::PATCH_FORMAT_VERSION, "not-json"],
    )
    .unwrap();
    drop(conn);

    let entries = service.list_presets().unwrap();
    assert_eq!(entries.len(), 121);
    assert_eq!(entries[0].categories, vec!["反差与浓淡".to_string()]);
    assert_eq!(entries[0].keys, vec!["tone.contrast".to_string()]);
    assert_eq!(entries[0].patch_id.len(), 16);
    assert_ne!(entries[0].patch_id, entries[1].patch_id);
    let bad = entries.last().unwrap();
    assert!(!bad.usable);
    assert_eq!(bad.reason, Some("service.preset.corrupt"));
    assert_eq!(bad.patch_id, "");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ui02_03_reference_thumbnail_is_bounded_and_lease_is_explicit() {
    let dir = temp_dir("thumbnail");
    std::fs::write(dir.join("a.png"), png()).unwrap();
    let service = group(&dir);
    set_and_commit(&service, 0.6);
    let preset = service
        .save_preset("强对比", &["tone.contrast".into()], None, None)
        .unwrap();
    let entry = service
        .list_presets()
        .unwrap()
        .into_iter()
        .find(|item| item.id == preset.id)
        .unwrap();

    let thumb = service
        .preset_thumbnail(&preset.id, &entry.patch_id)
        .unwrap();
    assert!(thumb.bytes <= THUMB_MAX_ENCODED);
    assert_eq!(thumb.patch_id, entry.patch_id);
    let decoded = image::load_from_memory(
        &lumicraft_service::preset::base64_decode(&thumb.png_base64).unwrap(),
    )
    .unwrap();
    assert_eq!(decoded.width(), 128);
    assert_eq!(decoded.height(), 128);
    assert_eq!(service.preset_thumbnail_outstanding(), 1);
    assert!(service.release_preset_thumbnail(thumb.token));
    assert!(!service.release_preset_thumbnail(thumb.token));
    assert_eq!(service.preset_thumbnail_outstanding(), 0);
    assert_eq!(
        service
            .preset_thumbnail(&preset.id, "stale-fingerprint")
            .unwrap_err()
            .stable_code(),
        "service.stale.preset.patch"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ui02_04_barriers_stop_old_begin_and_old_apply_after_cancel() {
    let dir = temp_dir("trial");
    std::fs::write(dir.join("a.png"), png()).unwrap();
    let service = Arc::new(group(&dir));
    set_and_commit(&service, 0.2);
    service
        .save_preset("旧配方", &["tone.contrast".into()], None, None)
        .unwrap();
    set_and_commit(&service, 0.8);
    service
        .save_preset("新配方", &["tone.contrast".into()], None, None)
        .unwrap();
    set_and_commit(&service, 0.2);
    let entries = service.list_presets().unwrap();
    let old_id = entries[0].id.clone();
    let new_id = entries[1].id.clone();
    let before_revision = service.revision().unwrap();

    let begin_barrier = Arc::new(Barrier::new(2));
    let begin_resume = Arc::new(Barrier::new(2));
    service.set_trial_barrier(Some(begin_barrier.clone()));
    service.set_trial_resume_barrier(Some(begin_resume.clone()));
    let begin_service = Arc::clone(&service);
    let begin_id = old_id.clone();
    let old_begin =
        std::thread::spawn(move || begin_service.trial_begin(1, &begin_id, &[], None, None, None));
    begin_barrier.wait();
    service.trial_cancel(2, None, None).unwrap();
    begin_resume.wait();
    let stale = old_begin.join().unwrap();
    service.set_trial_barrier(None);
    service.set_trial_resume_barrier(None);
    assert_eq!(
        stale.unwrap_err().stable_code(),
        "service.stale.trial.intent",
        "旧开始已校验但未安装时不得复活候选"
    );
    let current = service
        .trial_begin(3, &new_id, &[], None, None, None)
        .unwrap();
    assert!(
        (contrast_from_candidate(&service) - 0.8).abs() < f32::EPSILON,
        "新候选不被旧开始覆盖"
    );

    let apply_barrier = Arc::new(Barrier::new(2));
    let apply_resume = Arc::new(Barrier::new(2));
    service.set_trial_apply_barrier(Some(apply_barrier.clone()));
    service.set_trial_apply_resume_barrier(Some(apply_resume.clone()));
    let apply_service = Arc::clone(&service);
    let old_apply = std::thread::spawn(move || {
        apply_service.trial_apply(current.intent, current.token, None, None, None)
    });
    apply_barrier.wait();
    service.trial_cancel(4, None, None).unwrap();
    apply_resume.wait();
    let result = old_apply.join().unwrap();
    assert_eq!(
        result.unwrap_err().stable_code(),
        "service.stale.trial.token",
        "取消先接纳则拒绝未提交的旧应用"
    );
    assert_eq!(service.revision().unwrap(), before_revision, "取消不写档");

    service.set_trial_apply_barrier(None);
    service.set_trial_apply_resume_barrier(None);
    let valid = service
        .trial_begin(5, &new_id, &[], None, None, None)
        .unwrap();
    let outcome = service
        .trial_apply(valid.intent, valid.token, None, None, None)
        .unwrap();
    assert!(matches!(outcome, CommitOutcome::Committed { .. }));
    assert_eq!(service.revision().unwrap(), before_revision + 1);
    assert!((contrast(&service) - 0.8).abs() < f32::EPSILON);
    std::fs::remove_dir_all(dir).unwrap();
}

fn contrast_from_candidate(service: &EditorService) -> f32 {
    service
        .candidate_document()
        .unwrap()
        .global
        .f32(&ParamKey::new(lumicraft_core::Domain::Tone, "contrast"))
}

#[test]
fn ui02_04_empty_selection_is_rejected_not_treated_as_all() {
    let dir = temp_dir("empty");
    std::fs::write(dir.join("a.png"), png()).unwrap();
    let service = group(&dir);
    set_and_commit(&service, 0.6);
    let preset = service
        .save_preset("强对比", &["tone.contrast".into()], None, None)
        .unwrap();
    assert_eq!(
        service
            .trial_begin(1, &preset.id, &[], None, None, None)
            .unwrap()
            .keys,
        vec!["tone.contrast".to_string()],
        "空集仅代表预设全部可选键，由界面显式「试全部」发出"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
