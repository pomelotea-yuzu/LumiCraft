//! V3-10 定向：批量同步的整批撤销。
//! 只验证新增的撤销语义；按项合并与条件写矩阵沿用 c10/c13/c20 的既有证据。

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncSourceConfirmation, SyncTargetChoice, SyncTargetExpectation,
};
use lumicraft_service::{EditorService, ParamValue, SyncOutcome, SyncRequest};

static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = DIR_SEQ.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("lumicraft-v310-undo-{tag}-{nanos}-{seq}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(r: u8) -> Vec<u8> {
    let image = RgbaImage::from_fn(8, 8, |_, _| image::Rgba([r, 30, 40, 255]));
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

fn commit_value(service: &EditorService, key: &str, value: f32) {
    service.set_param(key, ParamValue::F32(value)).unwrap();
    service.commit().unwrap();
}

fn contrast_of(service: &EditorService) -> Option<f32> {
    let spec = lumicraft_core::spec_for_str("tone.contrast").unwrap();
    service
        .document()
        .unwrap()
        .global
        .get(&spec.key)
        .and_then(ParamValue::as_f32)
}

fn sha_of(service: &EditorService) -> String {
    service.current_binding().unwrap().sha256
}

/// 来源确认：当前激活的来源照片；支持无档与已建档两种方案身份。
fn source_confirmation(service: &EditorService, source: &str) -> SyncSourceConfirmation {
    let variant = service.variant_info();
    let no_record = variant
        .as_ref()
        .is_none_or(|v| v.variant_id.is_empty() || v.revision_token.is_empty());
    SyncSourceConfirmation {
        source_photo_id: source.to_string(),
        binding_sha256: sha_of(service),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        no_record,
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        revision: Some(service.revision().unwrap()),
        revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
    }
}

fn formal_sync(
    service: &EditorService,
    source: &str,
    target: &str,
    expectation: Option<SyncTargetExpectation>,
    binding_sha: Option<String>,
    target_variant_id: Option<String>,
) -> SyncRequest {
    let group = service.workspace_snapshot().unwrap();
    SyncRequest {
        workspace_id: group.id.clone(),
        source_photo_id: source.to_string(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![target.to_string()],
        keys: vec!["tone.contrast".into()],
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: Some(source_confirmation(service, source)),
        target_variants: vec![SyncTargetChoice {
            photo_id: target.to_string(),
            variant_id: target_variant_id,
            expected_revision: None,
            expectation,
            binding_sha256: binding_sha,
        }],
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
    }
}

#[test]
fn undo_restores_replaced_target_to_pre_state() {
    let dir = temp_dir("replaced");
    for (name, color) in [("a.png", 20), ("b.png", 60)] {
        std::fs::write(dir.join(name), png(color)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);

    // 目标 B 先建旧档：contrast = 0.1，用预查拿到档库的确切方案头。
    service.activate_photo(&b).unwrap();
    commit_value(&service, "tone.contrast", 0.1);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let pre = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: service.workspace_snapshot().unwrap().id,
            target_ids: vec![b.clone()],
        })
        .unwrap();
    let row = &pre.rows[0];
    let header = row.variants.iter().find(|v| v.current).unwrap();
    let target_sha = row.binding_sha256.clone().unwrap();
    let expectation = SyncTargetExpectation::Exact {
        variant_id: header.variant_id.clone(),
        revision: header.revision,
        revision_token: header.revision_token.clone(),
    };

    // 来源 A：contrast = 0.5。
    service.activate_photo(&a).unwrap();
    commit_value(&service, "tone.contrast", 0.5);

    let req = formal_sync(
        &service,
        &a,
        &b,
        Some(expectation),
        Some(target_sha),
        Some(header.variant_id.clone()),
    );
    let job = service.sync_begin(req).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));

    service.activate_photo(&b).unwrap();
    assert_eq!(contrast_of(&service), Some(0.5));

    // 撤销：B 回到前态 0.1。
    let undone = service.sync_undo_batch().unwrap();
    assert_eq!(undone.entries.len(), 1);
    service.activate_photo(&b).unwrap();
    assert_eq!(contrast_of(&service), Some(0.1));

    assert!(service.sync_undo_batch().is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn undo_blocked_row_does_not_stop_other_rows() {
    // FIX09 T07：两目标同步到 0.5；之后首行 B 被改到 0.7，撤销时 B 的条件头失效
    // 应受阻，但次行 C 仍应恢复到 0.1。修复前首行失败直接 return，C 没被撤销。
    let dir = temp_dir("partial");
    for (name, color) in [("a.png", 20), ("b.png", 60), ("c.png", 100)] {
        std::fs::write(dir.join(name), png(color)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    let c = photo_id(&service, 2);
    for t in [&b, &c] {
        service.activate_photo(t).unwrap();
        commit_value(&service, "tone.contrast", 0.1);
        let _ = service.flush_saves(std::time::Duration::from_secs(2));
    }
    service.activate_photo(&a).unwrap();
    commit_value(&service, "tone.contrast", 0.5);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    let mut req = formal_sync(&service, &a, &b, None, None, None);
    req.target_ids = vec![b.clone(), c.clone()];
    let pre = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: req.workspace_id.clone(),
            target_ids: req.target_ids.clone(),
        })
        .unwrap();
    req.target_variants = pre
        .rows
        .iter()
        .map(|row| {
            let h = row.variants.iter().find(|v| v.current).unwrap();
            SyncTargetChoice {
                photo_id: row.photo_id.clone(),
                variant_id: Some(h.variant_id.clone()),
                expected_revision: None,
                expectation: Some(SyncTargetExpectation::Exact {
                    variant_id: h.variant_id.clone(),
                    revision: h.revision,
                    revision_token: h.revision_token.clone(),
                }),
                binding_sha256: row.binding_sha256.clone(),
            }
        })
        .collect();
    let job = service.sync_begin(req).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(
        batch
            .items
            .iter()
            .all(|i| matches!(i.outcome, SyncOutcome::Saved { .. }))
    );
    assert_eq!(batch.items[0].photo_id, b);

    // 篡改首行 B 到 0.7，让它的撤销条件头失效。
    service.activate_photo(&b).unwrap();
    commit_value(&service, "tone.contrast", 0.7);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.close_archive().unwrap();
    drop(service);

    let service = group(&dir);
    // 撤销整批：首行受阻返回 partial，但次行 C 必须已恢复到 0.1。
    assert!(service.sync_undo_batch().is_err(), "首行受阻应报部分失败");
    service.activate_photo(&c).unwrap();
    assert_eq!(
        contrast_of(&service),
        Some(0.1),
        "次行 C 应不受首行失败影响而被撤销"
    );
    service.activate_photo(&b).unwrap();
    assert_eq!(
        contrast_of(&service),
        Some(0.7),
        "受阻的 B 保留用户后来的修改"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn retry_unfinished_reruns_stopped_rows_from_frozen_job() {
    // FIX09 T07：停止后所有行 NotRun，重开前的冻结作业应能重试未完成行，
    // 沿用同一参考与选项；已成功行不补写。
    let dir = temp_dir("retry");
    for (name, color) in [("a.png", 20), ("b.png", 60)] {
        std::fs::write(dir.join(name), png(color)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);

    service.activate_photo(&b).unwrap();
    let target_sha = sha_of(&service);
    service.activate_photo(&a).unwrap();
    commit_value(&service, "tone.contrast", 0.5);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    let req = formal_sync(
        &service,
        &a,
        &b,
        Some(SyncTargetExpectation::NoRecord),
        Some(target_sha),
        None,
    );
    let job = service.sync_begin(req).unwrap();
    // 接纳后立即停止：drive 时该行 NotRun，未写入。
    service.sync_stop(job.id).unwrap();
    let stopped = service.sync_drive(job.id).unwrap();
    assert!(
        stopped
            .items
            .iter()
            .all(|i| matches!(i.outcome, SyncOutcome::NotRun))
    );

    // 重试未完成：应重跑该行并成功写入。
    let retried = service.sync_retry_unfinished().unwrap();
    assert!(
        retried
            .items
            .iter()
            .any(|i| matches!(i.outcome, SyncOutcome::Saved { .. }))
    );
    service.activate_photo(&b).unwrap();
    assert_eq!(contrast_of(&service), Some(0.5), "重试后目标应拿到参考值");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn undo_removes_no_record_first_save() {
    let dir = temp_dir("norecord");
    for (name, color) in [("a.png", 20), ("b.png", 60)] {
        std::fs::write(dir.join(name), png(color)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);

    // B 无档：预查拿摘要后按 NoRecord 期望走首存分支。
    service.activate_photo(&b).unwrap();
    let target_sha = sha_of(&service);
    service.activate_photo(&a).unwrap();
    commit_value(&service, "tone.contrast", 0.5);

    let req = formal_sync(
        &service,
        &a,
        &b,
        Some(SyncTargetExpectation::NoRecord),
        Some(target_sha),
        None,
    );
    let job = service.sync_begin(req).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));

    service.activate_photo(&b).unwrap();
    assert_eq!(contrast_of(&service), Some(0.5));

    // 撤销首存：B 回到无档基线（无 contrast）。
    let undone = service.sync_undo_batch().unwrap();
    assert_eq!(undone.entries.len(), 1);
    service.activate_photo(&b).unwrap();
    assert_eq!(contrast_of(&service), None);
    std::fs::remove_dir_all(dir).unwrap();
}
