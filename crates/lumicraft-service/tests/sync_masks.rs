//! V3-14/4.2/4.3 · 同步时在目标上按参考意图重新识别并建蒙版。
//! 源有自动蒙版，目标无同类；注入合成 provider，跑同步后在目标档库读到自动蒙版。
//! 验证不传轮廓/笔迹：目标覆盖来自 provider 在目标显影输入上的新识别。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{AutoRegionKind, AutoSelectKind, CoverageRect};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::sync::{
    SyncPrecheckRequest, SyncSourceConfirmation, SyncTargetChoice, SyncTargetExpectation,
};
use lumicraft_service::{EditorService, ServiceError, SyncOutcome, SyncRequest};

fn dir(tag: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lc-v314-syncmask-{tag}-{nanos}"));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn png(path: &Path, base: u8) {
    let img = RgbaImage::from_fn(64, 48, |x, y| {
        image::Rgba([base + x as u8, 50 + y as u8, 70, 255])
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
        "synthetic-sync-auto-1".to_string()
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

fn attach_subject(service: &EditorService, exposure: f32, names: &[&str]) {
    use lumicraft_core::{
        BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, MaskComponent, ParamSet, ParamValue,
        SourceKind, spec_for_str,
    };
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let reference = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, None)
        .unwrap();
    let masks = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut params = ParamSet::new();
            params
                .insert(
                    &spec_for_str("exposure.ev").unwrap().key,
                    ParamValue::F32(exposure),
                    SourceKind::Ordinary,
                )
                .unwrap();
            ManualMask {
                id: (index + 1) as u32,
                name: (*name).into(),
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
            }
        })
        .collect();
    service
        .set_manual_masks(Some(lumicraft_core::ManualMaskSegment::new(masks)))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
}

fn fixture(tag: &str) -> (PathBuf, EditorService, String, String) {
    let root = dir(tag);
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 60);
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
    (root, service, a, b)
}

fn request(service: &EditorService, a: &str, b: &str) -> SyncRequest {
    let workspace_id = service.workspace_snapshot().unwrap().id;
    let pre = service
        .sync_precheck(&SyncPrecheckRequest {
            workspace_id: workspace_id.clone(),
            target_ids: vec![b.into()],
        })
        .unwrap();
    let row = &pre.rows[0];
    let header = row.variants.iter().find(|variant| variant.current);
    let source = service.variant_info().unwrap();
    SyncRequest {
        workspace_id,
        source_photo_id: a.into(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![b.into()],
        keys: Vec::new(),
        source_variant_id: Some(source.variant_id.clone()),
        source_confirmation: Some(SyncSourceConfirmation {
            saved_reference: false,
            source_photo_id: a.into(),
            binding_sha256: service.current_binding().unwrap().sha256,
            activation_id: service.activation_id(),
            edit_context: service.edit_context().unwrap(),
            no_record: false,
            variant_id: Some(source.variant_id),
            revision: Some(source.revision),
            revision_token: Some(source.revision_token),
        }),
        target_variants: vec![SyncTargetChoice {
            photo_id: b.into(),
            variant_id: header.map(|header| header.variant_id.clone()),
            expected_revision: None,
            expectation: Some(header.map_or(SyncTargetExpectation::NoRecord, |header| {
                SyncTargetExpectation::Exact {
                    variant_id: header.variant_id.clone(),
                    revision: header.revision,
                    revision_token: header.revision_token.clone(),
                }
            })),
            binding_sha256: row.binding_sha256.clone(),
        }],
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: vec![1],
        creative_keys: Vec::new(),
        portrait_keys: Vec::new(),
        portrait_targets: Vec::new(),
        row_actions: Vec::new(),
    }
}

fn preview_json(
    service: &EditorService,
    request: &SyncRequest,
    choices: serde_json::Value,
) -> serde_json::Value {
    let choices: Vec<lumicraft_service::sync::SyncMaskChoice> =
        serde_json::from_value(choices).unwrap();
    serde_json::to_value(service.sync_preview(request, &choices).unwrap()).unwrap()
}

fn apply(service: &EditorService, preview: &serde_json::Value) -> lumicraft_service::SyncBatch {
    let job = service
        .sync_begin_preview(preview["token"].as_u64().unwrap())
        .unwrap();
    service.sync_drive(job.id).unwrap()
}

fn doc_for(
    service: &EditorService,
    path: &Path,
    variant_id: Option<&str>,
) -> lumicraft_service::archive::StoredRecord {
    let bytes = std::fs::read(path).unwrap();
    let verified =
        lumicraft_io::VerifiedBytes::establish(lumicraft_io::ReadOnlyInput::from_bytes(bytes));
    let binding = lumicraft_service::archive::SourceBinding::new(
        path.canonicalize().unwrap(),
        verified.identity().as_hex(),
    );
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

#[derive(Debug)]
struct SyncDepth;

impl lumicraft_service::depth::DepthProvider for SyncDepth {
    fn version(&self) -> String {
        "sync-three-bands".into()
    }

    fn estimate(&self, _: &ProxyImage) -> Result<lumicraft_service::depth::RawDepth, ServiceError> {
        use lumicraft_service::depth::{DEPTH_H, DEPTH_W, RawDepth};
        let count = (DEPTH_W * DEPTH_H) as usize;
        let depth = (0..count)
            .map(|index| {
                let col = index % DEPTH_W as usize;
                if col < DEPTH_W as usize / 3 {
                    0.15
                } else if col < DEPTH_W as usize * 2 / 3 {
                    0.45
                } else {
                    0.9
                }
            })
            .collect();
        Ok(RawDepth {
            depth,
            valid: vec![true; count],
            width: DEPTH_W,
            height: DEPTH_H,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: DEPTH_W,
                y1: DEPTH_H,
            },
            p02: 0.15,
            p98: 0.9,
        })
    }
}

#[test]
fn sync_depth_uses_target_points_and_freezes_shown_coverage() {
    let (root, service, a, b) = fixture("target-depth");
    service
        .set_depth_provider_for_test(Arc::new(SyncDepth))
        .unwrap();
    attach_subject(&service, 0.9, &["深度"]);
    let mut segment = service.document().unwrap().manual_masks.unwrap();
    let depth = service.request_depth_band().unwrap();
    let source = service
        .confirm_depth_range_candidate(
            lumicraft_core::DepthBandRule {
                low: 0.8,
                high: 1.0,
                soft_low: 0.0,
                soft_high: 0.0,
            },
            Some(&depth.key),
        )
        .unwrap();
    segment.masks[0].components[0].geometry = lumicraft_core::ComponentGeometry::Automatic {
        object_id: source.object_id.clone(),
        develop_prefix: source.develop_prefix,
        selection: AutoSelectKind::Depth,
        person_id: String::new(),
        rule: String::new(),
        rule_version: 1,
    };
    service.set_manual_masks(Some(segment)).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(3));
    let req = request(&service, &a, &b);
    let baseline = preview_json(&service, &req, serde_json::json!([]));
    assert_eq!(baseline["rows"][0]["masks"][0]["needs"][0]["points"], 2);
    assert!(baseline["rows"][0]["selectionPng"].is_string());
    assert_eq!(baseline["rows"][0]["changed"], false);
    let chosen = preview_json(
        &service,
        &req,
        serde_json::json!([{
            "photoId": b, "rowId": 0, "sourceMaskId": 1, "action": "default",
            "picks": [{ "component": 0, "points": [[0.48,0.54],[0.17,0.49]] }],
        }]),
    );
    assert_eq!(chosen["rows"][0]["changed"], true, "{chosen}");
    assert!(chosen["rows"][0]["masks"][0]["coveragePng"].is_string());
    assert_ne!(
        chosen["rows"][0]["beforePng"],
        chosen["rows"][0]["afterPng"]
    );
    assert!(matches!(
        apply(&service, &chosen).items[0].outcome,
        SyncOutcome::Saved { .. }
    ));
    let target = doc_for(&service, &root.join("b.png"), None);
    let lumicraft_core::ComponentGeometry::Automatic {
        object_id,
        selection,
        ..
    } = &target.document.manual_masks.unwrap().masks[0].components[0].geometry
    else {
        panic!("missing staged range");
    };
    assert_eq!(*selection, AutoSelectKind::Depth);
    assert_ne!(object_id, &source.object_id);
    let stored = service
        .archive()
        .unwrap()
        .load_range_object(object_id)
        .unwrap()
        .unwrap();
    assert!((stored.samples[10] - 0.5).abs() < 1e-6);
    assert_eq!(stored.samples[stored.reference.width as usize - 10], 0.0);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn sync_recognizes_new_mask_on_target() {
    let (root, service, a, b) = fixture("recognize");
    attach_subject(&service, 1.0, &["参考主体"]);
    let req = request(&service, &a, &b);
    let before = service.archive().unwrap().record_count().unwrap();
    let preview = preview_json(&service, &req, serde_json::json!([]));
    assert_eq!(preview["rows"][0]["masks"][0]["action"], "add");
    assert_ne!(
        preview["rows"][0]["beforePng"],
        preview["rows"][0]["afterPng"]
    );
    assert_eq!(service.archive().unwrap().record_count().unwrap(), before);
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    service.activate_photo(&b).unwrap();
    let document = service.document().unwrap();
    assert_eq!(document.manual_masks.unwrap().masks[0].name, "参考主体");
    let decoded =
        lumicraft_service::preset::base64_decode(preview["rows"][0]["afterPng"].as_str().unwrap())
            .unwrap();
    let exported = service.export_preview(true).unwrap();
    assert_eq!(
        image::load_from_memory(&decoded)
            .unwrap()
            .into_rgba8()
            .as_raw(),
        &exported.rgba
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn existing_masks_require_explicit_choice_and_copy_keeps_current_version() {
    let (root, service, a, b) = fixture("copy");
    let b_path = root.join("b.png");
    service.activate_photo(&b).unwrap();
    attach_subject(&service, 0.2, &["保留一", "保留二"]);
    let cube = root.join("fixture.cube");
    std::fs::write(
        &cube,
        "LUT_3D_SIZE 2\n0 0 0\n0.8 0 0\n0 1 0\n0.8 1 0\n0 0 1\n0.8 0 1\n0 1 1\n0.8 1 1\n",
    )
    .unwrap();
    let lut = service
        .lut_library()
        .unwrap()
        .import(&cube, "fixture")
        .unwrap();
    let lut = lumicraft_core::LocalLutRef::new(
        lut.asset.content_sha256,
        lumicraft_core::LOCAL_LUT_INTERPRETATION,
        60,
    )
    .unwrap()
    .with_mask(2);
    service.apply_lut_patch(&lut).unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let baseline = doc_for(&service, &b_path, None);
    service
        .archive()
        .unwrap()
        .create_photo_set(
            "copy-fixture-set",
            "同步夹具",
            &lumicraft_service::archive::PhotoSetLayout {
                per_page: 4,
                aspect_mode: "original".into(),
                target_ratio: "1:1".into(),
                preview_mode: "pages".into(),
            },
            &[lumicraft_service::archive::NewPhotoSetMember {
                member_id: "photo-b".into(),
                path: b_path.canonicalize().unwrap(),
                expected_sha256: Some(service.current_binding().unwrap().sha256),
                display_name: "B".into(),
                variant_id: baseline.variant_id.clone(),
                rel_path: None,
                preview_center: None,
            }],
        )
        .unwrap();
    service.activate_photo(&a).unwrap();
    attach_subject(&service, 1.0, &["同步主体"]);
    service
        .set_param("tone.contrast", lumicraft_service::ParamValue::F32(0.3))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let mut req = request(&service, &a, &b);
    let preview = preview_json(&service, &req, serde_json::json!([]));
    assert_eq!(preview["rows"][0]["changed"], false);
    assert_eq!(
        preview["rows"][0]["masks"][0]["reason"],
        "sync.mask_conflict"
    );
    assert_eq!(
        preview["rows"][0]["masks"][0]["replacements"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(preview["rows"][0]["masks"][0]["canCreateVersion"], true);

    req.keys.push("tone.contrast".into());
    let preview = preview_json(
        &service,
        &req,
        serde_json::json!([
            {"photoId": b, "sourceMaskId": 1, "action": "newVersion"}
        ]),
    );
    assert_eq!(preview["rows"][0]["newVersion"], true);
    assert_ne!(
        preview["rows"][0]["beforePng"],
        preview["rows"][0]["afterPng"]
    );
    let batch = apply(&service, &preview);
    assert_eq!(batch.items[0].outcome, SyncOutcome::Saved { revision: 1 });
    assert_eq!(
        doc_for(&service, &b_path, None).revision_token,
        baseline.revision_token
    );
    let binding = lumicraft_service::archive::SourceBinding::new(
        b_path.canonicalize().unwrap(),
        req.target_variants[0].binding_sha256.clone().unwrap(),
    );
    let variants = service.archive().unwrap().list_variants(&binding).unwrap();
    let copy = variants.iter().find(|variant| !variant.current).unwrap();
    let saved = doc_for(&service, &b_path, Some(&copy.variant_id));
    let contrast_key = &lumicraft_core::spec_for_str("tone.contrast").unwrap().key;
    assert_eq!(
        saved.document.global.get(contrast_key),
        Some(&lumicraft_service::ParamValue::F32(0.3))
    );
    assert_eq!(saved.document.local_lut, Some(lut));
    let group = service
        .archive()
        .unwrap()
        .load_photo_set("copy-fixture-set")
        .unwrap()
        .unwrap();
    assert_eq!(group.members[0].variant_id, baseline.variant_id);
    let masks = saved.document.manual_masks.unwrap().masks;
    assert_eq!(masks.len(), 3);
    assert_eq!(
        &masks[..2],
        &baseline.document.manual_masks.as_ref().unwrap().masks
    );
    assert_ne!(
        masks[2].components[0].geometry,
        masks[0].components[0].geometry
    );

    assert!(service.sync_undo_checked(Some("old-batch")).is_err());
    service.close_archive().unwrap();
    drop(service);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let (undo, blocked) = service.sync_undo_checked(Some(&batch.batch_id)).unwrap();
    assert_eq!(blocked, Vec::<String>::new());
    assert_eq!(undo.entries.len(), 1);
    assert_eq!(
        service
            .archive()
            .unwrap()
            .list_variants(&binding)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        doc_for(&service, &b_path, None).revision_token,
        baseline.revision_token
    );
    assert_eq!(service.sync_pending_undo().unwrap(), None);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn replace_keeps_the_selected_local_object_and_stale_preview_cannot_write() {
    let (root, service, a, b) = fixture("replace");
    let b_path = root.join("b.png");
    service.activate_photo(&b).unwrap();
    attach_subject(&service, 0.2, &["保留一", "保留二"]);
    let baseline = doc_for(&service, &b_path, None);
    service.activate_photo(&a).unwrap();
    attach_subject(&service, 1.0, &["同步主体"]);
    let req = request(&service, &a, &b);
    let choose = serde_json::json!([{"photoId": b, "sourceMaskId": 1, "action": "replace", "targetMaskId": 2}]);
    let preview = preview_json(&service, &req, choose.clone());
    assert_eq!(preview["rows"][0]["masks"][0]["action"], "replace");
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    let saved = doc_for(&service, &b_path, None);
    let masks = saved.document.manual_masks.unwrap().masks;
    let before = baseline.document.manual_masks.unwrap().masks;
    assert_eq!(masks[0], before[0]);
    assert_eq!(
        masks[1].components[0].geometry,
        before[1].components[0].geometry
    );
    assert_eq!(masks[1].name, before[1].name);
    assert_eq!(masks[1].param("exposure.ev"), 1.0);
    let stale = preview_json(&service, &req, choose);
    assert_eq!(stale["rows"][0]["reason"], "sync.target_stale");
    assert_eq!(
        doc_for(&service, &b_path, None).revision_token,
        saved.revision_token
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[derive(Debug)]
struct MissingSkyAuto;

impl AutoProvider for MissingSkyAuto {
    fn version(&self) -> String {
        "synthetic-sync-auto-missing-sky".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        let (w, h) = ((proxy.width / 2).max(2), (proxy.height / 2).max(2));
        let weight = if kind == AutoRegionKind::Sky {
            0.0
        } else {
            0.9
        };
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
            fraction: weight,
            samples: vec![weight; (w * h) as usize],
        })
    }
}

fn attach_subject_sky(service: &EditorService, exposure: f32) {
    use lumicraft_core::{
        BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent,
        ParamSet, ParamValue, SourceKind, spec_for_str,
    };
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let subject = service
        .confirm_auto_range_candidate(AutoSelectKind::Subject, None)
        .unwrap();
    service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    let sky = service
        .confirm_auto_range_candidate(AutoSelectKind::Sky, None)
        .unwrap();
    let mut params = ParamSet::new();
    params
        .insert(
            &spec_for_str("exposure.ev").unwrap().key,
            ParamValue::F32(exposure),
            SourceKind::Ordinary,
        )
        .unwrap();
    let geometry = |id: u32,
                    reference: &lumicraft_service::manual_mask_range::RangeConfirmWire,
                    selection: AutoSelectKind| MaskComponent {
        id,
        enabled: true,
        blend: BlendOp::Add,
        inverted: false,
        geometry: ComponentGeometry::Automatic {
            object_id: reference.object_id.clone(),
            develop_prefix: reference.develop_prefix.clone(),
            selection,
            person_id: String::new(),
            rule: String::new(),
            rule_version: 1,
        },
    };
    let mask = ManualMask {
        id: 1,
        name: "主体与天空".into(),
        enabled: true,
        components: vec![
            geometry(1, &subject, AutoSelectKind::Subject),
            geometry(2, &sky, AutoSelectKind::Sky),
        ],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params,
        boundary: None,
        protection: None,
    };
    service
        .set_manual_masks(Some(ManualMaskSegment::new(vec![mask])))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
}

#[test]
fn missing_required_component_skips_whole_mask_but_writes_global_adjustment() {
    let (root, service, a, b) = fixture("missing-component");
    attach_subject_sky(&service, 0.8);
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service
        .set_auto_provider_for_test(Arc::new(MissingSkyAuto))
        .unwrap();
    let req = request(&service, &a, &b);
    let mut req = req;
    req.keys.push("exposure.ev".into());
    let preview = preview_json(&service, &req, serde_json::json!([]));
    let mask = &preview["rows"][0]["masks"][0];
    assert_eq!(mask["action"], "failed", "缺任一组成区整项不写");
    assert!(
        mask["reason"]
            .as_str()
            .unwrap()
            .ends_with("sync.mask_no_result"),
        "原因指向目标缺少该组成区: {mask}"
    );
    assert_eq!(preview["rows"][0]["changed"], true, "独立全局曝光仍可应用");
    assert_ne!(
        preview["rows"][0]["beforePng"],
        preview["rows"][0]["afterPng"]
    );
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    let b_path = root.join("b.png");
    let saved = doc_for(&service, &b_path, None);
    assert!(
        saved
            .document
            .manual_masks
            .as_ref()
            .is_none_or(|segment| segment.masks.is_empty()),
        "不能只写剩余组成区或留下空蒙版"
    );
    let exposure_key = &lumicraft_core::spec_for_str("exposure.ev").unwrap().key;
    assert_eq!(
        saved.document.global.get(exposure_key),
        Some(&lumicraft_service::ParamValue::F32(0.4))
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn replace_keeps_target_refine_and_lut_reference() {
    let (root, service, a, b) = fixture("replace-refine");
    let b_path = root.join("b.png");
    service.activate_photo(&b).unwrap();
    attach_subject(&service, 0.2, &["保留一", "保留二"]);
    let cube = root.join("fixture-refine.cube");
    std::fs::write(
        &cube,
        "LUT_3D_SIZE 2\n0 0 0\n0.8 0 0\n0 1 0\n0.8 1 0\n0 0 1\n0.8 0 1\n0 1 1\n0.8 1 1\n",
    )
    .unwrap();
    let lut = service
        .lut_library()
        .unwrap()
        .import(&cube, "fixture-refine")
        .unwrap();
    let lut_ref = lumicraft_core::LocalLutRef::new(
        lut.asset.content_sha256,
        lumicraft_core::LOCAL_LUT_INTERPRETATION,
        60,
    )
    .unwrap()
    .with_mask(2);
    service.apply_lut_patch(&lut_ref).unwrap();
    let mut masks = service.document().unwrap().manual_masks.unwrap();
    masks.masks[1].refine = vec![lumicraft_core::BrushStroke {
        erase: false,
        radius: 3.0,
        feather: 0.2,
        paths: vec![vec![lumicraft_core::GradientEnd { x: 10.0, y: 10.0 }]],
    }];
    let refine = masks.masks[1].refine.clone();
    service.set_manual_masks(Some(masks)).unwrap();
    service.commit().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let baseline = doc_for(&service, &b_path, None);
    assert_eq!(baseline.document.local_lut, Some(lut_ref.clone()));

    service.activate_photo(&a).unwrap();
    attach_subject(&service, 1.0, &["同步主体"]);
    let req = request(&service, &a, &b);
    let choose = serde_json::json!([
        {"photoId": b, "sourceMaskId": 1, "action": "replace", "targetMaskId": 2}
    ]);
    let preview = preview_json(&service, &req, choose);
    assert_eq!(preview["rows"][0]["masks"][0]["action"], "replace");
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    let saved = doc_for(&service, &b_path, None);
    let before = baseline.document.manual_masks.unwrap().masks;
    let after = saved.document.manual_masks.unwrap().masks;
    assert_eq!(after[0], before[0], "未选中的同类蒙版完全不动");
    assert_eq!(after[1].refine, refine, "目标人工修边保留");
    assert_eq!(
        after[1].components[0].geometry,
        before[1].components[0].geometry
    );
    assert_eq!(after[1].name, before[1].name);
    assert_eq!(
        saved.document.local_lut,
        Some(lut_ref),
        "绑定在目标蒙版上的 LUT 引用保留"
    );
    assert_eq!(after[1].param("exposure.ev"), 1.0);
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}
