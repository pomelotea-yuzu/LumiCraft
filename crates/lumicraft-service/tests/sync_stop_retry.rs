//! V4-10/12 · 同批停止与重试：部分成功停止、原来源与最新目标重核、跳过已写/无变化/显式跳过与过期拒绝。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{CropRect, ParamValue, spec_for_str};
use lumicraft_service::archive::{Lookup, SourceBinding};
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncSourceConfirmation, SyncTargetChoice, SyncTargetExpectation,
};
use lumicraft_service::{EditPatch, EditorService, SyncOutcome, SyncRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v410-stopretry-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

fn png(path: &Path, width: u32, height: u32, base: u8) {
    let img = RgbaImage::from_fn(width, height, |x, y| {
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
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
}

fn set_value(service: &EditorService, key: &str, value: f32) {
    service.set_param(key, ParamValue::F32(value)).unwrap();
    service.commit().unwrap();
}

fn apply_patch(service: &EditorService, patch: EditPatch) {
    let token = service.begin_gesture().unwrap();
    service.draft_apply(token, &[patch]).unwrap();
    service.draft_commit(token).unwrap();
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
        segments: lumicraft_service::sync_segments::SegmentSyncOptions {
            raw_develop: false,
            geometry: true,
        },
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn binding_for(path: &Path) -> SourceBinding {
    let bytes = std::fs::read(path).unwrap();
    let verified =
        lumicraft_io::VerifiedBytes::establish(lumicraft_io::ReadOnlyInput::from_bytes(bytes));
    SourceBinding::new(path.canonicalize().unwrap(), verified.identity().as_hex())
}

fn history_steps(service: &EditorService, variant_id: &str) -> i64 {
    let conn = rusqlite::Connection::open(service.archive().unwrap().db_path()).unwrap();
    conn.query_row(
        "SELECT COUNT(*) FROM edit_step WHERE variant_id = ?1",
        [variant_id],
        |row| row.get(0),
    )
    .unwrap()
}

fn target_exposure(service: &EditorService, path: &Path, variant_id: &str) -> f32 {
    let binding = binding_for(path);
    let Lookup::Matched(record) = service
        .archive()
        .unwrap()
        .lookup_variant(
            &binding,
            Some(variant_id),
            lumicraft_core::SourceKind::Ordinary,
            (8, 8),
            true,
        )
        .unwrap()
    else {
        panic!("target variant must exist");
    };
    let key = spec_for_str("exposure.ev").unwrap().key.clone();
    record.document.global.f32(&key)
}

#[test]
fn partial_stop_then_retry_rechecks_latest_targets_and_skips_finished_rows() {
    let root = dir("partial");
    let sizes = [
        ("a.png", 8, 8, 20),
        ("b.png", 8, 8, 40),
        ("c.png", 16, 8, 60),
        ("d.png", 8, 8, 80),
        ("e.png", 8, 8, 100),
        ("f.png", 8, 8, 120),
        ("g.png", 8, 8, 140),
        ("h.png", 8, 8, 160),
    ];
    let mut paths = Vec::new();
    for (name, w, h, base) in sizes {
        let path = root.join(name);
        png(&path, w, h, base);
        paths.push(path);
    }
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&paths).unwrap();
    let ids: Vec<String> = (0..8).map(|index| photo_id(&service, index)).collect();
    let source = ids[0].clone();
    for target in &ids[1..] {
        service.activate_photo(target).unwrap();
        set_value(&service, "tone.contrast", 0.1);
    }
    service.activate_photo(&ids[3]).unwrap();
    set_value(&service, "exposure.ev", 0.2);
    service.activate_photo(&ids[4]).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    let crop = CropRect {
        x: 0,
        y: 0,
        width: 4,
        height: 4,
    };
    apply_patch(&service, EditPatch::Crop(Some(crop)));
    service.activate_photo(&source).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    apply_patch(&service, EditPatch::Crop(Some(crop)));
    flush(&service);

    // 目标顺序：b 已写入、e 无变化、d 显式跳过冲突、c 部分成功（曝光写入、构图不适用）、
    // g 目标变化、f/h 停止未执行。
    let order = [
        ids[1].clone(),
        ids[4].clone(),
        ids[3].clone(),
        ids[2].clone(),
        ids[6].clone(),
        ids[5].clone(),
        ids[7].clone(),
    ];
    let req = formal_request(&service, &source, &order, &["exposure.ev"]);
    let preview = service.sync_preview(&req, &[]).unwrap();
    assert_eq!(preview.rows.len(), 7);

    // 预查后只修改目标 g 的档内版头：随后应以最新目标重核。
    let g_path = root.join("g.png");
    let g_binding = binding_for(&g_path);
    let g_variant = req.target_variants[4].variant_id.clone().unwrap();
    let archive = service.archive().unwrap();
    let Lookup::Matched(g_record) = archive
        .lookup_variant(
            &g_binding,
            Some(&g_variant),
            lumicraft_core::SourceKind::Ordinary,
            (8, 8),
            true,
        )
        .unwrap()
    else {
        panic!("g must exist");
    };
    archive
        .save_exact_variant_checked(
            &g_binding,
            &g_variant,
            g_record.revision,
            &g_record.revision_token,
            g_record.revision + 1,
            &g_record.document,
            &g_record.image_versions,
        )
        .unwrap();
    drop(archive);
    let b_steps_before = history_steps(
        &service,
        req.target_variants[0].variant_id.as_ref().unwrap(),
    );
    let c_steps_before = history_steps(
        &service,
        req.target_variants[3].variant_id.as_ref().unwrap(),
    );

    let service = Arc::new(service);
    let job_id = Arc::new(AtomicU64::new(0));
    let processed = Arc::new(Mutex::new(0_usize));
    let hook_service = Arc::clone(&service);
    let hook_job = Arc::clone(&job_id);
    let hook_processed = Arc::clone(&processed);
    service.set_sync_row_hook_for_test(Some(Arc::new(move || {
        let mut count = hook_processed.lock().unwrap();
        *count += 1;
        if *count == 5 {
            drop(count);
            let _ = hook_service.sync_stop(hook_job.load(Ordering::SeqCst));
        }
    })));

    let receipt = service.sync_confirm(preview.token, None).unwrap();
    job_id.store(receipt.job_id.unwrap(), Ordering::SeqCst);
    let first = service.sync_drive(receipt.job_id.unwrap()).unwrap();
    service.set_sync_row_hook_for_test(None);
    assert!(first.done && first.stopped);
    assert_eq!(first.items.len(), 7);
    let outcome = |photo: &str| {
        first
            .items
            .iter()
            .find(|item| item.photo_id == photo)
            .unwrap()
            .outcome
            .clone()
    };
    assert!(matches!(outcome(&ids[1]), SyncOutcome::Saved { .. }));
    assert_eq!(outcome(&ids[4]), SyncOutcome::Unchanged);
    assert_eq!(
        outcome(&ids[3]),
        SyncOutcome::Skipped {
            reason: "sync.ordinary_conflict"
        }
    );
    assert!(matches!(outcome(&ids[2]), SyncOutcome::Saved { .. }));
    let partial = first
        .items
        .iter()
        .find(|item| item.photo_id == ids[2])
        .unwrap();
    assert!(
        partial
            .applied
            .iter()
            .any(|item| item.key == "segment.geometry" && item.status == "skip"),
        "部分成功行保留已应用与不适用项目"
    );
    assert_eq!(
        outcome(&ids[6]),
        SyncOutcome::Skipped {
            reason: "sync.target_stale"
        }
    );
    assert_eq!(outcome(&ids[5]), SyncOutcome::NotRun);
    assert_eq!(outcome(&ids[7]), SyncOutcome::NotRun);
    assert_eq!(
        history_steps(
            &service,
            req.target_variants[0].variant_id.as_ref().unwrap()
        ),
        b_steps_before + 1
    );
    assert_eq!(
        history_steps(
            &service,
            req.target_variants[3].variant_id.as_ref().unwrap()
        ),
        c_steps_before + 1
    );
    assert_eq!(
        service.sync_pending_undo().unwrap().as_deref(),
        Some(first.batch_id.as_str())
    );

    // 已完成的批次标识过期后不可再重试或停止。
    assert!(service.sync_stop(first.id).is_err());

    // 原来源改为新值后再重试：仍使用冻结的原来源值，只重核失败、未执行与目标变化行。
    set_value(&service, "exposure.ev", 0.9);
    flush(&service);
    let retry = service.sync_retry_preview(first.id, &[]).unwrap();
    assert_eq!(retry.rows.len(), 3);
    assert_eq!(
        retry
            .rows
            .iter()
            .map(|row| row.photo_id.clone())
            .collect::<Vec<_>>(),
        vec![ids[6].clone(), ids[5].clone(), ids[7].clone()],
        "只重试目标变化和停止未执行行；已写、无变化与显式跳过不重跑"
    );
    let retry_job = service.sync_begin_preview(retry.token).unwrap();
    let completed = service.sync_drive(retry_job.id).unwrap();
    assert_eq!(completed.batch_id, first.batch_id);
    assert!(!completed.stopped && completed.done);
    let retried_outcome = |photo: &str| {
        completed
            .items
            .iter()
            .find(|item| item.photo_id == photo)
            .unwrap()
            .outcome
            .clone()
    };
    for photo in [&ids[6], &ids[5], &ids[7]] {
        assert!(matches!(retried_outcome(photo), SyncOutcome::Saved { .. }));
    }
    assert!(matches!(
        retried_outcome(&ids[1]),
        SyncOutcome::Saved { .. }
    ));
    assert!(matches!(
        retried_outcome(&ids[2]),
        SyncOutcome::Saved { .. }
    ));
    assert_eq!(retried_outcome(&ids[4]), SyncOutcome::Unchanged);
    assert_eq!(
        retried_outcome(&ids[3]),
        SyncOutcome::Skipped {
            reason: "sync.ordinary_conflict"
        }
    );
    assert_eq!(
        history_steps(
            &service,
            req.target_variants[0].variant_id.as_ref().unwrap()
        ),
        b_steps_before + 1,
        "已写行不补写"
    );
    assert_eq!(
        history_steps(
            &service,
            req.target_variants[3].variant_id.as_ref().unwrap()
        ),
        c_steps_before + 1,
        "部分成功行不补写"
    );
    assert!(
        (target_exposure(
            &service,
            &root.join("f.png"),
            req.target_variants[5].variant_id.as_ref().unwrap()
        ) - 0.5)
            .abs()
            < 1e-5,
        "重试沿用原来源值而非当前来源新值"
    );
    assert!((target_exposure(&service, &root.join("g.png"), &g_variant) - 0.5).abs() < 1e-5);
    assert!(
        (target_exposure(
            &service,
            &root.join("h.png"),
            req.target_variants[6].variant_id.as_ref().unwrap()
        ) - 0.5)
            .abs()
            < 1e-5
    );

    // 更早批次的标识已过期。
    assert!(service.sync_retry_preview(first.id, &[]).is_err());

    // 撤回整批后仍可按旧操作重试/停止的请求一律拒绝。
    let (record, blocked) = service.sync_undo_checked(Some(&first.batch_id)).unwrap();
    assert_eq!(blocked.len(), 0);
    assert_eq!(record.entries.len(), 5);
    assert!(
        service.sync_retry_preview(completed.id, &[]).is_err(),
        "已撤回批次不能重试预览"
    );
    assert!(service.sync_retry_batch(completed.id).is_err());
    assert!(service.sync_stop(completed.id).is_err());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}
