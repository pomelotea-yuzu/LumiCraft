//! V4-10/7 · 同步人像强度：换位合照目标条目确认、首次应用范围暂存与取消、缺部位仍可全局。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{CoverageMap, CoverageRect};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::skin::{RawSkin, SkinProvider};
use lumicraft_service::sync::{PortraitAction, PortraitTargetChoice};
use lumicraft_service::{EditorService, ServiceError, SyncOutcome, SyncRequest};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v410-portrait-{tag}-{}-{n}",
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
struct TwoPeople;

impl PersonProvider for TwoPeople {
    fn version(&self) -> String {
        "synthetic.person.two.r1".into()
    }

    fn segment(&self, proxy: &ProxyImage, _max: u32) -> Result<Vec<RawCandidate>, ServiceError> {
        let w = proxy.width;
        let h = proxy.height;
        let half = w / 2;
        let raw = |instance, x0| {
            let mut samples = vec![0.0; (w * h) as usize];
            for y in 0..h as usize {
                for x in x0 as usize..(x0 + half) as usize {
                    samples[y * w as usize + x] = 1.0;
                }
            }
            RawCandidate {
                instance,
                width: w,
                height: h,
                rect: CoverageRect {
                    x0: 0,
                    y0: 0,
                    x1: w,
                    y1: h,
                },
                samples,
                fraction: 0.3,
            }
        };
        Ok(vec![raw(1, 0), raw(2, half)])
    }
}

#[derive(Debug)]
struct FullSkin;

impl SkinProvider for FullSkin {
    fn version(&self) -> String {
        "synthetic.skin.full.r1".into()
    }

    fn analyze(&self, proxy: &ProxyImage, _person: &CoverageMap) -> Result<RawSkin, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        Ok(RawSkin {
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples: vec![0.8; count],
            exclusion: vec![0; count],
            fraction: 0.8,
        })
    }
}

#[derive(Debug)]
struct FailingSkin;

impl SkinProvider for FailingSkin {
    fn version(&self) -> String {
        "synthetic.skin.fail.r1".into()
    }

    fn analyze(&self, _proxy: &ProxyImage, _person: &CoverageMap) -> Result<RawSkin, ServiceError> {
        Err(ServiceError::Fault("skin.no_face"))
    }
}

fn fixture(tag: &str) -> (PathBuf, EditorService, String, String) {
    let root = dir(tag);
    png(&root.join("a.png"), 20);
    png(&root.join("b.png"), 70);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[root.join("a.png"), root.join("b.png")])
        .unwrap();
    service
        .install_person_provider_for_test(Arc::new(TwoPeople))
        .unwrap();
    service
        .set_skin_provider_for_test(Arc::new(FullSkin))
        .unwrap();
    let ids = service.workspace_snapshot().unwrap().wire();
    let id_of = |name: &str| -> String {
        ids["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["name"] == name)
            .unwrap()["photoId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let a = id_of("a.png");
    let b = id_of("b.png");
    (root, service, a, b)
}

fn add_entry(service: &EditorService, person: &str, tone_even: f32) -> String {
    let cover = service
        .paint_portrait_cover(
            &[lumicraft_core::BrushStroke {
                erase: false,
                radius: 10.0,
                feather: 0.2,
                paths: vec![vec![lumicraft_core::GradientEnd { x: 32.0, y: 24.0 }]],
            }],
            false,
        )
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", person, &cover.object_id, false)
        .unwrap();
    let mut segment = service.document().unwrap().portrait.unwrap();
    let entry = segment.find_mut(&entry_id).unwrap();
    entry.tone = lumicraft_core::ToneParams {
        even: tone_even,
        ..lumicraft_core::ToneParams::identity()
    };
    service.apply_portrait(Some(segment)).unwrap();
    entry_id
}

fn request(
    service: &EditorService,
    target: &str,
    keys: &[&str],
    portrait_keys: &[&str],
    portrait_targets: Vec<PortraitTargetChoice>,
) -> SyncRequest {
    SyncRequest {
        workspace_id: service.workspace_snapshot().unwrap().id.clone(),
        source_photo_id: service
            .workspace_snapshot()
            .unwrap()
            .current
            .clone()
            .unwrap(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![target.to_string()],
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
        portrait_keys: portrait_keys.iter().map(|key| (*key).to_string()).collect(),
        portrait_targets,
        row_actions: Vec::new(),
    }
}

fn preview_json(service: &EditorService, request: &SyncRequest) -> serde_json::Value {
    serde_json::to_value(service.sync_preview(request, &[]).unwrap()).unwrap()
}

fn apply(service: &EditorService, preview: &serde_json::Value) -> lumicraft_service::SyncBatch {
    let job = service
        .sync_begin_preview(preview["token"].as_u64().unwrap())
        .unwrap();
    service.sync_drive(job.id).unwrap()
}

#[test]
fn swapped_group_target_confirms_entry_and_conflict_needs_explicit_replace() {
    let (root, service, a, b) = fixture("existing");
    let source_entry = add_entry(&service, "person-source", 0.6);
    service.activate_photo(&b).unwrap();
    let first = add_entry(&service, "person-left", 0.0);
    let second = add_entry(&service, "person-right", 0.0);
    service.activate_photo(&a).unwrap();
    let portrait_key = format!("portrait.{source_entry}.tone");

    // 默认不自动匹配：目标已有条目也要显式选择。
    let base = request(&service, &b, &[], &[portrait_key.as_str()], Vec::new());
    assert_eq!(
        service
            .document()
            .unwrap()
            .portrait
            .as_ref()
            .map(|segment| segment.entries.len()),
        Some(1),
        "来源确认文档应带人像条目; keys={:?}",
        base.portrait_keys
    );
    let preview = preview_json(&service, &base);
    let report = &preview["rows"][0]["portraits"][0];
    assert_eq!(report["action"], "needs", "{preview}");
    assert_eq!(report["reason"], "portrait.needs_target_entry");
    assert_eq!(report["targetEntries"].as_array().unwrap().len(), 2);

    // 明确选择目标第二人：只写所选条目。
    let choose = |action: PortraitAction| PortraitTargetChoice {
        photo_id: b.clone(),
        variant_id: None,
        source_entry_id: source_entry.clone(),
        action,
    };
    let picked = request(
        &service,
        &b,
        &[],
        &[portrait_key.as_str()],
        vec![choose(PortraitAction::Existing {
            target_entry_id: second.clone(),
        })],
    );
    let preview = preview_json(&service, &picked);
    assert_eq!(preview["rows"][0]["portraits"][0]["action"], "add");
    assert_eq!(preview["rows"][0]["portraits"][0]["targetEntryId"], second);
    assert_ne!(
        preview["rows"][0]["beforePng"],
        preview["rows"][0]["afterPng"]
    );
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    service.activate_photo(&b).unwrap();
    let saved = service.document().unwrap().portrait.unwrap();
    assert_eq!(
        saved.find(&first).unwrap().tone.even,
        0.0,
        "未选中的第一人不变"
    );
    assert_eq!(saved.find(&second).unwrap().tone.even, 0.6);
    assert_eq!(
        saved.find(&second).unwrap().person_object_id,
        "person-right",
        "目标人物绑定保留"
    );
    assert!(
        saved.find(&second).unwrap().skin_object_id.is_some(),
        "目标皮肤范围引用保留"
    );

    // 目标条目已有同组强度：默认冲突跳过，单独全局曝光仍可写入。
    service.activate_photo(&b).unwrap();
    let mut edited = service.document().unwrap().portrait.unwrap();
    edited.find_mut(&second).unwrap().tone = lumicraft_core::ToneParams {
        even: 0.2,
        ..lumicraft_core::ToneParams::identity()
    };
    service.apply_portrait(Some(edited)).unwrap();
    service.activate_photo(&a).unwrap();
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.35))
        .unwrap();
    service.commit().unwrap();
    let conflict_req = request(
        &service,
        &b,
        &["exposure.ev"],
        &[portrait_key.as_str()],
        vec![choose(PortraitAction::Existing {
            target_entry_id: second.clone(),
        })],
    );
    let preview = preview_json(&service, &conflict_req);
    assert_eq!(
        preview["rows"][0]["portraits"][0]["reason"],
        "portrait.conflict"
    );
    assert_eq!(preview["rows"][0]["changed"], true, "独立全局调整仍应用");
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    service.activate_photo(&b).unwrap();
    let doc = service.document().unwrap();
    assert_eq!(
        doc.portrait
            .as_ref()
            .unwrap()
            .find(&second)
            .unwrap()
            .tone
            .even,
        0.2,
        "冲突行默认保留目标强度"
    );

    // 明确替换：只覆盖所选强度组，目标条目其他设置保留。
    service.activate_photo(&a).unwrap();
    let replace_req = request(
        &service,
        &b,
        &[],
        &[portrait_key.as_str()],
        vec![choose(PortraitAction::Replace {
            target_entry_id: second.clone(),
        })],
    );
    let preview = preview_json(&service, &replace_req);
    assert_eq!(preview["rows"][0]["portraits"][0]["action"], "replace");
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    service.activate_photo(&b).unwrap();
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&second).unwrap();
    assert_eq!(entry.tone.even, 0.6);
    assert_eq!(entry.person_object_id, "person-right");
    assert_eq!(
        doc.portrait
            .as_ref()
            .unwrap()
            .find(&first)
            .unwrap()
            .person_object_id,
        "person-left"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn first_application_stages_range_cancel_releases_and_apply_persists_once() {
    let (root, service, a, b) = fixture("first");
    let source_entry = add_entry(&service, "person-source", 0.6);
    service.activate_photo(&a).unwrap();
    let portrait_key = format!("portrait.{source_entry}.tone");
    let choice = |point: [f32; 2]| PortraitTargetChoice {
        photo_id: b.clone(),
        variant_id: None,
        source_entry_id: source_entry.clone(),
        action: PortraitAction::New { point: Some(point) },
    };
    let req = request(
        &service,
        &b,
        &[],
        &[portrait_key.as_str()],
        vec![choice([0.8, 0.5])],
    );
    let preview = preview_json(&service, &req);
    let report = &preview["rows"][0]["portraits"][0];
    assert_eq!(report["action"], "add");
    assert_eq!(report["newEntry"], true);
    assert!(
        report["targetEntryId"].as_str().is_some(),
        "预览给出新条目标识: {report}"
    );
    assert!(preview["rows"][0]["changed"].as_bool().unwrap());
    assert_ne!(
        preview["rows"][0]["beforePng"], preview["rows"][0]["afterPng"],
        "首次应用的前后画面按目标暂存范围渲染"
    );

    // 取消预览：不留下档库版本或范围对象引用。
    service.sync_discard_preview(preview["token"].as_u64().unwrap());
    let pre = service
        .sync_precheck(&lumicraft_service::sync::SyncPrecheckRequest {
            workspace_id: service.workspace_snapshot().unwrap().id,
            target_ids: vec![b.clone()],
        })
        .unwrap();
    assert_eq!(pre.rows[0].status, "noRecord", "取消不建立无档版本");
    assert_eq!(pre.rows[0].variants.len(), 0);

    // 重新预览并确认：新条目与皮肤范围随同行事务落档一次。
    let preview = preview_json(&service, &req);
    let new_entry = preview["rows"][0]["portraits"][0]["targetEntryId"]
        .as_str()
        .unwrap()
        .to_string();
    let batch = apply(&service, &preview);
    assert_eq!(batch.items.len(), 1);
    assert!(matches!(
        batch.items[0].outcome,
        SyncOutcome::Saved { revision: 1 }
    ));
    service.activate_photo(&b).unwrap();
    let doc = service.document().unwrap();
    let segment = doc.portrait.as_ref().unwrap();
    assert_eq!(segment.entries.len(), 1);
    let entry = segment.find(&new_entry).unwrap();
    assert_eq!(entry.tone.even, 0.6);
    assert!(
        entry.texture.is_neutral() && entry.light.is_neutral(),
        "只写所选强度组"
    );
    let skin_id = entry.skin_object_id.clone().unwrap();
    assert!(
        service
            .archive()
            .unwrap()
            .load_range_object(&skin_id)
            .unwrap()
            .is_some(),
        "确认后范围对象已随事务持久化"
    );
    assert!(entry.person_object_id.starts_with("person-sync-"));
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn missing_required_part_skips_portrait_but_applies_global_adjustment() {
    let (root, service, a, b) = fixture("missing-part");
    let source_entry = add_entry(&service, "person-source", 0.6);
    service
        .set_param("exposure.ev", lumicraft_service::ParamValue::F32(0.4))
        .unwrap();
    service.commit().unwrap();
    service.activate_photo(&a).unwrap();
    service
        .set_skin_provider_for_test(Arc::new(FailingSkin))
        .unwrap();
    let portrait_key = format!("portrait.{source_entry}.tone");
    let req = request(
        &service,
        &b,
        &["exposure.ev"],
        &[portrait_key.as_str()],
        vec![PortraitTargetChoice {
            photo_id: b.clone(),
            variant_id: None,
            source_entry_id: source_entry.clone(),
            action: PortraitAction::New {
                point: Some([0.8, 0.5]),
            },
        }],
    );
    let preview = preview_json(&service, &req);
    let report = &preview["rows"][0]["portraits"][0];
    assert_eq!(report["action"], "failed");
    assert!(
        report["reason"].as_str().unwrap().ends_with("skin.no_face"),
        "缺必要部位给出原因: {report}"
    );
    assert_eq!(preview["rows"][0]["changed"], true, "独立全局曝光仍可应用");
    let batch = apply(&service, &preview);
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));
    service.activate_photo(&b).unwrap();
    let doc = service.document().unwrap();
    assert!(
        doc.portrait.is_none(),
        "缺部位的人像项不写入任何新条目或范围"
    );
    let exposure_key = &lumicraft_core::spec_for_str("exposure.ev").unwrap().key;
    assert_eq!(
        doc.global.get(exposure_key),
        Some(&lumicraft_service::ParamValue::F32(0.4))
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}

#[test]
fn portrait_new_version_keeps_current_variant_and_records_copy() {
    let (root, service, a, b) = fixture("new-version");
    let source_entry = add_entry(&service, "person-source", 0.6);
    service.activate_photo(&b).unwrap();
    let target_entry = add_entry(&service, "person-target", 0.2);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let workspace_id = service.workspace_snapshot().unwrap().id.clone();
    let before = service
        .sync_precheck(&lumicraft_service::sync::SyncPrecheckRequest {
            workspace_id: workspace_id.clone(),
            target_ids: vec![b.clone()],
        })
        .unwrap();
    let baseline_variant = before.rows[0].current_variant_id.clone();
    assert_eq!(before.rows[0].variants.len(), 1, "目标先有已保存基线版本");
    service.activate_photo(&a).unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let source = service.variant_info().unwrap();
    let header = before.rows[0]
        .variants
        .iter()
        .find(|variant| variant.current)
        .unwrap();
    let portrait_key = format!("portrait.{source_entry}.tone");
    let mut req = request(
        &service,
        &b,
        &[],
        &[portrait_key.as_str()],
        vec![PortraitTargetChoice {
            photo_id: b.clone(),
            variant_id: Some(header.variant_id.clone()),
            source_entry_id: source_entry.clone(),
            action: PortraitAction::NewVersion {
                target_entry_id: target_entry.clone(),
            },
        }],
    );
    req.source_variant_id = Some(source.variant_id.clone());
    req.source_confirmation = Some(lumicraft_service::sync::SyncSourceConfirmation {
        saved_reference: false,
        source_photo_id: a.clone(),
        binding_sha256: service.current_binding().unwrap().sha256,
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        no_record: false,
        variant_id: Some(source.variant_id.clone()),
        revision: Some(source.revision),
        revision_token: Some(source.revision_token.clone()),
    });
    req.target_variants = vec![lumicraft_service::sync::SyncTargetChoice {
        photo_id: b.clone(),
        variant_id: Some(header.variant_id.clone()),
        expected_revision: None,
        expectation: Some(lumicraft_service::sync::SyncTargetExpectation::Exact {
            variant_id: header.variant_id.clone(),
            revision: header.revision,
            revision_token: header.revision_token.clone(),
        }),
        binding_sha256: before.rows[0].binding_sha256.clone(),
    }];
    let preview = preview_json(&service, &req);
    assert_eq!(preview["rows"][0]["portraits"][0]["action"], "newVersion");
    assert_eq!(preview["rows"][0]["newVersion"], true);
    let batch = apply(&service, &preview);
    assert!(
        matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }),
        "{:?}",
        batch.items[0].outcome
    );
    let after = service
        .sync_precheck(&lumicraft_service::sync::SyncPrecheckRequest {
            workspace_id,
            target_ids: vec![b],
        })
        .unwrap();
    assert_eq!(after.rows[0].variants.len(), 2, "另建版本不覆盖原版本");
    assert_eq!(
        after.rows[0].current_variant_id, baseline_variant,
        "原当前版本指针保持"
    );
    service.close_archive().unwrap();
    std::fs::remove_dir_all(root).ok();
}
