//! C16 · 形变端到端（服务层）：人物→候选→确认→预览票携带→身份随形变变化。
//!
//! 用合成供应者在内存跑通整条确认闭环（不依赖真机 GUI），验证：
//! 形变对象原子落定、进成像/计划身份、随预览票冻结、停用后身份回到基线。

#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::cast_possible_truncation,
    clippy::implicit_clone,
    clippy::wildcard_enum_match_arm,
    clippy::match_wildcard_for_single_variants,
    clippy::assertions_on_constants,
    clippy::assert_is_empty
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{CoverageRect, RenderTarget};
use lumicraft_service::person::{PersonProvider, ProxyImage, RawCandidate};
use lumicraft_service::preview::{PreviewDecision, PreviewEvent, ViewportSignature};
use lumicraft_service::warp_analysis::{TestWarpProvider, synthetic_front_observations};
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c16-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn fixture_png(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let img = RgbaImage::from_fn(96, 64, |x, y| {
        image::Rgba([20 + x as u8 * 2, 30 + y as u8 * 3, 40 + x as u8, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct WholePerson;
impl PersonProvider for WholePerson {
    fn version(&self) -> String {
        "fixture-person-c16".to_string()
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

fn setup(root: &Path) -> (EditorService, PathBuf) {
    let source = root.join("sample.png");
    fixture_png(&source);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    service
        .install_person_provider_for_test(Arc::new(WholePerson))
        .unwrap();
    service.set_warp_provider_for_test(Arc::new(TestWarpProvider::new(
        "fixture-warp-c16",
        synthetic_front_observations(),
    )));
    (service, source)
}

fn baseline_imaging_id(service: &EditorService) -> String {
    service.committed().unwrap().imaging_id().to_string()
}

fn preview_carries_warp(service: &EditorService, seq: u64) -> (bool, String) {
    let viewport = ViewportSignature {
        width: 96,
        height: 64,
        pan_x: 0,
        pan_y: 0,
        dpr_milli: 1000,
    };
    let task = match service
        .request_preview(seq, viewport, RenderTarget::Full)
        .unwrap()
    {
        PreviewDecision::Start(task) => task,
        other => panic!("unexpected preview decision {other:?}"),
    };
    let has_warp = task.warp.is_some();
    let id = task.plan_id.clone();
    let frame = service.execute_preview(&task).unwrap();
    assert!(
        service
            .complete_preview(task.token, Ok(frame))
            .events
            .iter()
            .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
    );
    (has_warp, id)
}

#[test]
fn warp_confirm_changes_identity_and_travels_with_preview_ticket() {
    let root = dir("warp-e2e");
    let (service, _source) = setup(&root);
    let base_id = baseline_imaging_id(&service);

    // 未确认前：预览票无形变附件，身份为基线。
    let (has_warp_before, _) = preview_carries_warp(&service, 1);
    assert!(!has_warp_before, "no warp attachment before confirmation");

    // 人像 → 形变几何候选 → 确认。
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    let detection = service.request_warp_candidates().unwrap();
    assert_eq!(
        detection.candidates.len(),
        1,
        "single warp geometry candidate"
    );
    assert_eq!(detection.candidates[0].anchors.len(), 6);

    let mut controls = [0.0f64; 5];
    controls[4] = 40.0; // 腰身宽
    let confirmed = service.confirm_warp(true, controls, Vec::new()).unwrap();
    assert_eq!(confirmed.document.warp.as_ref().unwrap().controls[4], 40.0);
    assert!(confirmed.object_id.starts_with("warp-"));
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    // 确认后：预览票携带形变附件。形变绑定进的是配方/计划身份，
    // 而非上游快照身份（与皮肤同构），所以这里核对票内证据与身份非空。
    let (has_warp_after, plan_id) = preview_carries_warp(&service, 2);
    assert!(has_warp_after, "confirmed warp must travel with the ticket");
    assert_ne!(plan_id, "");
    assert_ne!(plan_id, base_id, "warp must change the plan identity");

    // 停用后：身份回到基线，票不再带形变。
    let _ = service.disable_warp().unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    assert_eq!(
        baseline_imaging_id(&service),
        base_id,
        "disable restores identity"
    );
    let (has_warp_disabled, _) = preview_carries_warp(&service, 3);
    assert!(!has_warp_disabled);
}

#[test]
fn warp_confirm_without_candidate_fails_closed() {
    let root = dir("warp-failclosed");
    let (service, _source) = setup(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    // 未请求形变候选就确认：必须拒绝，不留半成品。
    assert!(service.confirm_warp(true, [0.0; 5], Vec::new()).is_err());
    assert!(service.document().unwrap().warp.is_none());
}

#[test]
fn reselect_new_source_invalidates_warp_candidate() {
    let root = dir("warp-stale");
    let (service, source) = setup(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_warp_candidates().unwrap();
    // 改编辑会使候选代次失效：旧几何不得被确认。
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".to_string(),
                value: lumicraft_core::ParamValue::F32(0.5),
            }],
        )
        .unwrap();
    let _ = service.draft_commit(token).unwrap();
    // 源或其他编辑推进代次后，旧几何候选不得再被确认挂到新输入上。
    assert!(service.confirm_warp(true, [0.0; 5], Vec::new()).is_err());
    let _ = source;
}

#[test]
fn manual_only_draft_commit_history_and_cold_open_need_no_analysis() {
    use lumicraft_core::{LiquifyStroke, Point};
    use lumicraft_service::{EditPatch, Observation};

    let root = dir("manual-only");
    let source = root.join("manual.png");
    fixture_png(&source);
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(std::slice::from_ref(&source)).unwrap();
    let capture = |seq, observation| {
        let target = RenderTarget::Full;
        let vp = ViewportSignature {
            width: 96,
            height: 64,
            pan_x: 0,
            pan_y: 0,
            dpr_milli: 1000,
        };
        let PreviewDecision::Start(task) = service
            .request_preview_observed(seq, vp, target, observation)
            .unwrap()
        else {
            panic!("frame not admitted");
        };
        let frame = service.execute_preview(&task).unwrap();
        let evidence = (
            task.warp.is_some(),
            task.plan_id.clone(),
            frame.pixels.rgba.clone(),
        );
        assert!(
            service
                .complete_preview(task.token, Ok(frame))
                .events
                .iter()
                .any(|event| matches!(event, PreviewEvent::FrameAccepted(_)))
        );
        evidence
    };
    let base = capture(1, Observation::After);
    let patch = |x| EditPatch::Liquify {
        index: 0,
        stroke: LiquifyStroke {
            radius: 12.0,
            strength: 0.5,
            points: vec![Point::new(30.0, 28.0), Point::new(x, 28.0)],
        },
    };
    let revision = service.revision().unwrap();
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(token, 1, 1, &[patch(34.0)])
        .unwrap();
    let draft = capture(2, Observation::After);
    assert!(draft.0);
    assert_ne!(draft.2, base.2);
    assert_eq!(capture(3, Observation::Before), base);
    assert!(service.document().unwrap().warp.is_none());
    assert_eq!(service.revision(), Some(revision));
    service.draft_cancel_intent(1).unwrap();
    assert_eq!(capture(4, Observation::After), base);

    let token = service.begin_gesture_intent(2).unwrap();
    service
        .draft_apply_intent(token, 2, 1, &[patch(36.0)])
        .unwrap();
    service
        .draft_apply_intent(token, 2, 2, &[patch(42.0)])
        .unwrap();
    let final_draft = capture(5, Observation::After);
    service.draft_commit_intent(token, 2).unwrap();
    assert_eq!(service.revision(), Some(revision + 1));
    let slot = service.document().unwrap().warp.unwrap();
    assert!(slot.object_id.is_empty() && !slot.enabled);
    assert_eq!(slot.strokes.len(), 1);
    assert_eq!(slot.strokes[0].points.last(), Some(&Point::new(42.0, 28.0)));
    assert_eq!(capture(6, Observation::After), final_draft);
    assert!(!service.disable_warp().unwrap().changed());
    service.undo().unwrap();
    assert_eq!(capture(7, Observation::After), base);
    service.redo().unwrap();
    assert_eq!(capture(8, Observation::After), final_draft);
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    service.close_archive().unwrap();
    drop(service);

    let cold = EditorService::new();
    cold.attach_archive(&root.join("workspace")).unwrap();
    cold.open_group(&[source]).unwrap();
    assert_eq!(cold.document().unwrap().warp, Some(slot));
    assert_eq!(preview_carries_warp(&cold, 1), (true, final_draft.1));
}

#[test]
fn official_single_and_retired_manifest_keep_original_warp() {
    use lumicraft_service::OutputFormat;
    use lumicraft_service::batch_export::{
        BatchExportRequest, BatchItemState, BatchStart, ExportScope, OutputSize,
    };
    use lumicraft_service::export::{ExportSpec, ExportStart};
    use lumicraft_service::export_manifest::ExportManifestRequest;

    let root = dir("official-warp-export");
    let (service, _) = setup(&root);
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    service.request_warp_candidates().unwrap();
    let mut controls = [0.0; 5];
    controls[4] = 40.0;
    let confirmed = service.confirm_warp(true, controls, Vec::new()).unwrap();
    let snapshot = service.committed().unwrap();
    let variant = service.variant_info().unwrap();
    let viewport = ViewportSignature {
        width: 96,
        height: 64,
        pan_x: 0,
        pan_y: 0,
        dpr_milli: 1000,
    };
    let PreviewDecision::Start(preview) = service
        .request_preview(1, viewport, RenderTarget::Full)
        .unwrap()
    else {
        panic!("预览未接纳");
    };
    let reference = service.execute_preview(&preview).unwrap();
    let single_path = root.join("single.png");
    let ExportStart::Accepted(single) = service
        .submit_export_checked(
            ExportSpec {
                snapshot,
                format: OutputFormat::Png,
                target: single_path.clone(),
            },
            &service.current_binding().unwrap(),
            service.activation_id(),
            &variant.variant_id,
            confirmed.revision,
            &variant.revision_token,
        )
        .unwrap()
    else {
        panic!("单张未接纳");
    };
    assert!(single.warp.is_some());
    assert_eq!(single.plan_id, preview.plan_id);

    let blocked = root.join("collision");
    let alternate = root.join("retry");
    fs::create_dir_all(&blocked).unwrap();
    fs::create_dir_all(&alternate).unwrap();
    fs::write(blocked.join("sample.png"), b"existing-file").unwrap();
    let group = service.workspace_snapshot().unwrap();
    let photo = group.current.unwrap();
    let scope = ExportScope::Selected {
        selected_ids: vec![photo.clone()],
    };
    let manifest = service
        .prepare_export_manifest(&ExportManifestRequest {
            workspace_id: group.id.clone(),
            current_photo_id: photo.clone(),
            activation_id: service.activation_id(),
            scope: scope.clone(),
            intent: 1,
        })
        .unwrap();
    let request = BatchExportRequest {
        workspace_id: group.id,
        current_photo_id: photo.clone(),
        activation_id: service.activation_id(),
        base_revision: confirmed.revision,
        variant_id: Some(variant.variant_id),
        base_revision_token: Some(variant.revision_token),
        target_variants: Vec::new(),
        scope,
        format: OutputFormat::Png,
        size: OutputSize::Original,
        target_dir: blocked.clone(),
        target_file: None,
        manifest_id: Some(manifest.manifest_id),
    };
    let BatchStart::Accepted(batch) = service.export_begin(&request).unwrap() else {
        panic!("清单批项未接纳");
    };
    assert_eq!(
        service.export_ticket_frozen_for_test(&photo).unwrap().1,
        preview.plan_id
    );

    // 票内冻结后，活态改成中性，原对象暂时被移出可读范围。
    assert!(service.disable_warp().unwrap().changed());
    let archive = service.archive().unwrap();
    let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
    conn.execute_batch(
        "CREATE TABLE c16_test_saved AS SELECT * FROM warp_object; DELETE FROM warp_object;",
    )
    .unwrap();
    service.run_export(single.id).unwrap();
    assert_eq!(fs::read(&single_path).unwrap()[25], 6, "有效形变保留 RGBA");
    assert_eq!(
        image::open(single_path).unwrap().to_rgba8().as_raw(),
        &reference.pixels.rgba
    );
    let failed = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        failed.items[0].state,
        BatchItemState::Failed {
            retryable: true,
            ..
        }
    ));
    assert!(
        service
            .export_retry(batch.id, &photo, Some(&alternate))
            .is_err()
    );
    assert_eq!(service.export_status(batch.id).unwrap(), failed);
    assert!(!alternate.join("sample.png").exists());

    conn.execute_batch("INSERT INTO warp_object SELECT * FROM c16_test_saved;")
        .unwrap();
    service
        .export_retry(batch.id, &photo, Some(&alternate))
        .unwrap();
    assert_eq!(
        service.export_ticket_frozen_for_test(&photo).unwrap().1,
        preview.plan_id
    );
    let done = service.export_drive(batch.id).unwrap();
    assert!(matches!(
        done.items[0].state,
        BatchItemState::Published { .. }
    ));
    assert_eq!(
        image::open(alternate.join("sample.png"))
            .unwrap()
            .to_rgba8()
            .as_raw(),
        &reference.pixels.rgba
    );
    assert_eq!(
        fs::read(blocked.join("sample.png")).unwrap(),
        b"existing-file"
    );
}

#[test]
fn candidate_anchors_use_native_source_extent_after_proxy_downscale() {
    let root = dir("fit-vision-anchor");
    let path = root.join("tall.png");
    image::RgbaImage::from_pixel(513, 1409, image::Rgba([40, 60, 110, 255]))
        .save(&path)
        .unwrap();
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service.open_group(&[path]).unwrap();
    service
        .install_person_provider_for_test(Arc::new(WholePerson))
        .unwrap();
    service.set_warp_provider_for_test(Arc::new(TestWarpProvider::new(
        "asymmetric-proxy-c16",
        synthetic_front_observations(),
    )));
    service.request_person_candidates().unwrap();
    service.confirm_person("person-1", 0.0).unwrap();
    let detection = service.request_warp_candidates().unwrap();
    let anchors = &detection.candidates[0].anchors;
    // Nose (0.50, 0.55) 归一化坐标；期待原尺寸，不拿相同算法计算参考。
    // 眼睛各以自身中心为锚后鼻锚不再是固定下标，按部位查找。
    let nose = anchors
        .iter()
        .find(|a| a.feature.as_str() == "noseWidth")
        .expect("nose anchor present");
    assert!((nose.x - 256.5).abs() <= 1e-9);
    assert!((nose.y - 634.05).abs() <= 1e-9);
}

#[test]
fn c16_actual_region_budget_selects_smaller_tiles_or_rejects_before_output() {
    use lumicraft_core::{LiquifyStroke, PixelRegion, Point, WarpSlot};
    use lumicraft_service::budget::BudgetConfig;
    use lumicraft_service::faults::FaultInjector;
    let root = dir("warp-work-budget");
    let file = root.join("asymmetric.png");
    let (width, height) = (384, 288);
    image::RgbaImage::from_fn(width, height, |x, y| {
        image::Rgba([
            (x * 17 + y * 7) as u8,
            (x * 3 + y * 11) as u8,
            (x * 5 + y * 31) as u8,
            255,
        ])
    })
    .save(&file)
    .unwrap();
    let service_at = |max_work_bytes| {
        let service = EditorService::with_config(
            BudgetConfig {
                max_work_bytes,
                ..BudgetConfig::default()
            },
            FaultInjector::none(),
        );
        service.open(&file).unwrap();
        service
            .apply_warp_slot(WarpSlot::manual(vec![LiquifyStroke {
                radius: 21.0,
                strength: 0.22,
                points: vec![Point::new(113.5, 113.5), Point::new(154.5, 129.5)],
            }]))
            .unwrap();
        service
    };
    let request = |service: &EditorService, r: PixelRegion| {
        let target = RenderTarget::Region(r);
        let v = ViewportSignature {
            width: r.width,
            height: r.height,
            pan_x: i32::try_from(r.x).unwrap(),
            pan_y: i32::try_from(r.y).unwrap(),
            dpr_milli: 1000,
        };
        let PreviewDecision::Start(task) = service.request_preview(1, v, target).unwrap() else {
            panic!("no preview ticket")
        };
        let result = service.execute_preview(&task);
        let completed = service.complete_preview(task.token, result);
        completed.events
    };
    let fixed = PixelRegion {
        x: 101,
        y: 97,
        width: 96,
        height: 80,
    };
    let normal = service_at(7_000_000);
    let tight = service_at(2_810_000);
    let pixels = |ev: Vec<PreviewEvent>| {
        ev.into_iter()
            .find_map(|e| match e {
                PreviewEvent::FrameAccepted(f) => Some(f.pixels.rgba.clone()),
                _ => None,
            })
            .expect("missing delivered pixels")
    };
    let ref_bytes = pixels(request(&normal, fixed));
    assert_eq!(
        pixels(request(&tight, fixed)),
        ref_bytes,
        "pressure changes layout, never pixels"
    );
    let stages = |s: &EditorService, stage: &str| {
        s.trace_events()
            .into_iter()
            .filter_map(|e| (e.stage == stage).then_some(e.detail))
            .collect::<Vec<_>>()
    };
    let normal_tile = stages(&normal, "warp.tiles");
    let tight_tile = stages(&tight, "warp.tiles");
    eprintln!(
        "default {normal_tile:?}, pressure {tight_tile:?}; reads {:?}",
        stages(&tight, "warp.tile_read")
    );
    assert!(normal_tile[0].contains("tile=256x256"));
    assert!(tight_tile[0].contains("tile=128x128"));
    assert!(tight.budget_snapshot().peak_work <= 2_810_000);
    assert_eq!(
        tight.budget_snapshot().work,
        u64::from(width) * u64::from(height) * 16 + tight.block_cache_stats().bytes
    );

    // 同一成像确认的 Original PNG 采用不同合法行带，读回完全一致。
    let output = |svc: &EditorService, name: &str| {
        let path = root.join(name);
        let lumicraft_service::ExportStart::Accepted(task) = svc
            .submit_export(lumicraft_service::ExportSpec {
                snapshot: svc.committed().unwrap(),
                format: lumicraft_service::OutputFormat::Png,
                target: path.clone(),
            })
            .unwrap()
        else {
            panic!("no export ticket")
        };
        svc.run_export(task.id).unwrap();
        assert_eq!(fs::read(&path).unwrap()[25], 6, "RGBA output");
        image::open(path).unwrap().to_rgba8()
    };
    assert_eq!(output(&normal, "normal.png"), output(&tight, "tight.png"));
    let default_bands = stages(&normal, "warp.export_band");
    let pressure_bands = stages(&tight, "warp.export_band");
    eprintln!("Original bands: default={default_bands:?} pressure={pressure_bands:?}");
    assert_ne!(default_bands, pressure_bands);

    let hard = service_at(2_700_000);
    let large = PixelRegion {
        x: 31,
        y: 13,
        width: 300,
        height: 240,
    };
    let fail = request(&hard, large);
    assert!(
        !fail
            .iter()
            .any(|e| matches!(e, PreviewEvent::FrameAccepted(_)))
    );
    assert!(stages(&hard, "warp.tiles").is_empty() && stages(&hard, "warp.tile_read").is_empty());
    assert_eq!(
        hard.budget_snapshot().work,
        u64::from(width) * u64::from(height) * 16
    );
    assert!(hard.budget_snapshot().rejects > 0);
}

#[test]
fn compared_warped_a_and_neutral_b_render_their_own_bindings() {
    use lumicraft_core::{LiquifyStroke, Point, WarpSlot};
    let root = dir("warp-compared");
    let (service, file) = setup(&root);
    let source = image::open(file).unwrap().to_rgba8();
    let slot = WarpSlot::manual(vec![LiquifyStroke {
        radius: 12.0,
        strength: 0.18,
        points: vec![Point::new(34.5, 26.5), Point::new(46.5, 26.5)],
    }]);
    service.apply_warp_slot(slot).unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let a = service.variant_info().unwrap();
    let group = service.workspace_snapshot().unwrap();
    let b = service
        .variant_save_as(lumicraft_service::VariantRequest {
            workspace_id: group.id,
            photo_id: group.current.unwrap(),
            activation_id: service.activation_id(),
            variant_id: Some(a.variant_id.clone()),
            name: Some("中性侧".to_string()),
            abandon: false,
            target_variant_id: None,
        })
        .unwrap()
        .variant;
    service
        .apply_warp_slot(WarpSlot::manual(Vec::new()))
        .unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));
    let opened = service.compare_open(&a.variant_id, &b.variant_id).unwrap();
    let window = lumicraft_core::PixelRegion {
        x: 19,
        y: 13,
        width: 44,
        height: 37,
    };
    let target = RenderTarget::Region(window);
    let left = service
        .compare_frame(opened.session_id, 0, 1, target)
        .unwrap();
    let right = service
        .compare_frame(opened.session_id, 1, 1, target)
        .unwrap();
    let (meta_a, pixels_a) = lumicraft_service::frame::decode_compare(&left).unwrap();
    let (meta_b, pixels_b) = lumicraft_service::frame::decode_compare(&right).unwrap();
    assert_ne!(meta_a.plan_id, meta_b.plan_id);
    assert_ne!(pixels_a, pixels_b);
    let exact_neutral =
        image::imageops::crop_imm(&source, window.x, window.y, window.width, window.height)
            .to_image();
    assert_eq!(pixels_b, exact_neutral.as_raw());
    assert!(
        service.document().unwrap().warp.unwrap().neutral(),
        "comparison never writes current B"
    );
}

#[test]
fn partial_vision_groups_and_exact_confirmation_leave_no_half_writes() {
    use lumicraft_service::warp_analysis::P_JAW;
    for face_only in [true, false] {
        let root = dir("partial-geometry");
        let (service, file) = setup(&root);
        let mut obs = synthetic_front_observations();
        obs.retain(|o| (o.part <= P_JAW) == face_only);
        service.set_warp_provider_for_test(Arc::new(TestWarpProvider::new("partial-c16", obs)));
        service.request_person_candidates().unwrap();
        service.confirm_person("person-1", 0.0).unwrap();
        let detection = service.request_warp_candidates().unwrap();
        let granted = &detection.candidates[0];
        let want = if face_only {
            // 左右眼各一，共享眼大小控制值；其余各一。
            vec!["eyeSize", "eyeSize", "noseWidth", "mouthWidth", "jawWidth"]
        } else {
            vec!["waistWidth"]
        };
        assert_eq!(
            granted
                .anchors
                .iter()
                .map(|a| a.feature.as_str())
                .collect::<Vec<_>>(),
            want
        );
        let activation = service.activation_id();
        let revision = service.revision().unwrap();
        let seal = Some((activation, revision, granted.handle.as_str()));
        assert!(
            service
                .confirm_warp_checked(true, [0.0; 5], Some((activation, revision, "wrong")))
                .is_err()
        );
        let token = service.begin_gesture_intent(1).unwrap();
        assert!(service.confirm_warp_checked(true, [0.0; 5], seal).is_err());
        let _ = service.draft_cancel_intent(1).unwrap();
        assert!(service.draft_commit_intent(token, 1).is_ok());
        let archive = service.archive().unwrap();
        let conn = rusqlite::Connection::open(archive.db_path()).unwrap();
        conn.execute_batch("CREATE TRIGGER warp_write_fail BEFORE INSERT ON warp_object BEGIN SELECT RAISE(ABORT,'test'); END;").unwrap();
        assert!(service.confirm_warp_checked(true, [0.0; 5], seal).is_err());
        let entries: u32 = conn
            .query_row("SELECT count(*) FROM warp_object", [], |r| r.get(0))
            .unwrap();
        assert_eq!((service.revision(), entries), (Some(revision), 0));
        assert!(service.document().unwrap().warp.is_none());
        conn.execute_batch("DROP TRIGGER warp_write_fail;").unwrap();
        let confirmed = service.confirm_warp_checked(true, [0.0; 5], seal).unwrap();
        let mut impossible = confirmed.document.warp.unwrap();
        impossible.controls[if face_only { 4 } else { 1 }] = 20.0;
        assert!(service.apply_warp_slot(impossible).is_err());
        assert_eq!(service.revision(), Some(revision + 1));
        assert_eq!(
            service
                .confirmed_warp_parts(activation, revision + 1)
                .unwrap(),
            want
        );
        drop(conn);
        drop(archive);
        service.close_archive().unwrap();
        drop(service);
        let cold = EditorService::new();
        cold.attach_archive(&root.join("workspace")).unwrap();
        cold.open_group(&[file]).unwrap();
        assert_eq!(
            cold.confirmed_warp_parts(cold.activation_id(), revision + 1)
                .unwrap(),
            want
        );
    }
}
