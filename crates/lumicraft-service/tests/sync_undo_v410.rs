//! V4-10/13–14 · 撤回预查、行凭据绑定、安全执行与重开兼容。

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
use lumicraft_core::{ParamValue, spec_for_str};
use lumicraft_service::archive::{
    Lookup, NewPhotoSetMember, PhotoSetLayout, SourceBinding, SyncUndoActionKind,
};
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncRowChoice, SyncRowConflictAction, SyncSourceConfirmation,
    SyncTargetChoice, SyncTargetExpectation, SyncUndoCredential,
};
use lumicraft_service::{EditPatch, EditorService, SyncOutcome, SyncRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v410-undo13-{tag}-{}-{n}",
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
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
}

fn set_value(service: &EditorService, key: &str, value: f32) {
    service.set_param(key, ParamValue::F32(value)).unwrap();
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
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn replace_choice(photo: &str, variant_id: Option<String>) -> SyncRowChoice {
    SyncRowChoice {
        photo_id: photo.to_string(),
        variant_id,
        action: SyncRowConflictAction::Replace,
    }
}

fn new_version_choice(photo: &str, variant_id: Option<String>) -> SyncRowChoice {
    SyncRowChoice {
        photo_id: photo.to_string(),
        variant_id,
        action: SyncRowConflictAction::NewVersion,
    }
}

fn apply(service: &EditorService, req: &SyncRequest) -> lumicraft_service::SyncBatch {
    let job = service.sync_begin(req.clone()).unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(batch.done);
    batch
}

fn binding_for(path: &Path) -> SourceBinding {
    let bytes = std::fs::read(path).unwrap();
    let verified =
        lumicraft_io::VerifiedBytes::establish(lumicraft_io::ReadOnlyInput::from_bytes(bytes));
    SourceBinding::new(path.canonicalize().unwrap(), verified.identity().as_hex())
}

fn saved_exposure(service: &EditorService, path: &Path, variant_id: &str) -> f32 {
    let binding = binding_for(path);
    let Lookup::Matched(record) = service
        .archive()
        .unwrap()
        .lookup_variant(
            &binding,
            Some(variant_id),
            lumicraft_core::SourceKind::Ordinary,
            (64, 48),
            true,
        )
        .unwrap()
    else {
        panic!("variant must exist");
    };
    let key = spec_for_str("exposure.ev").unwrap().key.clone();
    record.document.global.f32(&key)
}

#[test]
fn undo_preview_executes_bound_subset_and_refreshes_active_version() {
    let root = dir("subset");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    png(&root.join("c.png"), 80);
    png(&root.join("e.png"), 120);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[
            root.join("a.png"),
            root.join("b.png"),
            root.join("c.png"),
            root.join("e.png"),
        ])
        .unwrap();
    let [a, b, c, e] = [
        photo_id(&service, 0),
        photo_id(&service, 1),
        photo_id(&service, 2),
        photo_id(&service, 3),
    ];
    for (target, exposure) in [(&b, Some(0.2)), (&c, None)] {
        service.activate_photo(target).unwrap();
        set_value(&service, "tone.contrast", 0.1);
        if let Some(value) = exposure {
            set_value(&service, "exposure.ev", value);
        }
    }
    service.activate_photo(&a).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    let mut req = formal_request(
        &service,
        &a,
        &[b.clone(), c.clone(), e.clone()],
        &["exposure.ev"],
    );
    let b_variant = req.target_variants[0].variant_id.clone();
    let c_variant = req.target_variants[1].variant_id.clone();
    req.row_actions = vec![
        replace_choice(&b, b_variant.clone()),
        new_version_choice(&c, c_variant.clone()),
    ];
    let batch = apply(&service, &req);
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );
    let b_path = root.join("b.png");
    let c_path = root.join("c.png");
    let e_path = root.join("e.png");

    // 既有版本受组图成员引用保护仍可还原；副本与无档首存可单独移除。
    let b_binding = binding_for(&b_path);
    service
        .archive()
        .unwrap()
        .create_photo_set(
            "undo-set-b",
            "撤回组",
            &PhotoSetLayout::default(),
            &[NewPhotoSetMember {
                member_id: "member-b".into(),
                path: b_path.canonicalize().unwrap(),
                expected_sha256: Some(b_binding.sha256.clone()),
                display_name: "B".into(),
                variant_id: b_variant.clone().unwrap(),
                rel_path: None,
                preview_center: None,
            }],
        )
        .unwrap();
    // 激活被替换版本，验证撤回后按显式选中版本刷新。
    service.activate_photo(&b).unwrap();
    let preview = service
        .sync_undo_preview_checked(Some(&batch.batch_id))
        .unwrap();
    assert_eq!(preview.batch_id, batch.batch_id);
    assert_eq!(preview.rows.len(), 3);
    assert_eq!(preview.recoverable_count, 3);
    let actions: Vec<SyncUndoActionKind> = preview.rows.iter().map(|row| row.action).collect();
    assert_eq!(
        actions,
        vec![
            SyncUndoActionKind::Replaced,
            SyncUndoActionKind::Created,
            SyncUndoActionKind::FirstSave
        ]
    );
    assert!(preview.rows[0].variant_name.is_some());
    assert!(
        service
            .sync_undo_preview_checked(Some("other-batch"))
            .is_err()
    );

    let b_credential = preview.rows[0].credential.clone();
    let result = service
        .sync_undo_execute_checked(
            Some(&batch.batch_id),
            preview.token,
            std::slice::from_ref(&b_credential),
        )
        .unwrap();
    assert_eq!(result.rows.len(), 1);
    assert!(result.rows[0].restored);
    let new_revision = result.rows[0].new_revision.unwrap();
    assert_eq!(result.remaining, 2);
    assert_eq!(result.refreshed_variant_id, b_variant);
    assert_eq!(result.refresh_error, None);
    let info = service.variant_info().unwrap();
    assert_eq!(info.variant_id, b_variant.clone().unwrap());
    assert_eq!(service.revision().unwrap(), new_revision);
    assert!((saved_exposure(&service, &b_path, b_variant.as_deref().unwrap()) - 0.2).abs() < 1e-5);
    let group = service
        .archive()
        .unwrap()
        .load_photo_set("undo-set-b")
        .unwrap()
        .unwrap();
    assert_eq!(group.members[0].variant_id, b_variant.clone().unwrap());
    assert!(
        service
            .sync_undo_execute_checked(
                Some(&batch.batch_id),
                preview.token,
                std::slice::from_ref(&b_credential),
            )
            .is_err(),
        "已消费的预查标识不能重复执行"
    );

    // 激活无档首存目标后撤回：成功后刷新回无档基线，副本被移除。
    service.activate_photo(&e).unwrap();
    let preview2 = service
        .sync_undo_preview_checked(Some(&batch.batch_id))
        .unwrap();
    assert_eq!(preview2.rows.len(), 2);
    assert!(preview2.rows.iter().all(|row| row.recoverable));
    let credentials: Vec<SyncUndoCredential> = preview2
        .rows
        .iter()
        .map(|row| row.credential.clone())
        .collect();
    let result2 = service
        .sync_undo_execute_checked(Some(&batch.batch_id), preview2.token, &credentials)
        .unwrap();
    assert_eq!(result2.rows.len(), 2);
    assert!(result2.rows.iter().all(|row| row.restored));
    assert_eq!(result2.remaining, 0);
    assert_eq!(result2.refresh_error, None);
    assert_eq!(service.sync_pending_undo().unwrap(), None);
    assert_eq!(binding_versions(&service, &c_path).len(), 1, "副本已移除");
    assert_eq!(
        binding_versions(&service, &e_path).len(),
        0,
        "无档首存恢复原片起点"
    );
    assert!((saved_exposure(&service, &b_path, b_variant.as_deref().unwrap()) - 0.2).abs() < 1e-5);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

fn binding_versions(service: &EditorService, path: &Path) -> Vec<String> {
    let binding = binding_for(path);
    service
        .archive()
        .unwrap()
        .list_variants(&binding)
        .map(|entries| entries.into_iter().map(|entry| entry.variant_id).collect())
        .unwrap_or_default()
}

#[test]
fn undo_preview_blocks_referenced_copy_and_first_save_until_repreview() {
    let root = dir("refs");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    png(&root.join("c.png"), 90);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png"), root.join("c.png")])
        .unwrap();
    let [a, b, c] = [
        photo_id(&service, 0),
        photo_id(&service, 1),
        photo_id(&service, 2),
    ];
    service.activate_photo(&b).unwrap();
    set_value(&service, "tone.contrast", 0.1);
    service.activate_photo(&a).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    let mut req = formal_request(&service, &a, &[b.clone(), c.clone()], &["exposure.ev"]);
    let b_variant = req.target_variants[0].variant_id.clone().unwrap();
    req.row_actions = vec![new_version_choice(&b, Some(b_variant.clone()))];
    let batch = apply(&service, &req);
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );
    let b_path = root.join("b.png");
    let c_path = root.join("c.png");
    let b_binding = binding_for(&b_path);
    let copy_variant = service
        .archive()
        .unwrap()
        .list_variants(&b_binding)
        .unwrap()
        .into_iter()
        .find(|entry| entry.variant_id != b_variant)
        .unwrap()
        .variant_id;
    let c_binding = binding_for(&c_path);
    service
        .archive()
        .unwrap()
        .create_photo_set(
            "undo-ref-copy",
            "引用副本",
            &PhotoSetLayout::default(),
            &[NewPhotoSetMember {
                member_id: "member-copy".into(),
                path: b_path.canonicalize().unwrap(),
                expected_sha256: Some(b_binding.sha256.clone()),
                display_name: "B".into(),
                variant_id: copy_variant.clone(),
                rel_path: None,
                preview_center: None,
            }],
        )
        .unwrap();
    let c_sha = c_binding.sha256.clone();
    service
        .archive()
        .unwrap()
        .create_photo_set(
            "undo-ref-first",
            "引用首存",
            &PhotoSetLayout::default(),
            &[NewPhotoSetMember {
                member_id: "member-first".into(),
                path: c_path.canonicalize().unwrap(),
                expected_sha256: Some(c_sha),
                display_name: "C".into(),
                variant_id: String::new(),
                rel_path: None,
                preview_center: None,
            }],
        )
        .unwrap();

    let preview = service
        .sync_undo_preview_checked(Some(&batch.batch_id))
        .unwrap();
    assert_eq!(preview.recoverable_count, 0);
    assert!(
        preview
            .rows
            .iter()
            .all(|row| row.reason.as_deref() == Some("undo.referenced"))
    );
    let copy_credential = preview
        .rows
        .iter()
        .find(|row| row.variant_id == copy_variant)
        .unwrap()
        .credential
        .clone();
    assert!(
        service
            .sync_undo_execute_checked(
                Some(&batch.batch_id),
                preview.token,
                std::slice::from_ref(&copy_credential),
            )
            .is_err(),
        "未在预查中显示为可恢复的行不能直接执行"
    );

    service.delete_photo_set("undo-ref-copy", 1).unwrap();
    service.delete_photo_set("undo-ref-first", 1).unwrap();
    assert!(
        service
            .sync_undo_execute_checked(
                Some(&batch.batch_id),
                preview.token,
                std::slice::from_ref(&copy_credential),
            )
            .is_err(),
        "先前受阻行解除后须重新预查确认"
    );
    let preview2 = service
        .sync_undo_preview_checked(Some(&batch.batch_id))
        .unwrap();
    assert_eq!(preview2.recoverable_count, 2);
    let result = service
        .sync_undo_execute_checked(
            Some(&batch.batch_id),
            preview2.token,
            std::slice::from_ref(&copy_credential),
        )
        .unwrap();
    assert!(result.rows[0].restored);
    assert_eq!(result.remaining, 1);
    service.close_archive().unwrap();

    // 部分撤回后重开：只显示剩余首存行，并可用新预查完成撤回。
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let preview3 = service
        .sync_undo_preview_checked(Some(&batch.batch_id))
        .unwrap();
    assert_eq!(preview3.rows.len(), 1);
    assert_eq!(preview3.rows[0].action, SyncUndoActionKind::FirstSave);
    assert!(preview3.rows[0].recoverable);
    let result2 = service
        .sync_undo_execute_checked(
            Some(&batch.batch_id),
            preview3.token,
            std::slice::from_ref(&preview3.rows[0].credential),
        )
        .unwrap();
    assert!(result2.rows[0].restored);
    assert_eq!(result2.remaining, 0);
    assert_eq!(service.sync_pending_undo().unwrap(), None);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn undo_preview_blocks_changes_and_execution_keeps_newly_blocked_rows() {
    let root = dir("blockers");
    let names = ["a", "b", "c", "d", "e", "f"];
    let mut paths = Vec::new();
    for (index, name) in names.iter().enumerate() {
        let path = root.join(format!("{name}.png"));
        png(&path, 20 + index as u8 * 25);
        paths.push(path);
    }
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&paths).unwrap();
    let ids: Vec<String> = (0..names.len())
        .map(|index| photo_id(&service, index))
        .collect();
    let source = ids[0].clone();
    for target in &ids[1..] {
        service.activate_photo(target).unwrap();
        set_value(&service, "tone.contrast", 0.1);
        set_value(&service, "exposure.ev", 0.2);
    }
    service.activate_photo(&source).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    let mut req = formal_request(&service, &source, &ids[1..], &["exposure.ev"]);
    req.row_actions = req
        .target_variants
        .iter()
        .map(|choice| replace_choice(&choice.photo_id, choice.variant_id.clone()))
        .collect();
    let batch = apply(&service, &req);
    assert!(
        batch
            .items
            .iter()
            .all(|item| matches!(item.outcome, SyncOutcome::Saved { .. }))
    );

    // b：撤回前再次编辑 -> 版头变化。
    service.activate_photo(&ids[1]).unwrap();
    set_value(&service, "exposure.ev", 0.9);
    flush(&service);
    // c、f 原片失联（f 在预查后失联，验证执行时重核）。
    let c_path = root.join("c.png");
    let f_path = root.join("f.png");
    std::fs::rename(&c_path, root.join("c.hidden")).unwrap();
    // d：活动草稿。
    service.activate_photo(&ids[4]).unwrap();
    let draft_token = service.begin_gesture().unwrap();
    let key = spec_for_str("exposure.ev").unwrap().key.clone();
    service
        .draft_apply(
            draft_token,
            &[EditPatch::Global {
                key: key.as_str().to_string(),
                value: ParamValue::F32(0.7),
            }],
        )
        .unwrap();
    let preview = service
        .sync_undo_preview_checked(Some(&batch.batch_id))
        .unwrap();
    let reason_of = |photo: &str| {
        preview
            .rows
            .iter()
            .find(|row| row.photo_id == photo)
            .unwrap()
            .reason
            .clone()
    };
    assert_eq!(reason_of(&ids[1]).as_deref(), Some("undo.head_changed"));
    assert_eq!(reason_of(&ids[2]).as_deref(), Some("undo.source_missing"));
    assert_eq!(reason_of(&ids[4]).as_deref(), Some("undo.active_draft"));
    assert!(reason_of(&ids[3]).is_none());
    assert!(reason_of(&ids[5]).is_none());
    let find_credential = |photo: &str| -> SyncUndoCredential {
        preview
            .rows
            .iter()
            .find(|row| row.photo_id == photo)
            .unwrap()
            .credential
            .clone()
    };
    let e_credential = find_credential(&ids[3]);
    let f_credential = find_credential(&ids[5]);
    // 预查后 f 也失联：执行时保留该行，安全行继续。
    std::fs::rename(&f_path, root.join("f.hidden")).unwrap();
    let result = service
        .sync_undo_execute_checked(
            Some(&batch.batch_id),
            preview.token,
            &[e_credential, f_credential.clone()],
        )
        .unwrap();
    assert!(result.rows[0].restored);
    assert_eq!(result.rows[0].credential.photo_id, ids[3]);
    assert!(!result.rows[1].restored);
    assert_eq!(
        result.rows[1].reason.as_deref(),
        Some("undo.source_missing")
    );
    assert_eq!(result.remaining, 4);

    // 解除 c、f 与草稿障碍后重新预查：安全行继续被撤回；b 的后续编辑仍保留。
    std::fs::rename(root.join("c.hidden"), &c_path).unwrap();
    std::fs::rename(root.join("f.hidden"), &f_path).unwrap();
    assert_eq!(
        saved_exposure(
            &service,
            &f_path,
            req.target_variants[4].variant_id.as_deref().unwrap()
        ),
        0.5,
        "执行时受阻的行保持写入状态"
    );
    service.draft_cancel(draft_token).unwrap();
    let preview2 = service
        .sync_undo_preview_checked(Some(&batch.batch_id))
        .unwrap();
    let row_b = preview2
        .rows
        .iter()
        .find(|row| row.photo_id == ids[1])
        .unwrap();
    assert_eq!(row_b.reason.as_deref(), Some("undo.head_changed"));
    let selected: Vec<SyncUndoCredential> = preview2
        .rows
        .iter()
        .filter(|row| row.photo_id != ids[1])
        .map(|row| row.credential.clone())
        .collect();
    assert_eq!(
        selected.len(),
        3,
        "e 已撤回，只剩 b、c、d、f；b 后续编辑保留"
    );
    let result2 = service
        .sync_undo_execute_checked(Some(&batch.batch_id), preview2.token, &selected)
        .unwrap();
    assert!(result2.rows.iter().all(|row| row.restored));
    assert_eq!(result2.remaining, 1, "后续编辑的行被保留");
    assert!(
        (saved_exposure(
            &service,
            &root.join("b.png"),
            req.target_variants[0].variant_id.as_deref().unwrap()
        ) - 0.9)
            .abs()
            < 1e-5
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn undo_preview_requires_reconfirm_after_retry_adds_rows_and_all_skipped_has_none() {
    let root = dir("retry");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
    png(&root.join("c.png"), 90);
    png(&root.join("d.png"), 120);
    let service = Arc::new(EditorService::new());
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[
            root.join("a.png"),
            root.join("b.png"),
            root.join("c.png"),
            root.join("d.png"),
        ])
        .unwrap();
    let [a, b, c, d] = [
        photo_id(&service, 0),
        photo_id(&service, 1),
        photo_id(&service, 2),
        photo_id(&service, 3),
    ];
    for target in [&b, &c] {
        service.activate_photo(target).unwrap();
        set_value(&service, "tone.contrast", 0.1);
    }
    service.activate_photo(&d).unwrap();
    set_value(&service, "tone.contrast", 0.1);
    set_value(&service, "exposure.ev", 0.2);
    service.activate_photo(&a).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    let req = formal_request(&service, &a, &[b.clone(), c.clone()], &["exposure.ev"]);
    let preview = service.sync_preview(&req, &[]).unwrap();
    let job_id = Arc::new(AtomicU64::new(0));
    let processed = Arc::new(Mutex::new(0_usize));
    let hook_service = Arc::clone(&service);
    let hook_job = Arc::clone(&job_id);
    let hook_processed = Arc::clone(&processed);
    service.set_sync_row_hook_for_test(Some(Arc::new(move || {
        let mut count = hook_processed.lock().unwrap();
        *count += 1;
        if *count == 1 {
            drop(count);
            let _ = hook_service.sync_stop(hook_job.load(Ordering::SeqCst));
        }
    })));
    let receipt = service.sync_confirm(preview.token, None).unwrap();
    job_id.store(receipt.job_id.unwrap(), Ordering::SeqCst);
    let first = service.sync_drive(receipt.job_id.unwrap()).unwrap();
    service.set_sync_row_hook_for_test(None);
    assert!(first.stopped);
    assert!(matches!(first.items[0].outcome, SyncOutcome::Saved { .. }));
    assert_eq!(first.items[1].outcome, SyncOutcome::NotRun);

    let undo_before = service
        .sync_undo_preview_checked(Some(&first.batch_id))
        .unwrap();
    assert_eq!(undo_before.rows.len(), 1);
    let old_credential = undo_before.rows[0].credential.clone();
    // 同批重试追加行后，原预查标识失效，须重新核对确认。
    let retried = service.sync_retry_unfinished().unwrap();
    assert!(matches!(
        retried.items[1].outcome,
        SyncOutcome::Saved { .. }
    ));
    assert!(
        service
            .sync_undo_execute_checked(
                Some(&first.batch_id),
                undo_before.token,
                std::slice::from_ref(&old_credential),
            )
            .is_err(),
        "同批重试追加行后旧预查须失效"
    );
    let undo_after = service
        .sync_undo_preview_checked(Some(&first.batch_id))
        .unwrap();
    assert_eq!(undo_after.rows.len(), 2);
    let all: Vec<SyncUndoCredential> = undo_after
        .rows
        .iter()
        .map(|row| row.credential.clone())
        .collect();
    let done = service
        .sync_undo_execute_checked(Some(&first.batch_id), undo_after.token, &all)
        .unwrap();
    assert_eq!(done.rows.len(), 2);
    assert!(done.rows.iter().all(|row| row.restored));
    assert_eq!(done.remaining, 0);

    // 全跳过批次不产生撤回凭据。
    let mut skipped_req = formal_request(&service, &a, std::slice::from_ref(&d), &["exposure.ev"]);
    skipped_req.row_actions = vec![replace_choice(
        &d,
        skipped_req.target_variants[0].variant_id.clone(),
    )];
    // 用默认冲突跳过：清空行策略。
    skipped_req.row_actions.clear();
    let skipped = apply(&service, &skipped_req);
    assert_eq!(
        skipped.items[0].outcome,
        SyncOutcome::Skipped {
            reason: "sync.ordinary_conflict"
        }
    );
    assert_eq!(service.sync_pending_undo().unwrap(), None);
    assert!(service.sync_undo_preview_checked(None).is_err());
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn lost_write_receipt_is_recoverable_from_archive_credentials() {
    let root = dir("lost-receipt");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 70);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    service.activate_photo(&b).unwrap();
    set_value(&service, "tone.contrast", 0.1);
    service.activate_photo(&a).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    let mut req = formal_request(&service, &a, std::slice::from_ref(&b), &["exposure.ev"]);
    let variant = req.target_variants[0].variant_id.clone();
    req.row_actions = vec![replace_choice(&b, variant)];
    let job = service.sync_begin(req).unwrap();
    // 模拟写入后回执丢失：丢弃同步驱动返回值，只按档库凭据恢复。
    drop(service.sync_drive(job.id).unwrap());
    let batch_id = service.sync_pending_undo().unwrap().unwrap();
    let preview = service.sync_undo_preview_checked(Some(&batch_id)).unwrap();
    assert_eq!(preview.rows.len(), 1);
    assert!(preview.rows[0].recoverable);
    let result = service
        .sync_undo_execute_checked(
            Some(&batch_id),
            preview.token,
            std::slice::from_ref(&preview.rows[0].credential),
        )
        .unwrap();
    assert!(result.rows[0].restored);
    assert_eq!(result.remaining, 0);
    assert_eq!(service.sync_pending_undo().unwrap(), None);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}
