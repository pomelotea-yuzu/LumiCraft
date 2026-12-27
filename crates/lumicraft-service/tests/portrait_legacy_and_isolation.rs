//! V4-17/15 · 旧槽/妆容/旧供体/手推兼容、显式切换、冻结票与跨片隔离。
#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::default_trait_access
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use image::{DynamicImage, ImageFormat, RgbaImage};
use lumicraft_core::{
    AutoCoverRef, BrushStroke, CoverageMap, CoverageRect, CoverageRefine, GradientEnd,
    MakeupParams, Point, PortraitEntry, RepairEntry, RepairKind, RepairShape,
    SAMPLED_REPAIR_OPERATOR_VERSION, SAMPLED_REPAIR_SEGMENT_VERSION, SampledRepair,
    SampledRepairSegment, SkinParams, SkinSlot, SourceMode, TextureParams, ToneParams, WarpSlot,
};
use lumicraft_service::batch_export::{BatchExportRequest, BatchStart, ExportScope, OutputSize};
use lumicraft_service::blemish_repair::BlemishRepairRequest;
use lumicraft_service::export_manifest::ExportManifestRequest;
use lumicraft_service::makeup::{MakeupProvider, RawMakeup};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::shaping_support::{ShapingCalibrateRequest, ShapingPartAdjust};
use lumicraft_service::skin::{RawSkin, SkinProvider};
use lumicraft_service::sync::{PortraitAction, PortraitTargetChoice};
use lumicraft_service::{
    EditPatch, EditorService, ExportSpec, ExportStart, Observation, OutputFormat, PreviewDecision,
    PreviewEvent, PreviewTask, ServiceError, SyncOutcome, SyncRequest, ViewportSignature,
};

static SEQ: AtomicU64 = AtomicU64::new(0);
static REQ: AtomicU64 = AtomicU64::new(9000);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!(
        "lumicraft-v417-legacy-{tag}-{}-{n}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png(width: u32, height: u32) -> Vec<u8> {
    let image = RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            40 + ((x * 7 + y * 3) % 180) as u8,
            50 + ((y * 9 + x * 2) % 170) as u8,
            90 + ((x * 5) % 120) as u8,
            255,
        ])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    bytes
}

fn stroke(x: f32, y: f32, radius: f32, erase: bool) -> BrushStroke {
    BrushStroke {
        erase,
        radius,
        feather: 0.1,
        paths: vec![vec![GradientEnd { x, y }]],
    }
}

fn settle_saves(service: &EditorService) {
    drop(service.flush_saves(Duration::from_secs(5)));
    assert!(!service.has_unsaved_edits());
}

fn preview_rgba(service: &EditorService) -> Vec<u8> {
    service.export_preview(false).unwrap().rgba
}

fn viewport() -> ViewportSignature {
    ViewportSignature {
        width: 240,
        height: 200,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn task_of(decision: PreviewDecision) -> PreviewTask {
    match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    }
}

fn finish_preview(service: &EditorService, task: &PreviewTask) -> Vec<PreviewEvent> {
    let outcome = service.execute_preview(task);
    let completion = match outcome {
        Ok(frame) => service.complete_preview(task.token, Ok(frame)),
        Err(error) => service.complete_preview(task.token, Err(error)),
    };
    completion.events
}

// ---------- 旧槽夹具：合成人物、皮肤、妆容供应者 ----------

#[derive(Debug)]
struct FullPerson;

impl PersonProvider for FullPerson {
    fn version(&self) -> String {
        "fixture-v417-person".to_string()
    }

    fn segment(&self, proxy: &ProxyImage, _max: u32) -> Result<Vec<RawCandidate>, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        Ok(vec![RawCandidate {
            instance: 1,
            width: proxy.width,
            height: proxy.height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: proxy.width,
                y1: proxy.height,
            },
            samples: vec![1.0; count],
            fraction: 1.0,
        }])
    }
}

#[derive(Debug)]
struct FullSkin;

impl SkinProvider for FullSkin {
    fn version(&self) -> String {
        "fixture-v417-skin".to_string()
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
struct FullMakeup;

impl MakeupProvider for FullMakeup {
    fn version(&self) -> String {
        "fixture-v417-makeup".to_string()
    }

    fn analyze(&self, proxy: &ProxyImage, person: &CoverageMap) -> Result<RawMakeup, ServiceError> {
        let count = (proxy.width * proxy.height) as usize;
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: proxy.width,
            y1: proxy.height,
        };
        let map = CoverageMap::new(
            person.request().clone(),
            proxy.width,
            proxy.height,
            rect,
            vec![0.8; count].into(),
        )
        .map_err(|_| ServiceError::Fault("fixture.coverage"))?;
        let lip = map.samples().to_vec();
        let blush = lip.clone();
        Ok(RawMakeup {
            width: proxy.width,
            height: proxy.height,
            rect,
            lip: Some(lip),
            blush: Some(blush),
            lip_exclusion: vec![0; count],
            blush_exclusion: vec![0; count],
            lip_available: true,
            blush_available: true,
            lip_reason: String::new(),
            blush_reason: String::new(),
        })
    }
}

fn legacy_repair_segment(_person_id: &str, donor_id: &str) -> SampledRepairSegment {
    SampledRepairSegment {
        version: SAMPLED_REPAIR_SEGMENT_VERSION,
        items: vec![RepairEntry::Sampled(SampledRepair {
            id: 1,
            kind: RepairKind::Point,
            enabled: true,
            strength: 1.0,
            algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
            target: RepairShape::Circle {
                center: GradientEnd { x: 16.0, y: 16.0 },
                radius: 3.0,
                feather: 0.4,
            },
            target_refine: CoverageRefine::default(),
            protection: None,
            boundary: None,
            protection_cover: None,
            donor_cover: Some(AutoCoverRef {
                object_id: donor_id.to_string(),
                develop_prefix: String::new(),
            }),
            target_anchor: GradientEnd { x: 16.0, y: 16.0 },
            source_anchor: GradientEnd { x: 22.0, y: 16.0 },
            source_mode: SourceMode::Manual,
            range_refs: Vec::new(),
        })],
    }
}

#[test]
fn legacy_skin_makeup_donor_and_manual_warp_reopen_continue_switch_undo() {
    let root = dir("legacy");
    let source = root.join("sample.png");
    fs::write(&source, fixture_png(32, 32)).unwrap();
    let workspace = root.join("workspace");
    let (person_id, baseline_rgba, old_smooth) = {
        let service = EditorService::new();
        service.attach_archive(&workspace).unwrap();
        service.open_group(std::slice::from_ref(&source)).unwrap();
        service
            .install_person_provider_for_test(Arc::new(FullPerson))
            .unwrap();
        service
            .set_skin_provider_for_test(Arc::new(FullSkin))
            .unwrap();
        service
            .set_makeup_provider_for_test(Arc::new(FullMakeup))
            .unwrap();
        service.request_person_candidates().unwrap();
        let person = service.confirm_person("person-1", 0.0).unwrap();
        service.request_skin_candidates().unwrap();
        let confirmed = service
            .confirm_skin(
                SkinParams {
                    smooth: 0.5,
                    cool_warm: 0.2,
                    reduce_red: 0.1,
                },
                Vec::new(),
                Vec::new(),
            )
            .unwrap();
        assert_eq!(
            confirmed.object_id,
            service.document().unwrap().skin.unwrap().object_id
        );
        let detected = service.request_makeup_candidates().unwrap();
        assert_eq!(detected.candidates.len(), 1);
        service
            .confirm_makeup(MakeupParams {
                lip: 0.6,
                blush: 0.3,
            })
            .unwrap();
        // 旧手推槽。
        service
            .apply_warp_slot(WarpSlot::manual(vec![lumicraft_core::LiquifyStroke {
                radius: 8.0,
                strength: 0.5,
                points: vec![Point::new(10.0, 10.0), Point::new(18.0, 10.0)],
            }]))
            .unwrap();
        // 旧供体修复：供体覆盖引用与人物边界一起冻结。
        let donor = service
            .paint_portrait_cover(&[stroke(18.0, 16.0, 10.0, false)], false)
            .unwrap();
        service
            .set_sampled_repairs(Some(legacy_repair_segment(
                &person.object_id,
                &donor.object_id,
            )))
            .unwrap();
        service.commit().unwrap();
        let doc = service.document().unwrap();
        assert!(doc.skin.is_some());
        assert!(doc.makeup.is_some());
        assert!(doc.warp.is_some());
        assert!(doc.sampled_repairs.is_some());
        let baseline = preview_rgba(&service);
        settle_saves(&service);
        service.close_archive().unwrap();
        (
            doc.skin.as_ref().unwrap().person_object_id.clone(),
            baseline,
            doc.skin.as_ref().unwrap().params.smooth,
        )
    };

    // 离线重开：旧槽、妆容、旧供体修复与手推全部保留，成片逐字节一致。
    let service = EditorService::new();
    service.attach_archive(&workspace).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .set_skin_provider_for_test(Arc::new(FullSkin))
        .unwrap();
    let reopened = service.document().unwrap();
    assert!(reopened.skin.is_some(), "旧肤质槽保留");
    assert!(reopened.makeup.is_some(), "旧妆容槽保留");
    assert!(reopened.warp.is_some(), "旧手推槽保留");
    assert_eq!(
        reopened.sampled_repairs.as_ref().unwrap().items.len(),
        1,
        "旧供体修复保留"
    );
    assert_eq!(preview_rgba(&service), baseline_rgba, "重开旧效果一致");

    // 旧槽续修：原样编辑、撤销、重做。
    let slot = reopened.skin.clone().unwrap();
    service
        .apply_skin_slot(SkinSlot {
            params: SkinParams {
                smooth: 0.8,
                ..slot.params
            },
            ..slot.clone()
        })
        .unwrap();
    assert!((service.document().unwrap().skin.unwrap().params.smooth - 0.8).abs() < 1e-6);
    assert_ne!(preview_rgba(&service), baseline_rgba);
    service.undo().unwrap();
    assert!((service.document().unwrap().skin.unwrap().params.smooth - old_smooth).abs() < 1e-6);
    assert_eq!(preview_rgba(&service), baseline_rgba, "撤销恢复旧效果");
    service.redo().unwrap();
    assert!((service.document().unwrap().skin.unwrap().params.smooth - 0.8).abs() < 1e-6);
    service.undo().unwrap();

    // 显式切换：按旧槽人物派生新版皮肤范围并暂存（不写档）。
    let activation = service.activation_id();
    let revision = service.revision().unwrap();
    let detection = service
        .request_skin_candidates_for(&person_id)
        .expect("旧槽人物应能重新派生皮肤候选");
    let staged = service
        .stage_portrait_legacy_skin_candidate(
            "legacy-switch",
            activation,
            revision,
            Some(&detection.key),
        )
        .unwrap();
    let staged_skin = staged
        .objects
        .iter()
        .find(|object| object.role == "skin")
        .unwrap()
        .object_id
        .clone();
    let overlay = service
        .portrait_stage_overlay("legacy-switch", activation, "gray")
        .unwrap();
    assert!(
        overlay.width > 0 && overlay.height > 0,
        "新增范围检查图可见"
    );
    assert_eq!(service.revision(), Some(revision), "暂存不改修订");

    // 切换前草稿预览：撤下旧槽后的画面与暂存新范围（不写档）。
    let mut draft = service
        .document()
        .unwrap()
        .portrait
        .clone()
        .unwrap_or_default();
    draft.entries.push(PortraitEntry::new(
        "legacy-switch-preview".to_string(),
        person_id.clone(),
    ));
    draft.entries.last_mut().unwrap().skin_object_id = Some(staged_skin.clone());
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::Skin(None), EditPatch::Portrait(Some(draft))],
        )
        .unwrap();
    let seq = REQ.fetch_add(1, Ordering::SeqCst);
    let task = task_of(
        service
            .request_preview_observed(
                seq,
                viewport(),
                lumicraft_core::RenderTarget::Fit {
                    width: 32,
                    height: 32,
                },
                Observation::After,
            )
            .unwrap(),
    );
    let events = finish_preview(&service, &task);
    let draft_rgba = events
        .iter()
        .find_map(|event| match event {
            PreviewEvent::FrameAccepted(frame) => Some(frame.pixels.rgba.clone()),
            _ => None,
        })
        .expect("切换草稿预览应接纳");
    assert_ne!(draft_rgba, baseline_rgba, "草稿预览显示撤下旧槽后的画面");
    assert_eq!(service.revision(), Some(revision), "草稿预览不写档");
    service.draft_cancel(token).unwrap();
    assert_eq!(preview_rgba(&service), baseline_rgba, "取消草稿恢复旧效果");

    // 采用切换：同一步撤下旧槽并建立中性逐人条目（可一步撤销）。
    let undo_before = service.undo_depth();
    let adopted = service
        .adopt_portrait_stage("legacy-switch", activation, revision)
        .unwrap();
    assert!(adopted.created_entry);
    assert_eq!(service.undo_depth(), undo_before + 1, "切换只记一步");
    let doc = service.document().unwrap();
    assert!(doc.skin.is_none(), "旧槽同一步撤下");
    assert!(doc.makeup.is_some(), "既有妆容不受影响");
    assert!(doc.warp.is_some(), "旧手推不受影响");
    assert!(doc.sampled_repairs.is_some(), "旧供体修复不受影响");
    let entry = doc
        .portrait
        .as_ref()
        .unwrap()
        .find(&adopted.entry_id)
        .unwrap();
    assert!(entry.texture.is_neutral() && entry.tone.is_neutral() && entry.light.is_neutral());
    assert!(entry.skin_object_id.is_some());
    let switched = preview_rgba(&service);
    assert_ne!(switched, baseline_rgba, "切换后旧肤质效果撤下");

    // 撤销恢复旧槽与旧效果；重做回到新版中性条目。
    service.undo().unwrap();
    let undone = service.document().unwrap();
    assert!(undone.skin.is_some(), "撤销恢复旧槽");
    assert!(undone.portrait.is_none(), "撤销撤下新条目");
    assert_eq!(preview_rgba(&service), baseline_rgba, "撤销恢复旧效果");
    service.redo().unwrap();
    let redone = service.document().unwrap();
    assert!(redone.skin.is_none());
    assert!(redone.portrait.is_some());
    assert_eq!(preview_rgba(&service), switched, "重做恢复切换后效果");
    let _ = fs::remove_dir_all(root);
}

#[test]
fn queued_frozen_ticket_keeps_old_range_and_shape_while_new_version_keeps_repair_and_donor() {
    let root = dir("freeze");
    let source = root.join("sample.png");
    fs::write(&source, fixture_png(64, 48)).unwrap();
    let old_out = root.join("old.png");
    let new_out = root.join("new.png");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();

    let person = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 14.0, false)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 12.0, false)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().texture = TextureParams { smooth: 0.4 };
    service.apply_portrait(Some(segment)).unwrap();
    let repair = service
        .adopt_blemish_repair(
            &entry_id,
            &BlemishRepairRequest {
                x: 20.0,
                y: 24.0,
                radius: 4,
                source_anchor: Some([28.0, 24.0]),
                strength: None,
            },
        )
        .unwrap();
    let calibrated = service
        .calibrate_shaping_part(&ShapingCalibrateRequest {
            entry_id: entry_id.clone(),
            person_object_id: person.object_id.clone(),
            part_id: "shoulder_left".to_string(),
            start: [15.5, 24.5],
            end: [25.5, 24.5],
            boundary: None,
            inner: None,
            outer: Some(12.0),
        })
        .unwrap();
    assert!(calibrated.ok);
    let shape_entry = calibrated.entry_id;
    service
        .adjust_shaping_part(
            &shape_entry,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.3),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    settle_saves(&service);
    let old_preview = preview_rgba(&service);
    let old_skin_id = service
        .document()
        .unwrap()
        .portrait
        .as_ref()
        .unwrap()
        .find(&entry_id)
        .unwrap()
        .skin_object_id
        .clone()
        .unwrap();
    let old_donor = service
        .document()
        .unwrap()
        .sampled_repairs
        .unwrap()
        .items
        .iter()
        .find_map(|item| match item {
            RepairEntry::Sampled(repair) => repair.donor_cover.clone(),
            RepairEntry::Legacy(_) => None,
        })
        .unwrap();

    // 排队出片（旧冻结票）：先不执行。
    let task = match service
        .submit_export(ExportSpec {
            snapshot: service.committed().unwrap(),
            format: OutputFormat::Png,
            target: old_out.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不应忙"),
    };
    let frozen_plan = task.plan_id.clone();

    // 排队后再改范围（补保护/新皮肤覆盖）与形变（调整力度）。
    let painted = service
        .paint_portrait_range(&entry_id, "skin", false, &[stroke(20.0, 24.0, 12.0, false)])
        .unwrap();
    service
        .bind_portrait_range(&entry_id, &person.object_id, &painted.object_id, false)
        .unwrap();
    let adjusted = service
        .adjust_shaping_part(
            &shape_entry,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.45),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    assert!(adjusted.ok);
    settle_saves(&service);

    // 新版实际文档：范围与形变已更新，修复归属与供体保持原样。
    let doc = service.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(
        entry.skin_object_id.as_deref(),
        Some(painted.object_id.as_str())
    );
    assert_ne!(entry.skin_object_id.as_deref(), Some(old_skin_id.as_str()));
    assert!(
        entry.blemish_repair_ids.contains(&repair.repair_id),
        "修复归属保持"
    );
    let repair_now = doc
        .sampled_repairs
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find_map(|item| match item {
            RepairEntry::Sampled(item) if item.id == repair.repair_id => Some(item.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        repair_now.donor_cover.as_ref(),
        Some(&old_donor),
        "供体保持原样"
    );
    let part = &doc.refine.as_ref().unwrap().shaping.entries[0].parts[0];
    assert!((part.params.amount - 0.45).abs() < 1e-6, "形变已更新");

    // 回读旧冻结票：仍按原计划身份执行并写出旧效果。
    let ran = service.run_export(task.id).unwrap();
    assert_eq!(ran.published, old_out);
    assert_eq!(task.plan_id, frozen_plan, "冻结票计划身份不变");
    let old_png = image::open(&old_out).unwrap().to_rgba8();
    assert_eq!(old_png.as_raw(), &old_preview, "旧票成片保持旧范围与旧形变");
    // 新版实际出片反映新范围与形变。
    let new_task = match service
        .submit_export(ExportSpec {
            snapshot: service.committed().unwrap(),
            format: OutputFormat::Png,
            target: new_out.clone(),
            encode: None,
        })
        .unwrap()
    {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不应忙"),
    };
    service.run_export(new_task.id).unwrap();
    let new_png = image::open(&new_out).unwrap().to_rgba8();
    assert_ne!(old_png.as_raw(), new_png.as_raw(), "新版成片与旧冻结票不同");

    // 冷重开：新版实际文件保留新范围/形变、修复归属与供体。
    let workspace = root.join("workspace");
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&workspace).unwrap();
    reopened.open_group(std::slice::from_ref(&source)).unwrap();
    let doc = reopened.document().unwrap();
    let entry = doc.portrait.as_ref().unwrap().find(&entry_id).unwrap();
    assert_eq!(
        entry.skin_object_id.as_deref(),
        Some(painted.object_id.as_str())
    );
    assert!(entry.blemish_repair_ids.contains(&repair.repair_id));
    let repair_now = doc
        .sampled_repairs
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find_map(|item| match item {
            RepairEntry::Sampled(item) if item.id == repair.repair_id => Some(item.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(repair_now.donor_cover.as_ref(), Some(&old_donor));
    let part = &doc.refine.as_ref().unwrap().shaping.entries[0].parts[0];
    assert!((part.params.amount - 0.45).abs() < 1e-6);
    let _ = fs::remove_dir_all(root);
}

fn batch_export(
    service: &EditorService,
    photo_id: &str,
    out: &Path,
) -> lumicraft_service::batch_export::ExportBatch {
    let workspace = service.workspace_snapshot().unwrap();
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: workspace.id.clone(),
            current_photo_id: workspace.current.clone().unwrap(),
            activation_id: service.activation_id(),
            scope: ExportScope::Selected {
                selected_ids: vec![photo_id.to_string()],
            },
            intent: SEQ.fetch_add(1, Ordering::SeqCst),
        })
        .unwrap();
    let request = BatchExportRequest {
        workspace_id: manifest.workspace_id.clone(),
        current_photo_id: manifest.current_photo_id.clone(),
        activation_id: manifest.activation_id,
        base_revision: manifest.base_revision,
        variant_id: manifest.variant_id.clone(),
        base_revision_token: manifest.revision_token.clone(),
        current_confirmation: None,
        target_variants: Vec::new(),
        scope: ExportScope::Selected {
            selected_ids: vec![photo_id.to_string()],
        },
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: out.to_path_buf(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
        naming: None,
        privacy: None,
    };
    let accepted = match service.export_begin(&request).unwrap() {
        BatchStart::Accepted(batch) => batch,
        BatchStart::Busy => panic!("不应忙"),
    };
    service.export_drive(accepted.id).unwrap()
}

#[test]
fn missing_range_dependency_blocks_export_then_restores_or_disables_and_exports() {
    let root = dir("missing");
    let out = root.join("out");
    fs::create_dir_all(&out).unwrap();
    let source = root.join("sample.png");
    fs::write(&source, fixture_png(64, 48)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let workspace = service.workspace_snapshot().unwrap();
    let photo_id = workspace.current.clone().unwrap();
    let person = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 14.0, false)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 12.0, false)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().texture = TextureParams { smooth: 0.4 };
    service.apply_portrait(Some(segment)).unwrap();
    let calibrated = service
        .calibrate_shaping_part(&ShapingCalibrateRequest {
            entry_id: entry_id.clone(),
            person_object_id: person.object_id.clone(),
            part_id: "shoulder_left".to_string(),
            start: [15.5, 24.5],
            end: [25.5, 24.5],
            boundary: None,
            inner: None,
            outer: Some(12.0),
        })
        .unwrap();
    assert!(calibrated.ok);
    let shape_entry = calibrated.entry_id;
    service
        .adjust_shaping_part(
            &shape_entry,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(0.3),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    let support_id = service.document().unwrap().refine.unwrap().shaping.entries[0].parts[0]
        .range_object_id
        .clone()
        .unwrap();
    settle_saves(&service);

    let archive = service.archive().unwrap();
    let stored_skin = archive.load_range_object(&skin.object_id).unwrap().unwrap();
    let stored_support = archive.load_range_object(&support_id).unwrap().unwrap();
    {
        let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
        conn.execute(
            "DELETE FROM range_object WHERE object_id = ?1",
            rusqlite::params![skin.object_id.as_str()],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM range_object WHERE object_id = ?1",
            rusqlite::params![support_id.as_str()],
        )
        .unwrap();
    }
    let err = service.export_preview(false).unwrap_err();
    assert!(
        matches!(err, ServiceError::Fault(code) if code.contains("range") || code.contains("missing")),
        "缺范围依赖应阻断预览/出片: {err:?}"
    );
    let report = batch_export(&service, &photo_id, &out);
    let state = report.items[0].state.clone();
    assert!(
        matches!(
            state,
            lumicraft_service::batch_export::BatchItemState::Failed { ref reason, .. }
                | lumicraft_service::batch_export::BatchItemState::Skipped { ref reason }
                if reason.contains("range") || reason.contains("missing")
        ),
        "出片行受阻并指出范围依赖: {state:?}"
    );
    assert!(!out.join("sample.png").exists(), "受阻不写成片");

    // 恢复依赖：同一修订可直接重试补清。
    archive.put_range_object(&stored_skin).unwrap();
    archive.put_range_object(&stored_support).unwrap();
    let report = batch_export(&service, &photo_id, &out);
    assert!(
        matches!(
            report.items[0].state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        ),
        "依赖恢复后出片成功: {:?}",
        report.items[0].state
    );
    assert!(out.join("sample.png").exists());

    // 再次缺失：显式停用受影响项后按新版本出片。
    let _ = fs::remove_file(out.join("sample.png"));
    {
        let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
        conn.execute(
            "DELETE FROM range_object WHERE object_id = ?1",
            rusqlite::params![skin.object_id.as_str()],
        )
        .unwrap();
        conn.execute(
            "DELETE FROM range_object WHERE object_id = ?1",
            rusqlite::params![support_id.as_str()],
        )
        .unwrap();
    }
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().enabled = false;
    service.apply_portrait(Some(segment)).unwrap();
    service
        .set_part_enabled(&shape_entry, "shoulder_left", false)
        .unwrap();
    settle_saves(&service);
    let report = batch_export(&service, &photo_id, &out);
    assert!(
        matches!(
            report.items[0].state,
            lumicraft_service::batch_export::BatchItemState::Published { .. }
        ),
        "停用受影响项后按新版本出片: {:?}",
        report.items[0].state
    );
    assert!(out.join("sample.png").exists());
    let _ = fs::remove_dir_all(root);
}

fn sync_request(
    service: &EditorService,
    source_entry: &str,
    target_photo: &str,
    target_entry: &str,
) -> SyncRequest {
    let workspace = service.workspace_snapshot().unwrap();
    SyncRequest {
        workspace_id: workspace.id.clone(),
        source_photo_id: workspace.current.clone().unwrap(),
        activation_id: service.activation_id(),
        edit_context: service.edit_context().unwrap(),
        base_revision: service.revision().unwrap(),
        target_ids: vec![target_photo.to_string()],
        keys: Vec::new(),
        source_variant_id: service.variant_info().map(|variant| variant.variant_id),
        source_confirmation: None,
        target_variants: Vec::new(),
        lut: lumicraft_service::LutPatchSelection::default(),
        film: lumicraft_service::patch::FilmPatchSelection::default(),
        light_color_keys: Vec::new(),
        segments: lumicraft_service::sync_segments::SegmentSyncOptions::default(),
        auto_mask_ids: Vec::new(),
        creative_keys: Vec::new(),
        portrait_keys: vec![format!("portrait.{source_entry}.tone")],
        portrait_targets: vec![PortraitTargetChoice {
            photo_id: target_photo.to_string(),
            variant_id: None,
            source_entry_id: source_entry.to_string(),
            action: PortraitAction::Replace {
                target_entry_id: target_entry.to_string(),
            },
        }],
        row_actions: Vec::new(),
    }
}

fn build_entry_with_repair_and_shape(
    service: &EditorService,
    tone_even: f32,
    shape_amount: f64,
) -> (String, String, u32, Option<AutoCoverRef>) {
    let person = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 14.0, false)], false)
        .unwrap();
    let skin = service
        .paint_portrait_cover(&[stroke(20.0, 24.0, 12.0, false)], false)
        .unwrap();
    let (entry_id, _) = service
        .bind_portrait_range("", &person.object_id, &skin.object_id, false)
        .unwrap();
    let mut segment = service.document().unwrap().portrait.unwrap();
    segment.find_mut(&entry_id).unwrap().tone = ToneParams {
        even: tone_even,
        ..ToneParams::identity()
    };
    service.apply_portrait(Some(segment)).unwrap();
    let repair = service
        .adopt_blemish_repair(
            &entry_id,
            &BlemishRepairRequest {
                x: 20.0,
                y: 24.0,
                radius: 4,
                source_anchor: Some([28.0, 24.0]),
                strength: None,
            },
        )
        .unwrap();
    let calibrated = service
        .calibrate_shaping_part(&ShapingCalibrateRequest {
            entry_id: entry_id.clone(),
            person_object_id: person.object_id.clone(),
            part_id: "shoulder_left".to_string(),
            start: [15.5, 24.5],
            end: [25.5, 24.5],
            boundary: None,
            inner: None,
            outer: Some(12.0),
        })
        .unwrap();
    assert!(calibrated.ok);
    service
        .adjust_shaping_part(
            &calibrated.entry_id,
            "shoulder_left",
            &ShapingPartAdjust {
                amount: Some(shape_amount),
                ..ShapingPartAdjust::default()
            },
        )
        .unwrap();
    let donor = service
        .document()
        .unwrap()
        .sampled_repairs
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find_map(|item| match item {
            RepairEntry::Sampled(repair) => repair.donor_cover.clone(),
            RepairEntry::Legacy(_) => None,
        });
    (entry_id, calibrated.entry_id, repair.repair_id, donor)
}

#[test]
fn cross_photo_strength_sync_leaves_target_repair_and_shaping_isolated() {
    let root = dir("sync");
    let a = root.join("a.png");
    let b = root.join("b.png");
    fs::write(&a, fixture_png(64, 48)).unwrap();
    fs::write(&b, fixture_png(64, 48)).unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[a.clone(), b.clone()]).unwrap();
    let workspace = service.workspace_snapshot().unwrap();
    let ids = workspace
        .entries
        .iter()
        .map(|entry| entry.photo_id.clone())
        .collect::<Vec<_>>();
    let photo_a = ids[0].clone();
    let photo_b = ids[1].clone();

    service.activate_photo(&photo_a).unwrap();
    let (source_entry, _source_shape, _source_repair, _) =
        build_entry_with_repair_and_shape(&service, 0.6, 0.3);
    settle_saves(&service);

    service.activate_photo(&photo_b).unwrap();
    let (target_entry, target_shape, target_repair, target_donor) =
        build_entry_with_repair_and_shape(&service, 0.1, 0.15);
    settle_saves(&service);
    let before_b = service.document().unwrap();
    let before_source = {
        service.activate_photo(&photo_a).unwrap();
        service.document().unwrap()
    };
    let request = sync_request(&service, &source_entry, &photo_b, &target_entry);
    let preview = serde_json::to_value(service.sync_preview(&request, &[]).unwrap()).unwrap();
    let report = &preview["rows"][0]["portraits"][0];
    assert!(
        report["action"].as_str().is_some() && report["action"] != "failed",
        "强度同步预检应可用: {preview}"
    );
    let job = service
        .sync_begin_preview(preview["token"].as_u64().unwrap())
        .unwrap();
    let batch = service.sync_drive(job.id).unwrap();
    assert!(matches!(batch.items[0].outcome, SyncOutcome::Saved { .. }));

    service.activate_photo(&photo_b).unwrap();
    let after_b = service.document().unwrap();
    let entry = after_b
        .portrait
        .as_ref()
        .unwrap()
        .find(&target_entry)
        .unwrap();
    assert!((entry.tone.even - 0.6).abs() < 1e-6, "只同步强度");
    assert_eq!(
        entry.blemish_repair_ids,
        before_b
            .portrait
            .as_ref()
            .unwrap()
            .find(&target_entry)
            .unwrap()
            .blemish_repair_ids,
        "目标修复归属不变"
    );
    let repair_now = after_b
        .sampled_repairs
        .as_ref()
        .unwrap()
        .items
        .iter()
        .find_map(|item| match item {
            RepairEntry::Sampled(repair) if repair.id == target_repair => Some(repair.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(repair_now.donor_cover, target_donor, "目标供体保持原样");
    let target_part = after_b
        .refine
        .as_ref()
        .unwrap()
        .shaping
        .entries
        .iter()
        .find(|entry| entry.entry_id == target_shape)
        .unwrap()
        .parts
        .iter()
        .find(|part| part.part_id == "shoulder_left")
        .unwrap();
    assert!(
        (target_part.params.amount - 0.15).abs() < 1e-6,
        "目标形变不被跨片强度同步改动"
    );
    assert_eq!(
        after_b.refine.as_ref().unwrap().shaping.entries.len(),
        before_b.refine.as_ref().unwrap().shaping.entries.len(),
        "目标形变条目数不变"
    );

    service.activate_photo(&photo_a).unwrap();
    assert_eq!(
        service.document().unwrap().content_key(),
        before_source.content_key(),
        "来源照片的修复与形变保持原样"
    );
    let _ = fs::remove_dir_all(root);
}
