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
        saved_reference: false,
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
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn replace_all_targets(req: &mut SyncRequest) {
    req.row_actions = req
        .target_variants
        .iter()
        .map(|variant| lumicraft_service::sync::SyncRowChoice {
            photo_id: variant.photo_id.clone(),
            variant_id: variant.variant_id.clone(),
            action: lumicraft_service::sync::SyncRowConflictAction::Replace,
        })
        .collect();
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

    let mut req = formal_sync(
        &service,
        &a,
        &b,
        Some(expectation),
        Some(target_sha),
        Some(header.variant_id.clone()),
    );
    replace_all_targets(&mut req);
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
    replace_all_targets(&mut req);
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

fn checked_group_request(service: &EditorService, source: &str, targets: &[String]) -> SyncRequest {
    let mut request = formal_sync(service, source, &targets[0], None, None, None);
    request.target_ids = targets.to_vec();
    let precheck = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: request.workspace_id.clone(),
            target_ids: targets.to_vec(),
        })
        .unwrap();
    request.target_variants = precheck
        .rows
        .into_iter()
        .map(|row| {
            let head = row.variants.into_iter().find(|variant| variant.current);
            SyncTargetChoice {
                photo_id: row.photo_id,
                variant_id: head.as_ref().map(|variant| variant.variant_id.clone()),
                expected_revision: None,
                expectation: Some(head.map_or(SyncTargetExpectation::NoRecord, |variant| {
                    SyncTargetExpectation::Exact {
                        variant_id: variant.variant_id,
                        revision: variant.revision,
                        revision_token: variant.revision_token,
                    }
                })),
                binding_sha256: row.binding_sha256,
            }
        })
        .collect();
    request
}

#[test]
#[allow(clippy::too_many_lines)]
fn browse_saved_reference_keeps_multiple_target_versions_and_undo_rows_separate() {
    let dir = temp_dir("browse-versions");
    std::fs::write(dir.join("a.png"), png(30)).unwrap();
    std::fs::write(dir.join("b.png"), png(60)).unwrap();
    {
        let service = group(&dir);
        for (index, value) in [(0, 0.75), (1, 0.2)] {
            let photo = photo_id(&service, index);
            service.activate_photo(&photo).unwrap();
            commit_value(&service, "tone.contrast", value);
            assert!(matches!(
                service.flush_saves(std::time::Duration::from_secs(2)),
                lumicraft_service::SaveState::Saved { .. }
            ));
            service
                .variant_save_as(lumicraft_service::VariantRequest {
                    workspace_id: service.workspace_snapshot().unwrap().id,
                    photo_id: photo,
                    activation_id: service.activation_id(),
                    variant_id: service.variant_info().map(|entry| entry.variant_id),
                    name: Some("另一个版本".into()),
                    abandon: false,
                    target_variant_id: None,
                })
                .unwrap();
            commit_value(&service, "tone.contrast", -value);
            assert!(matches!(
                service.flush_saves(std::time::Duration::from_secs(2)),
                lumicraft_service::SaveState::Saved { .. }
            ));
        }
        service.close_archive().unwrap();
    }
    let service = EditorService::new();
    service.attach_archive(&dir.join("workspace")).unwrap();
    service
        .accept_browse(
            std::slice::from_ref(&dir),
            lumicraft_service::workspace::OpenSource::Directory,
        )
        .unwrap();
    let group = service.workspace_snapshot().unwrap();
    let [a, b] = [photo_id(&service, 0), photo_id(&service, 1)];
    let precheck = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: group.id.clone(),
            target_ids: vec![a.clone(), b.clone()],
        })
        .unwrap();
    let reference = precheck.rows[0]
        .variants
        .iter()
        .find(|entry| !entry.current)
        .unwrap();
    let confirmation = SyncSourceConfirmation {
        saved_reference: true,
        source_photo_id: a.clone(),
        binding_sha256: precheck.rows[0].binding_sha256.clone().unwrap(),
        activation_id: service.activation_id(),
        edit_context: 0,
        no_record: false,
        variant_id: Some(reference.variant_id.clone()),
        revision: Some(reference.revision),
        revision_token: Some(reference.revision_token.clone()),
    };
    let contrast = &lumicraft_core::spec_for_str("tone.contrast").unwrap().key;
    let (activation, doc) = service.sync_saved_source(&group.id, &confirmation).unwrap();
    assert_eq!(
        doc.global.get(contrast).and_then(ParamValue::as_f32),
        Some(0.75)
    );
    let choices: Vec<_> = precheck
        .rows
        .iter()
        .flat_map(|row| {
            row.variants
                .iter()
                .filter(|head| head.variant_id != reference.variant_id)
                .map(|head| SyncTargetChoice {
                    photo_id: row.photo_id.clone(),
                    variant_id: Some(head.variant_id.clone()),
                    expected_revision: None,
                    expectation: Some(SyncTargetExpectation::Exact {
                        variant_id: head.variant_id.clone(),
                        revision: head.revision,
                        revision_token: head.revision_token.clone(),
                    }),
                    binding_sha256: row.binding_sha256.clone(),
                })
        })
        .collect();
    let mut request = SyncRequest {
        workspace_id: group.id.clone(),
        source_photo_id: a.clone(),
        activation_id: activation,
        edit_context: 0,
        base_revision: reference.revision,
        target_ids: vec![a, b],
        keys: vec!["tone.contrast".into()],
        source_variant_id: confirmation.variant_id.clone(),
        source_confirmation: Some(confirmation),
        target_variants: choices,
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    };
    replace_all_targets(&mut request);
    let mut duplicated = request.clone();
    duplicated
        .target_variants
        .push(request.target_variants[2].clone());
    assert!(service.sync_preview(&duplicated, &[]).is_err());
    let preview = service.sync_preview(&request, &[]).unwrap();
    assert_eq!(preview.rows.len(), 3);
    let job = service.sync_begin_preview(preview.token).unwrap();
    let result = service.sync_drive(job.id).unwrap();
    assert_eq!(result.items.len(), 3);
    assert!(
        result
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );
    assert!(service.open_info().is_none());
    assert!(service.workspace_snapshot().unwrap().current.is_none());
    let (undo, blocked) = service.sync_undo_checked(Some(&job.batch_id)).unwrap();
    assert_eq!(blocked, [] as [String; 0]);
    assert_eq!(undo.entries.len(), 3);
    let current = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: group.id,
            target_ids: request.target_ids.clone(),
        })
        .unwrap();
    for (before, after) in precheck.rows.iter().zip(current.rows) {
        assert_eq!(before.current_variant_id, after.current_variant_id);
        assert_eq!(before.variants.len(), after.variants.len());
    }
    check_named_set(&service, &dir, &precheck, request);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

fn check_named_set(
    service: &EditorService,
    dir: &Path,
    precheck: &lumicraft_service::sync::SyncPrecheck,
    mut request: SyncRequest,
) {
    let members: Vec<_> = precheck
        .rows
        .iter()
        .map(|row| {
            let variant = row.variants.iter().find(|entry| !entry.current).unwrap();
            serde_json::json!({
                "memberId": row.photo_id,
                "path": dir.join(&row.name),
                "displayName": row.name,
                "sha256": row.binding_sha256,
                "variantId": variant.variant_id,
            })
        })
        .collect();
    let layout = lumicraft_service::archive::PhotoSetLayout::default();
    let created = service
        .create_photo_set("验收组图", &layout, &members)
        .unwrap();
    let set_id = created["setId"].as_str().unwrap();
    let group = service.sync_photo_set_workspace(set_id, 1).unwrap();
    let before_set = service.photo_set_detail(set_id).unwrap();
    request.workspace_id = group["workspaceId"].as_str().unwrap().to_string();
    let headers = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: request.workspace_id.clone(),
            target_ids: vec![precheck.rows[1].photo_id.clone()],
        })
        .unwrap();
    let head = headers.rows[0]
        .variants
        .iter()
        .find(|entry| Some(&entry.variant_id) == headers.rows[0].preferred_variant_id.as_ref())
        .unwrap();
    request.target_ids = vec![precheck.rows[1].photo_id.clone()];
    request.target_variants = vec![SyncTargetChoice {
        photo_id: precheck.rows[1].photo_id.clone(),
        variant_id: Some(head.variant_id.clone()),
        expected_revision: None,
        expectation: Some(SyncTargetExpectation::Exact {
            variant_id: head.variant_id.clone(),
            revision: head.revision,
            revision_token: head.revision_token.clone(),
        }),
        binding_sha256: headers.rows[0].binding_sha256.clone(),
    }];
    replace_all_targets(&mut request);
    let before_workspace = service.workspace_snapshot().unwrap();
    let preview = service.sync_preview(&request, &[]).unwrap();
    let job = service.sync_begin_preview(preview.token).unwrap();
    assert!(matches!(
        service.sync_drive(job.id).unwrap().items[0].outcome,
        SyncOutcome::Saved { .. }
    ));
    assert_eq!(service.workspace_snapshot().unwrap(), before_workspace);
    assert_eq!(service.photo_set_detail(set_id).unwrap(), before_set);

    // A regrouped set invalidates screenshots and decisions captured against its earlier members.
    let preview = service.sync_preview(&request, &[]).unwrap();
    service
        .rewrite_photo_set(set_id, 1, "更名后的组图", &layout, None, &members)
        .unwrap();
    assert!(service.sync_begin_preview(preview.token).is_err());
    let state = service.sync_confirm_state(preview.token).unwrap();
    assert_eq!(state.state, "notAccepted");
    assert_eq!(
        state.reason.as_deref(),
        Some("service.stale.sync.photo_set")
    );
}

#[test]
fn stale_row_requires_review_then_retries_in_same_batch_for_identical_files() {
    let dir = temp_dir("retry-identical");
    std::fs::write(dir.join("a.png"), png(20)).unwrap();
    for name in ["b.png", "c.png"] {
        std::fs::write(dir.join(name), png(60)).unwrap();
    }
    let service = group(&dir);
    let [a, b, c] = [
        photo_id(&service, 0),
        photo_id(&service, 1),
        photo_id(&service, 2),
    ];
    for (target, value) in [(&b, 0.1), (&c, 0.2), (&a, 0.8)] {
        service.activate_photo(target).unwrap();
        commit_value(&service, "tone.contrast", value);
        let _ = service.flush_saves(std::time::Duration::from_secs(2));
    }
    let mut request = checked_group_request(&service, &a, &[b.clone(), c.clone()]);
    replace_all_targets(&mut request);
    let preview = service.sync_preview(&request, &[]).unwrap();
    let job = service.sync_begin_preview(preview.token).unwrap();
    let archive = service.archive().unwrap();
    let c_path = dir.join("c.png").canonicalize().unwrap();
    let target = &request.target_variants[1];
    let c_binding = lumicraft_service::archive::SourceBinding::new(
        c_path,
        target.binding_sha256.clone().unwrap(),
    );
    let c_variant = target.variant_id.as_deref().unwrap();
    let record = archive
        .lookup_variant(
            &c_binding,
            Some(c_variant),
            lumicraft_core::SourceKind::Ordinary,
            (8, 8),
            true,
        )
        .unwrap();
    let lumicraft_service::archive::Lookup::Matched(mut record) = record else {
        panic!("no target");
    };
    let contrast = &lumicraft_core::spec_for_str("tone.contrast").unwrap().key;
    record
        .document
        .global
        .insert(
            contrast,
            ParamValue::F32(0.3),
            lumicraft_core::SourceKind::Ordinary,
        )
        .unwrap();
    archive
        .save_exact_variant_checked(
            &c_binding,
            c_variant,
            record.revision,
            &record.revision_token,
            record.revision + 1,
            &record.document,
            &record.image_versions,
        )
        .unwrap();
    let first = service.sync_drive(job.id).unwrap();
    assert!(matches!(first.items[0].outcome, SyncOutcome::Saved { .. }));
    assert_eq!(
        first.items[1].outcome,
        SyncOutcome::Skipped {
            reason: "sync.target_stale"
        }
    );
    let retry = service.sync_retry_preview(first.id, &[]).unwrap();
    let reviewed = serde_json::to_value(&retry).unwrap();
    assert_eq!(reviewed["rows"].as_array().unwrap().len(), 1);
    assert_eq!(reviewed["rows"][0]["photoId"], c);
    let retry_job = service.sync_begin_preview(retry.token).unwrap();
    let completed = service.sync_drive(retry_job.id).unwrap();
    assert_eq!(completed.batch_id, first.batch_id);
    assert_eq!(completed.items[0], first.items[0]);
    assert!(matches!(
        completed.items[1].outcome,
        SyncOutcome::Saved { .. }
    ));
    drop(archive);
    service.close_archive().unwrap();
    drop(service);

    let service = group(&dir);
    assert_eq!(
        service.sync_pending_undo().unwrap(),
        Some(first.batch_id.clone())
    );
    let (record, blocked) = service.sync_undo_checked(Some(&first.batch_id)).unwrap();
    assert_eq!(blocked, Vec::<String>::new());
    assert_eq!(record.entries.len(), 2);
    assert_eq!(service.sync_pending_undo().unwrap(), None);
    for (target, value) in [(photo_id(&service, 1), 0.1), (photo_id(&service, 2), 0.3)] {
        service.activate_photo(&target).unwrap();
        assert_eq!(contrast_of(&service), Some(value));
    }
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn undo_receipt_failure_rolls_back_target_and_reviewed_retry_uses_same_batch() {
    let dir = temp_dir("receipt-failure");
    for (name, color) in [("a.png", 20), ("b.png", 60)] {
        std::fs::write(dir.join(name), png(color)).unwrap();
    }
    let service = group(&dir);
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    service.activate_photo(&a).unwrap();
    commit_value(&service, "tone.contrast", 0.8);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let request = checked_group_request(&service, &a, std::slice::from_ref(&b));
    let preview = service.sync_preview(&request, &[]).unwrap();
    let job = service.sync_begin_preview(preview.token).unwrap();
    let archive = service.archive().unwrap();
    let db = rusqlite::Connection::open(archive.db_path()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER receipt_failure BEFORE INSERT ON sync_undo
        BEGIN SELECT RAISE(ABORT, 'test undo failure'); END;",
    )
    .unwrap();
    let failed = service.sync_drive(job.id).unwrap();
    assert!(matches!(
        failed.items[0].outcome,
        SyncOutcome::Failed { .. }
    ));
    assert_eq!(
        archive.record_count().unwrap(),
        1,
        "target and history rolled back"
    );
    assert_eq!(service.sync_pending_undo().unwrap(), None);

    db.execute_batch("DROP TRIGGER receipt_failure").unwrap();
    let retry = service.sync_retry_preview(failed.id, &[]).unwrap();
    let job = service.sync_begin_preview(retry.token).unwrap();
    let completed = service.sync_drive(job.id).unwrap();
    assert_eq!(completed.batch_id, failed.batch_id);
    assert!(matches!(
        completed.items[0].outcome,
        SyncOutcome::Saved { .. }
    ));
    assert_eq!(archive.record_count().unwrap(), 2);
    assert_eq!(
        service.sync_pending_undo().unwrap(),
        Some(completed.batch_id)
    );
    drop(db);
    drop(archive);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn precheck_exposes_location_file_key_and_sync_thumbnail_for_same_content_files() {
    let dir = temp_dir("precheck-display");
    // 同内容不同文件：摘要相同但文件键必须不同，各自保留为独立目标。
    std::fs::write(dir.join("a.png"), png(20)).unwrap();
    std::fs::write(dir.join("b.png"), png(20)).unwrap();
    let service = group(&dir);
    let workspace = service.workspace_snapshot().unwrap();
    let ids = vec![photo_id(&service, 0), photo_id(&service, 1)];
    let precheck = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: workspace.id.clone(),
            target_ids: ids.clone(),
        })
        .unwrap();
    assert_eq!(precheck.rows.len(), 2);
    assert_eq!(
        precheck.rows[0].binding_sha256, precheck.rows[1].binding_sha256,
        "夹具为同内容文件"
    );
    assert_ne!(
        precheck.rows[0].file_key, precheck.rows[1].file_key,
        "不同路径必须保留各自文件键"
    );
    assert_ne!(precheck.rows[0].location, "");

    let (bytes, lease) = service.sync_thumbnail(&workspace.id, &ids[0]).unwrap();
    assert!(
        bytes.starts_with(&[0x89, b'P', b'N', b'G']),
        "同步小图应为 PNG"
    );
    drop(lease);
    assert!(service.sync_thumbnail(&workspace.id, "missing").is_err());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
