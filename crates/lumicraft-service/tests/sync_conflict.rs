//! V4-10/9 · 普通项目冲突、同类蒙版冲突、另建版本落点与无档/无变化历史边界。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    AutoRegionKind, AutoSelectKind, BlendOp, ComponentGeometry, CoverageRect, CurveChannel,
    CurveInterpolation, CurvePoint, EdgeAdjust, ManualMask, MaskComponent, ParamSet, ParamValue,
    SourceKind, ToneCurve, spec_for_str,
};
use lumicraft_service::archive::{NewPhotoSetMember, PhotoSetLayout, SourceBinding};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::sync::{
    SyncMaskChoice, SyncPrecheckRequest, SyncRowChoice, SyncRowConflictAction,
    SyncSourceConfirmation, SyncTargetChoice, SyncTargetExpectation,
};
use lumicraft_service::{EditPatch, EditorService, ServiceError, SyncOutcome, SyncRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v410-conflict-{tag}-{}-{n}",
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

#[derive(Debug)]
struct SyntheticAuto;

impl AutoProvider for SyntheticAuto {
    fn version(&self) -> String {
        "synthetic-conflict-auto-1".to_string()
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

fn apply_curve(service: &EditorService) {
    let curve = ToneCurve {
        interpolation: CurveInterpolation::Linear,
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2700 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Curve {
                channel: CurveChannel::Rgb,
                curve: Some(curve),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
}

fn attach_mask(service: &EditorService, name: &str, exposure: f32) {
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
            ParamValue::F32(exposure),
            SourceKind::Ordinary,
        )
        .unwrap();
    let mask = ManualMask {
        id: 1,
        name: name.into(),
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

fn setup_mixed(service: &EditorService, a: &str, b: &str) {
    service.activate_photo(a).unwrap();
    set_value(service, "exposure.ev", 0.5);
    apply_curve(service);
    set_value(service, "tone.contrast", 0.4);
    attach_mask(service, "来源蒙版", 0.6);
    flush(service);
    service.activate_photo(b).unwrap();
    set_value(service, "exposure.ev", 0.15);
    attach_mask(service, "目标蒙版", -0.2);
    flush(service);
    service.activate_photo(a).unwrap();
    flush(service);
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
        keys: keys
            .iter()
            .filter(|key| !key.starts_with("light."))
            .map(|key| (*key).to_string())
            .collect(),
        source_variant_id: service.variant_info().map(|v| v.variant_id),
        source_confirmation: Some(source_confirmation(service, source)),
        target_variants,
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: keys
            .iter()
            .filter(|key| key.starts_with("light."))
            .map(|key| (*key).to_string())
            .collect(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids,
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn doc_for(
    service: &EditorService,
    path: &Path,
    variant_id: Option<&str>,
) -> lumicraft_service::archive::StoredRecord {
    let bytes = std::fs::read(path).unwrap();
    let verified =
        lumicraft_io::VerifiedBytes::establish(lumicraft_io::ReadOnlyInput::from_bytes(bytes));
    let binding = SourceBinding::new(path.canonicalize().unwrap(), verified.identity().as_hex());
    let lumicraft_service::archive::Lookup::Matched(record) = service
        .archive()
        .unwrap()
        .lookup_variant(
            &binding,
            variant_id,
            lumicraft_core::SourceKind::Ordinary,
            (64, 48),
            true,
        )
        .unwrap()
    else {
        panic!("expected saved document");
    };
    record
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

fn row_choice(
    photo: &str,
    variant: Option<String>,
    action: SyncRowConflictAction,
) -> SyncRowChoice {
    SyncRowChoice {
        photo_id: photo.to_string(),
        variant_id: variant,
        action,
    }
}

fn json(value: impl serde::Serialize) -> serde_json::Value {
    serde_json::to_value(value).unwrap()
}

fn impact<'a>(row: &'a serde_json::Value, key: &str) -> &'a serde_json::Value {
    row["impact"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["key"] == key)
        .unwrap()
}

fn choices(value: serde_json::Value) -> Vec<SyncMaskChoice> {
    serde_json::from_value(value).unwrap()
}

fn apply(
    service: &EditorService,
    preview: &lumicraft_service::sync::SyncPreview,
) -> lumicraft_service::SyncBatch {
    let job = service.sync_begin_preview(preview.token).unwrap();
    service.sync_drive(job.id).unwrap()
}

#[test]
fn mixed_conflict_defaults_to_row_skip_without_writes_or_history() {
    let root = dir("default");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 70);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    setup_mixed(&service, &a, &b);
    let b_path = root.join("b.png");
    let baseline = doc_for(&service, &b_path, None);
    let steps = history_steps(&service, &baseline.variant_id);
    let req = formal_request(
        &service,
        &a,
        std::slice::from_ref(&b),
        &["exposure.ev", "light.curve.rgb"],
        vec![1],
    );
    let preview = service.sync_preview(&req, &[]).unwrap();
    let value = json(&preview);
    let row = &value["rows"][0];
    assert_eq!(row["changed"], false);
    assert_eq!(row["reason"], "sync.ordinary_conflict");
    assert_eq!(row["newVersion"], false);
    assert_eq!(impact(row, "exposure.ev")["status"], "replace");
    assert_eq!(impact(row, "light.curve.rgb")["status"], "add");
    let batch = apply(&service, &preview);
    assert_eq!(
        batch.items[0].outcome,
        SyncOutcome::Skipped {
            reason: "sync.ordinary_conflict"
        }
    );
    let saved = doc_for(&service, &b_path, Some(&baseline.variant_id));
    assert_eq!(saved.revision_token, baseline.revision_token);
    assert_eq!(saved.document, baseline.document);
    assert_eq!(history_steps(&service, &baseline.variant_id), steps);
    assert_eq!(
        service
            .archive()
            .unwrap()
            .list_variants(&baseline_binding(&service, &b_path))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        service.sync_pending_undo().unwrap(),
        None,
        "全跳过不产生撤回批次"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

fn baseline_binding(service: &EditorService, path: &Path) -> SourceBinding {
    let bytes = std::fs::read(path).unwrap();
    let verified =
        lumicraft_io::VerifiedBytes::establish(lumicraft_io::ReadOnlyInput::from_bytes(bytes));
    let _ = service;
    SourceBinding::new(path.canonicalize().unwrap(), verified.identity().as_hex())
}

#[test]
fn explicit_replace_applies_selected_items_but_keeps_unconfirmed_mask_and_unselected_items() {
    let root = dir("replace");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 70);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    setup_mixed(&service, &a, &b);
    let b_path = root.join("b.png");
    let baseline = doc_for(&service, &b_path, None);
    let mut req = formal_request(
        &service,
        &a,
        std::slice::from_ref(&b),
        &["exposure.ev", "light.curve.rgb"],
        vec![1],
    );
    let variant_id = req.target_variants[0].variant_id.clone();
    req.row_actions = vec![row_choice(
        &b,
        variant_id.clone(),
        SyncRowConflictAction::Replace,
    )];
    let preview = service.sync_preview(&req, &[]).unwrap();
    let value = json(&preview);
    let row = &value["rows"][0];
    assert_eq!(row["changed"], true);
    assert_eq!(row["newVersion"], false);
    assert_eq!(row["masks"][0]["action"], "skipped");
    assert_eq!(row["masks"][0]["reason"], "sync.mask_conflict");
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    let result_saved = batch.items[0].saved.as_ref().expect("成功行带实际落盘版本");
    assert_eq!(result_saved.variant_id, baseline.variant_id);
    assert_eq!(result_saved.action, "replaced");
    assert!(
        batch.items[0]
            .applied
            .iter()
            .any(|item| item.key == "exposure.ev" && item.status == "replace")
    );
    assert!(
        batch.items[0]
            .applied
            .iter()
            .any(|item| item.key == "light.curve.rgb" && item.status == "add")
    );
    let saved = doc_for(&service, &b_path, None);
    assert_eq!(saved.variant_id, baseline.variant_id, "替换留在原版本");
    assert_ne!(saved.revision_token, baseline.revision_token);
    let exposure_key = spec_for_str("exposure.ev").unwrap().key.clone();
    let contrast_key = spec_for_str("tone.contrast").unwrap().key.clone();
    assert!((saved.document.global.f32(&exposure_key) - 0.5).abs() < 1e-5);
    assert!(
        !saved.document.global.contains(&contrast_key),
        "未选中的来源项目不得应用"
    );
    assert!(
        saved
            .document
            .curves
            .rgb
            .as_ref()
            .is_some_and(|curve| !curve.is_identity()),
        "同行可新增项随明确替换一起应用"
    );
    let masks = saved.document.manual_masks.unwrap().masks;
    assert_eq!(masks.len(), 1);
    assert_eq!(masks[0].name, "目标蒙版", "未确认的蒙版冲突保持默认跳过");
    assert!(
        (masks[0].param("exposure.ev") + 0.2_f32).abs() < 1e-6,
        "目标既有蒙版参数保留"
    );
    assert_eq!(
        service
            .archive()
            .unwrap()
            .list_variants(&baseline_binding(&service, &b_path))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        service.sync_pending_undo().unwrap().as_deref(),
        Some(batch.batch_id.as_str())
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn new_version_applies_ordinary_items_keeps_original_pointer_mask_and_group_reference() {
    let root = dir("new-version");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 70);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    setup_mixed(&service, &a, &b);
    let b_path = root.join("b.png");
    let baseline = doc_for(&service, &b_path, None);
    let binding = baseline_binding(&service, &b_path);
    service
        .archive()
        .unwrap()
        .create_photo_set(
            "conflict-set",
            "冲突组",
            &PhotoSetLayout {
                per_page: 4,
                aspect_mode: "original".into(),
                target_ratio: "1:1".into(),
                preview_mode: "pages".into(),
            },
            &[NewPhotoSetMember {
                member_id: "photo-b".into(),
                path: b_path.canonicalize().unwrap(),
                expected_sha256: Some(binding.sha256.clone()),
                display_name: "B".into(),
                variant_id: baseline.variant_id.clone(),
                rel_path: None,
                preview_center: None,
            }],
        )
        .unwrap();
    let set_id = "conflict-set";

    let mut req = formal_request(
        &service,
        &a,
        std::slice::from_ref(&b),
        &["exposure.ev", "light.curve.rgb"],
        vec![1],
    );
    let variant_id = req.target_variants[0].variant_id.clone();
    req.row_actions = vec![row_choice(
        &b,
        variant_id.clone(),
        SyncRowConflictAction::NewVersion,
    )];
    let preview = service.sync_preview(&req, &[]).unwrap();
    let value = json(&preview);
    let row = &value["rows"][0];
    assert_eq!(row["changed"], true);
    assert_eq!(row["newVersion"], true);
    assert_eq!(row["masks"][0]["action"], "skipped");
    assert_eq!(row["masks"][0]["reason"], "sync.mask_conflict");
    let batch = apply(&service, &preview);
    assert_eq!(batch.items[0].outcome, SyncOutcome::Saved { revision: 1 });
    let result_saved = batch.items[0].saved.as_ref().expect("另建版本返回实际副本");
    assert_eq!(result_saved.action, "newVersion");
    assert_eq!(result_saved.revision, 1);
    assert!(result_saved.variant_name.starts_with("同步副本"));

    let original = doc_for(&service, &b_path, Some(&baseline.variant_id));
    assert_eq!(original.revision_token, baseline.revision_token);
    assert_eq!(original.document, baseline.document, "原版本保持原样");
    let variants = service.archive().unwrap().list_variants(&binding).unwrap();
    assert_eq!(
        result_saved.variant_id,
        variants
            .iter()
            .find(|entry| !entry.current)
            .unwrap()
            .variant_id
    );
    assert_eq!(variants.len(), 2);
    let original_entry = variants
        .iter()
        .find(|entry| entry.variant_id == baseline.variant_id)
        .unwrap();
    assert!(original_entry.current, "当前指针仍指向原版本");
    let copy = variants
        .iter()
        .find(|entry| entry.variant_id != baseline.variant_id)
        .unwrap();
    assert!(copy.name.starts_with("同步副本"));
    assert_eq!(copy.revision, 1);
    let saved = doc_for(&service, &b_path, Some(&copy.variant_id));
    let exposure_key = spec_for_str("exposure.ev").unwrap().key.clone();
    let contrast_key = spec_for_str("tone.contrast").unwrap().key.clone();
    assert!((saved.document.global.f32(&exposure_key) - 0.5).abs() < 1e-5);
    assert!(!saved.document.global.contains(&contrast_key));
    assert!(
        saved
            .document
            .curves
            .rgb
            .as_ref()
            .is_some_and(|curve| !curve.is_identity())
    );
    let masks = saved.document.manual_masks.unwrap().masks;
    assert_eq!(masks.len(), 1);
    assert_eq!(masks[0].name, "目标蒙版", "另建版本不自动替换未确认的蒙版");
    assert!((masks[0].param("exposure.ev") + 0.2_f32).abs() < 1e-6);

    let group = service
        .archive()
        .unwrap()
        .load_photo_set(set_id)
        .unwrap()
        .unwrap();
    assert_eq!(
        group.members[0].variant_id, baseline.variant_id,
        "组图引用保持原版本"
    );
    let pre = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: service.workspace_snapshot().unwrap().id,
            target_ids: vec![b.clone()],
        })
        .unwrap();
    assert_eq!(
        pre.rows[0].current_variant_id.as_deref(),
        Some(baseline.variant_id.as_str())
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn new_version_with_explicit_mask_replace_confirms_both_into_copy_only() {
    let root = dir("new-version-mask");
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 70);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto))
        .unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    setup_mixed(&service, &a, &b);
    let b_path = root.join("b.png");
    let baseline = doc_for(&service, &b_path, None);
    let binding = baseline_binding(&service, &b_path);
    let mut req = formal_request(
        &service,
        &a,
        std::slice::from_ref(&b),
        &["exposure.ev", "light.curve.rgb"],
        vec![1],
    );
    let variant_id = req.target_variants[0].variant_id.clone();
    req.row_actions = vec![row_choice(
        &b,
        variant_id,
        SyncRowConflictAction::NewVersion,
    )];
    let mask_choices = choices(serde_json::json!([
        {"photoId": b, "sourceMaskId": 1, "action": "replace", "targetMaskId": 1}
    ]));
    let preview = service.sync_preview(&req, &mask_choices).unwrap();
    let value = json(&preview);
    assert_eq!(value["rows"][0]["newVersion"], true);
    assert_eq!(value["rows"][0]["masks"][0]["action"], "replace");
    let batch = apply(&service, &preview);
    assert_eq!(batch.items[0].outcome, SyncOutcome::Saved { revision: 1 });
    let variants = service.archive().unwrap().list_variants(&binding).unwrap();
    let copy = variants
        .iter()
        .find(|entry| entry.variant_id != baseline.variant_id)
        .unwrap();
    let saved = doc_for(&service, &b_path, Some(&copy.variant_id));
    let masks = saved.document.manual_masks.unwrap().masks;
    assert_eq!(masks[0].name, "目标蒙版");
    assert!((masks[0].param("exposure.ev") - 0.6_f32).abs() < 1e-6);
    let original = doc_for(&service, &b_path, Some(&baseline.variant_id));
    assert_eq!(original.revision_token, baseline.revision_token);
    assert!(
        (original.document.manual_masks.unwrap().masks[0].param("exposure.ev") + 0.2_f32).abs()
            < 1e-6
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn no_record_first_save_once_and_unchanged_or_unavailable_rows_leave_no_history() {
    let root = dir("history");
    for (name, base) in [("a.png", 20), ("b.png", 70), ("c.png", 110), ("d.png", 150)] {
        png(&root.join(name), base);
    }
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[
            root.join("a.png"),
            root.join("b.png"),
            root.join("c.png"),
            root.join("d.png"),
        ])
        .unwrap();
    let a = photo_id(&service, 0);
    let b = photo_id(&service, 1);
    let c = photo_id(&service, 2);
    let d = photo_id(&service, 3);
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    service.activate_photo(&c).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    service.activate_photo(&d).unwrap();
    set_value(&service, "exposure.ev", 0.5);
    flush(&service);
    service.activate_photo(&a).unwrap();
    flush(&service);
    let c_before = doc_for(&service, &root.join("c.png"), None);
    let c_steps = history_steps(&service, &c_before.variant_id);
    let mut req = formal_request(
        &service,
        &a,
        &[b.clone(), c.clone(), d.clone()],
        &["exposure.ev"],
        Vec::new(),
    );
    req.row_actions = vec![row_choice(&b, None, SyncRowConflictAction::NewVersion)];
    // 预查后原片被替换：失联目标不写入也不留历史。
    png(&root.join("d.png"), 180);
    let preview = service.sync_preview(&req, &[]).unwrap();
    let value = json(&preview);
    let rows = value["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["changed"], true);
    assert_eq!(rows[0]["newVersion"], false, "无档行不产生额外副本标记");
    assert_eq!(rows[1]["changed"], false);
    assert_eq!(rows[2]["changed"], false);
    assert_eq!(rows[2]["reason"], "sync.target_changed");
    let batch = apply(&service, &preview);
    assert!(matches!(
        batch.items[0].outcome,
        SyncOutcome::Saved { revision: 1 }
    ));
    assert_eq!(batch.items[1].outcome, SyncOutcome::Unchanged);
    assert_eq!(
        batch.items[2].outcome,
        SyncOutcome::Skipped {
            reason: "sync.target_changed"
        }
    );
    let first_saved = batch.items[0].saved.as_ref().expect("无档首存带实际版本");
    assert_eq!(first_saved.action, "firstSave");
    assert_eq!(first_saved.revision, 1);
    assert_eq!(
        batch.items[0]
            .applied
            .iter()
            .filter(|item| item.key == "exposure.ev")
            .count(),
        1
    );
    assert!(batch.items[1].saved.is_none());
    assert_eq!(batch.items[2].next_step, Some("reopen"));
    assert!(batch.items[2].saved.is_none());

    let b_binding = baseline_binding(&service, &root.join("b.png"));
    let b_variants = service
        .archive()
        .unwrap()
        .list_variants(&b_binding)
        .unwrap();
    assert_eq!(b_variants.len(), 1, "无档有效行只首次保存一版");
    assert_eq!(history_steps(&service, &b_variants[0].variant_id), 1);
    let c_after = doc_for(&service, &root.join("c.png"), None);
    assert_eq!(c_after.revision_token, c_before.revision_token);
    assert_eq!(history_steps(&service, &c_before.variant_id), c_steps);
    let (undo, blocked) = service.sync_undo_checked(None).unwrap();
    assert_eq!(blocked.len(), 0);
    assert_eq!(undo.entries.len(), 1);
    assert_eq!(undo.entries[0].photo_id, b);
    assert!(matches!(
        undo.entries[0].action,
        lumicraft_service::archive::UndoAction::NoRecordFirst { .. }
    ));
    assert!(
        !undo
            .entries
            .iter()
            .any(|entry| entry.photo_id == c || entry.photo_id == d)
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}
