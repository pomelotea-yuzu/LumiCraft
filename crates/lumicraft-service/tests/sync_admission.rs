//! V4-10/10 · 确认前已知标识的接纳状态机：重复确认、查询、取消交错、启动失败与重核边界。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    AutoRegionKind, AutoSelectKind, BlendOp, ComponentGeometry, CoverageRect, EdgeAdjust,
    ManualMask, MaskComponent, ParamSet, SourceKind, spec_for_str,
};
use lumicraft_service::archive::{Lookup, SourceBinding};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncSourceConfirmation, SyncTargetChoice, SyncTargetExpectation,
};
use lumicraft_service::{EditorService, ServiceError, SyncOutcome, SyncRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v410-admission-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(path: &Path, base: u8) {
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        image::Rgba([base + x as u8, 40 + y as u8, 70, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn photo_id(service: &EditorService, index: usize) -> String {
    service.workspace_snapshot().unwrap().wire()["entries"][index]["photoId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn flush(service: &EditorService) {
    let _ = service.flush_saves(Duration::from_secs(2));
}

fn set_value(service: &EditorService, key: &str, value: f32) {
    service
        .set_param(key, lumicraft_service::ParamValue::F32(value))
        .unwrap();
    service.commit().unwrap();
}

fn source_confirmation(service: &EditorService, source: &str) -> SyncSourceConfirmation {
    let variant = service.variant_info();
    let no_record = variant
        .as_ref()
        .is_none_or(|v| v.variant_id.is_empty() || v.revision_token.is_empty());
    SyncSourceConfirmation {
        saved_reference: false,
        source_photo_id: source.to_string(),
        binding_sha256: service.current_binding().unwrap().sha256,
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        no_record,
        variant_id: variant.as_ref().map(|v| v.variant_id.clone()),
        revision: Some(service.revision().unwrap()),
        revision_token: variant.as_ref().map(|v| v.revision_token.clone()),
    }
}

fn formal_request(
    service: &EditorService,
    source: &str,
    targets: &[String],
    keys: &[&str],
    auto_mask_ids: Vec<u32>,
) -> SyncRequest {
    let group = service.workspace_snapshot().unwrap();
    let pre = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: group.id.clone(),
            target_ids: targets.to_vec(),
        })
        .unwrap();
    let mut target_variants = Vec::new();
    for row in &pre.rows {
        let header = row
            .variants
            .iter()
            .find(|variant| variant.current)
            .or_else(|| row.variants.first());
        target_variants.push(SyncTargetChoice {
            photo_id: row.photo_id.clone(),
            variant_id: header.map(|h| h.variant_id.clone()),
            expected_revision: None,
            expectation: Some(header.map_or(SyncTargetExpectation::NoRecord, |header| {
                SyncTargetExpectation::Exact {
                    variant_id: header.variant_id.clone(),
                    revision: header.revision,
                    revision_token: header.revision_token.clone(),
                }
            })),
            binding_sha256: row.binding_sha256.clone(),
        });
    }
    SyncRequest {
        workspace_id: group.id,
        source_photo_id: source.to_string(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: targets.to_vec(),
        keys: keys.iter().map(|key| (*key).to_string()).collect(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: Some(source_confirmation(service, source)),
        target_variants,
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids,
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn setup_group(tag: &str, photos: &[(&str, u8)]) -> (PathBuf, EditorService, String, Vec<String>) {
    let root = dir(tag);
    let mut paths = Vec::new();
    for (name, base) in photos {
        let path = root.join(name);
        png(&path, *base);
        paths.push(path);
    }
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&paths).unwrap();
    let ids: Vec<String> = (0..photos.len())
        .map(|index| photo_id(&service, index))
        .collect();
    let source = ids[0].clone();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    let targets = ids[1..].to_vec();
    (root, service, source, targets)
}

fn saved_exposure(service: &EditorService, photo: &str) -> f32 {
    service.activate_photo(photo).unwrap();
    let key = spec_for_str("exposure.ev").unwrap().key.clone();
    service.document().unwrap().global.f32(&key)
}

#[test]
fn confirmation_identity_handles_repeat_query_and_lost_receipts() {
    let (root, service, source, targets) = setup_group(
        "repeat",
        &[("a.png", 20), ("b.png", 70), ("c.png", 110), ("d.png", 150)],
    );
    let req = formal_request(
        &service,
        &source,
        &[targets[0].clone(), targets[1].clone()],
        &["exposure.ev"],
        Vec::new(),
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    let token = preview.token;
    let before = service.sync_confirm_state(token).unwrap();
    assert_eq!(before.state, "preview");

    let first = service.sync_confirm(token, None).unwrap();
    assert!(first.started);
    assert_eq!(first.state, "accepted");
    let job_id = first.job_id.unwrap();
    assert_eq!(job_id, token);

    let repeat = service.sync_confirm(token, None).unwrap();
    assert!(!repeat.started, "同一标识重复确认不启动第二批次");
    assert_eq!(repeat.state, "accepted");
    assert_eq!(repeat.job_id, Some(job_id));
    let queried = service.sync_confirm_state(token).unwrap();
    assert_eq!(queried.state, "accepted");
    assert_eq!(queried.job_id, Some(job_id));

    // 模拟接纳回执或工作回执丢失：丢弃同步驱动返回值，只按确认标识回读。
    drop(service.sync_drive(job_id).unwrap());
    let completed = service.sync_confirm_state(token).unwrap();
    assert_eq!(completed.state, "completed");
    let batch = completed.batch.unwrap();
    assert_eq!(batch.items.len(), 2);
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );
    let repeat = service.sync_confirm(token, None).unwrap();
    assert!(!repeat.started);
    assert_eq!(repeat.state, "completed");
    assert_eq!(repeat.batch.unwrap().items.len(), 2);
    let (record, blocked) = service.sync_undo_checked(None).unwrap();
    assert_eq!(blocked.len(), 0);
    assert_eq!(record.entries.len(), 2, "回执丢失后核对凭据不重复写入");

    // 启动工作线程失败：结算为未执行并释放执行槽，仍可按原批重试。
    let req2 = formal_request(
        &service,
        &source,
        std::slice::from_ref(&targets[2]),
        &["exposure.ev"],
        Vec::new(),
    );
    let preview2 = service.sync_preview(&req2, &[]).unwrap();
    let receipt = service.sync_confirm(preview2.token, None).unwrap();
    let failed_id = receipt.job_id.unwrap();
    let settled = service.sync_start_failed(failed_id).unwrap();
    assert!(settled.done);
    assert!(
        settled
            .items
            .iter()
            .all(|item| item.outcome == SyncOutcome::NotRun),
        "启动失败不得报成功"
    );
    assert_eq!(settled.items[0].next_step, Some("retry"));
    assert!(!service.sync_busy(), "启动失败释放执行槽");
    let state = service.sync_confirm_state(preview2.token).unwrap();
    assert_eq!(state.state, "completed");
    assert_eq!(state.batch.unwrap().items[0].outcome, SyncOutcome::NotRun);
    let retried = service.sync_retry_unfinished().unwrap();
    assert!(matches!(
        retried.items[0].outcome,
        SyncOutcome::Saved { .. }
    ));
    assert!((saved_exposure(&service, &targets[2]) - 0.5).abs() < 1e-5);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn cancel_and_accept_are_mutually_exclusive_and_cancel_stops_unstarted_rows() {
    let (root, service, source, targets) = setup_group(
        "cancel",
        &[("a.png", 20), ("b.png", 70), ("c.png", 110), ("d.png", 150)],
    );
    let service = Arc::new(service);
    let req = formal_request(
        &service,
        &source,
        std::slice::from_ref(&targets[0]),
        &["exposure.ev"],
        Vec::new(),
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    let token = preview.token;
    // 确认前取消直接释放计划。
    let cancelled = service.sync_cancel_confirmation(token).unwrap();
    assert_eq!(cancelled.state, "notAccepted");
    assert_eq!(cancelled.reason.as_deref(), Some("sync.cancelled"));
    let repeat = service.sync_confirm(token, None).unwrap();
    assert!(!repeat.started);
    assert_eq!(repeat.state, "notAccepted");
    assert!(!service.sync_busy());

    // 取消与接纳交错：确认进入接纳中时取消，安装前释放计划、不产生批次或写入。
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let entered = Arc::new(Mutex::new(Some(entered_tx)));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let entered_hook = Arc::clone(&entered);
    let gate_hook = Arc::clone(&gate);
    service.set_sync_accept_hook_for_test(Some(Arc::new(move || {
        if let Ok(mut slot) = entered_hook.lock()
            && let Some(tx) = slot.take()
        {
            let _ = tx.send(());
        }
        let (lock, wake) = &*gate_hook;
        let mut ready = lock.lock().unwrap();
        while !*ready {
            ready = wake.wait(ready).unwrap();
        }
    })));

    let req2 = formal_request(
        &service,
        &source,
        std::slice::from_ref(&targets[1]),
        &["exposure.ev"],
        Vec::new(),
    );
    let preview2 = service.sync_preview(&req2, &[]).unwrap();
    let token2 = preview2.token;
    let worker = Arc::clone(&service);
    let handle = std::thread::spawn(move || worker.sync_confirm(token2, None));
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("接纳应进入暂停点");
    let accepting = service.sync_confirm_state(token2).unwrap();
    assert_eq!(accepting.state, "accepting");
    let repeated = service.sync_confirm(token2, None).unwrap();
    assert!(!repeated.started);
    assert_eq!(repeated.state, "accepting");
    let cancel = service.sync_cancel_confirmation(token2).unwrap();
    assert_eq!(cancel.state, "accepting");
    assert!(cancel.cancel_requested);
    {
        let (lock, wake) = &*gate;
        *lock.lock().unwrap() = true;
        wake.notify_all();
    }
    let outcome = handle.join().unwrap();
    assert_eq!(
        outcome.unwrap_err().stable_code(),
        "service.cancelled.sync.confirm"
    );
    let state = service.sync_confirm_state(token2).unwrap();
    assert_eq!(state.state, "notAccepted");
    assert_eq!(state.reason.as_deref(), Some("sync.cancelled"));
    assert!(!service.sync_busy());
    let repeat = service.sync_confirm(token2, None).unwrap();
    assert!(!repeat.started);
    assert_eq!(repeat.state, "notAccepted");
    assert!(service.sync_pending_undo().unwrap().is_none());
    service.set_sync_accept_hook_for_test(None);

    // 接纳后取消：整批不启动时停止尚未执行的行，不进行任何写入。
    let req3 = formal_request(
        &service,
        &source,
        std::slice::from_ref(&targets[2]),
        &["exposure.ev"],
        Vec::new(),
    );
    let preview3 = service.sync_preview(&req3, &[]).unwrap();
    let receipt = service.sync_confirm(preview3.token, None).unwrap();
    let job_id = receipt.job_id.unwrap();
    let cancel = service.sync_cancel_confirmation(preview3.token).unwrap();
    assert_eq!(cancel.state, "accepted");
    let batch = service.sync_drive(job_id).unwrap();
    assert!(batch.stopped);
    assert_eq!(batch.items[0].outcome, SyncOutcome::NotRun);
    assert_eq!(service.sync_pending_undo().unwrap(), None);
    assert!((saved_exposure(&service, &source) - 0.5).abs() < 1e-5);
    let _ = service.activate_photo(&source).unwrap();
    assert!((saved_exposure(&service, &targets[2]) - 0.5).abs() > 0.01);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn recheck_boundaries_reference_target_model_archive_and_row_review() {
    // 参考修订变化：整批拒绝，不进入执行。
    let (root, service, source, targets) =
        setup_group("reference", &[("a.png", 20), ("b.png", 70)]);
    let req = formal_request(
        &service,
        &source,
        std::slice::from_ref(&targets[0]),
        &["exposure.ev"],
        Vec::new(),
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    set_value(&service, "exposure.ev", 0.75);
    let error = service.sync_confirm(preview.token, None).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.sync.source");
    let state = service.sync_confirm_state(preview.token).unwrap();
    assert_eq!(state.state, "notAccepted");
    assert_eq!(state.reason.as_deref(), Some("service.stale.sync.source"));
    assert!(service.sync_pending_undo().unwrap().is_none());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();

    // 目标仅一行变化：该行按目标变化跳过，其余行继续。
    let (root, service, source, targets) =
        setup_group("target", &[("a.png", 20), ("b.png", 70), ("c.png", 110)]);
    for target in &targets {
        service.activate_photo(target).unwrap();
        set_value(&service, "tone.contrast", 0.1);
        flush(&service);
    }
    service.activate_photo(&source).unwrap();
    flush(&service);
    let req = formal_request(
        &service,
        &source,
        &[targets[0].clone(), targets[1].clone()],
        &["exposure.ev"],
        Vec::new(),
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    let choice = &req.target_variants[0];
    let binding = SourceBinding::new(
        root.join("b.png").canonicalize().unwrap(),
        choice.binding_sha256.clone().unwrap(),
    );
    let variant_id = choice.variant_id.clone().unwrap();
    let archive = service.archive().unwrap();
    let Lookup::Matched(record) = archive
        .lookup_variant(
            &binding,
            Some(&variant_id),
            lumicraft_core::SourceKind::Ordinary,
            (64, 48),
            true,
        )
        .unwrap()
    else {
        panic!("target must exist");
    };
    archive
        .save_exact_variant_checked(
            &binding,
            &variant_id,
            record.revision,
            &record.revision_token,
            record.revision + 1,
            &record.document,
            &record.image_versions,
        )
        .unwrap();
    drop(archive);
    let receipt = service.sync_confirm(preview.token, None).unwrap();
    let batch = service.sync_drive(receipt.job_id.unwrap()).unwrap();
    assert_eq!(
        batch.items[0].outcome,
        SyncOutcome::Skipped {
            reason: "sync.target_stale"
        }
    );
    assert!(matches!(batch.items[1].outcome, SyncOutcome::Saved { .. }));
    assert!((saved_exposure(&service, &targets[1]) - 0.5).abs() < 1e-5);
    let completed = service.sync_confirm_state(preview.token).unwrap();
    assert_eq!(completed.state, "completed");
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();

    // 模型代次变化：整批拒绝并标记未接纳。
    let (root, service, source, targets) = setup_group("model", &[("a.png", 20), ("b.png", 70)]);
    service
        .set_auto_provider_for_test(Arc::new(SyntheticModelAuto))
        .unwrap();
    attach_subject_mask(&service, 0.4);
    flush(&service);
    let req = formal_request(
        &service,
        &source,
        std::slice::from_ref(&targets[0]),
        &[],
        vec![1],
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    service.invalidate_model_generation_for_test();
    let error = service.sync_confirm(preview.token, None).unwrap_err();
    assert_eq!(error.stable_code(), "service.stale.sync.model_changed");
    let state = service.sync_confirm_state(preview.token).unwrap();
    assert_eq!(state.state, "notAccepted");
    assert_eq!(
        state.reason.as_deref(),
        Some("service.stale.sync.model_changed")
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();

    // 档库卸载：确认失败并标记未接纳，释放计划。
    let (root, service, source, targets) = setup_group("archive", &[("a.png", 20), ("b.png", 70)]);
    let req = formal_request(
        &service,
        &source,
        std::slice::from_ref(&targets[0]),
        &["exposure.ev"],
        Vec::new(),
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    service.close_archive().unwrap();
    let error = service.sync_confirm(preview.token, None).unwrap_err();
    assert_eq!(error.stable_code(), "service.fault.archive.detached");
    let state = service.sync_confirm_state(preview.token).unwrap();
    assert_eq!(state.state, "notAccepted");
    assert_eq!(
        state.reason.as_deref(),
        Some("service.fault.archive.detached")
    );
    assert!(!service.sync_busy());
    std::fs::remove_dir_all(root).ok();
}

#[derive(Debug)]
struct SyntheticModelAuto;

impl AutoProvider for SyntheticModelAuto {
    fn version(&self) -> String {
        "synthetic-admission-auto-1".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        let (w, h) = ((proxy.width / 2).max(2), (proxy.height / 2).max(2));
        Ok(RawAuto {
            kind,
            width: w,
            height: h,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: w,
                y1: h,
            },
            fraction: 0.9,
            samples: vec![0.9; (w * h) as usize],
        })
    }
}

fn attach_subject_mask(service: &EditorService, exposure: f32) {
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let reference = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, None)
        .unwrap();
    let mut params = ParamSet::new();
    params
        .insert(
            &spec_for_str("exposure.ev").unwrap().key,
            lumicraft_service::ParamValue::F32(exposure),
            SourceKind::Ordinary,
        )
        .unwrap();
    let mask = ManualMask {
        id: 1,
        name: "人物".into(),
        enabled: true,
        components: vec![MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Automatic {
                object_id: reference.object_id.clone(),
                develop_prefix: reference.develop_prefix.clone(),
                selection: AutoSelectKind::Subject,
                person_id: String::new(),
                rule: String::new(),
                rule_version: 1,
            },
        }],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params,
        boundary: None,
        protection: None,
    };
    service
        .set_manual_masks(Some(lumicraft_core::ManualMaskSegment::new(vec![mask])))
        .unwrap();
    service.commit().unwrap();
}
