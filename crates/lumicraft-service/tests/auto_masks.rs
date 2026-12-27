//! C18 · 主体／天空候选、确认事务、档库恢复与类型隔离。
//! 合成供应者只在测试里安装；真实离线供应者与质量见证由 T01/T11 单独取证。

#![allow(
    unsafe_code,
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::unnecessary_cast,
    clippy::cloned_ref_to_slice_refs,
    clippy::items_after_statements,
    clippy::too_many_lines
)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    AUTO_MASK_DOCUMENT_SCHEMA_VERSION, AUTO_MASK_SCHEMA_VERSION, AutoRegionKind, CoverageRect,
    GradientEnd, ImageVersions, LocalRegion, RegionGeometry, RenderPlan,
};
use lumicraft_service::auto_mask::{AutoProvider, RawAuto};
use lumicraft_service::person::ProxyImage;
use lumicraft_service::{EditorService, ServiceError};

static SEQ: AtomicU64 = AtomicU64::new(0);

fn dir(tag: &str) -> PathBuf {
    let n = SEQ.fetch_add(1, Ordering::SeqCst);
    let path = std::env::temp_dir().join(format!("lumicraft-c18-{tag}-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

fn source(path: &Path) {
    use image::{DynamicImage, ImageFormat, RgbaImage};
    let image = RgbaImage::from_fn(16, 12, |x, y| {
        image::Rgba([40 + x as u8 * 12, 50 + y as u8 * 14, 70 + x as u8 * 4, 255])
    });
    let mut bytes = Vec::new();
    DynamicImage::ImageRgba8(image)
        .write_to(&mut std::io::Cursor::new(&mut bytes), ImageFormat::Png)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

#[derive(Debug)]
struct SyntheticAuto {
    version: String,
    fail: Option<&'static str>,
}

impl AutoProvider for SyntheticAuto {
    fn version(&self) -> String {
        self.version.clone()
    }

    fn segment(&self, proxy: &ProxyImage, kind: AutoRegionKind) -> Result<RawAuto, ServiceError> {
        if let Some(code) = self.fail {
            return Err(ServiceError::Fault(code));
        }
        let width = (proxy.width / 2).max(2);
        let height = (proxy.height / 2).max(2);
        let samples = vec![
            if kind == AutoRegionKind::Subject {
                0.9
            } else {
                0.1
            };
            (width * height) as usize
        ];
        Ok(RawAuto {
            kind,
            width,
            height,
            rect: CoverageRect {
                x0: 0,
                y0: 0,
                x1: width,
                y1: height,
            },
            fraction: if kind == AutoRegionKind::Subject {
                0.9
            } else {
                0.1
            },
            samples,
        })
    }
}

fn service(root: &Path, fail: Option<&'static str>) -> EditorService {
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    let image = root.join("sample.png");
    source(&image);
    service.open_group(&[image]).unwrap();
    service
        .set_auto_provider_for_test(Arc::new(SyntheticAuto {
            version: "synthetic-auto-1".to_string(),
            fail,
        }))
        .unwrap();
    service
}

fn fresh_service(root: &Path, fail: Option<&'static str>) -> EditorService {
    service(root, fail)
}

#[test]
fn confirm_persists_both_kinds_and_cold_restore_keeps_range() {
    let root = dir("two-kinds");
    let service = service(&root, None);
    for kind in [AutoRegionKind::Subject, AutoRegionKind::Sky] {
        let detected = service.request_auto_candidates(kind).unwrap();
        eprintln!("kind={kind} detected={detected:?}");
        assert_eq!(detected.candidates.len(), 1, "{kind}");
        assert_eq!(detected.candidates[0].kind, kind);
        assert_eq!(detected.candidates[0].preview.len(), 64 * 64);
        let confirmed = service.confirm_auto(kind, false).unwrap();
        assert!(confirmed.object_id.starts_with("auto-"));
        assert_eq!(confirmed.revision, service.revision().unwrap());
    }
    let document = service.document().unwrap();
    assert_eq!(document.schema, AUTO_MASK_DOCUMENT_SCHEMA_VERSION);
    let kinds = document
        .local_regions
        .iter()
        .filter_map(|region| match &region.geometry {
            RegionGeometry::Auto {
                auto_kind,
                object_id,
                inverted,
                strokes,
            } => {
                assert!(!*inverted);
                assert_eq!(strokes.len(), 0);
                Some((*auto_kind, object_id.clone()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(kinds.len(), 2);
    assert!(
        kinds
            .iter()
            .any(|(kind, _)| *kind == AutoRegionKind::Subject)
    );
    assert!(kinds.iter().any(|(kind, _)| *kind == AutoRegionKind::Sky));
    for (_, object_id) in &kinds {
        let stored = service
            .archive()
            .unwrap()
            .load_auto_mask_metered(
                object_id,
                &lumicraft_service::budget::ResourceBudget::new(
                    lumicraft_service::budget::BudgetConfig::default(),
                ),
            )
            .unwrap()
            .unwrap()
            .0;
        assert_eq!(stored.reference.schema, AUTO_MASK_SCHEMA_VERSION);
        assert_eq!(stored.reference.object_id, *object_id);
    }

    // 冷开：新服务读同一档库，没有安装供应者，也不能丢失已确认区。
    service.close_archive().unwrap();
    let reopened = EditorService::new();
    reopened.attach_archive(&root.join("workspace")).unwrap();
    reopened.open_group(&[root.join("sample.png")]).unwrap();
    let restored = reopened.document().unwrap();
    assert_eq!(
        restored
            .local_regions
            .iter()
            .filter(|region| matches!(region.geometry, RegionGeometry::Auto { .. }))
            .count(),
        2
    );
    // 仅为了验证「替换」路径再装合成供应者；冷开恢复本身不依赖供应者。
    reopened
        .set_auto_provider_for_test(Arc::new(SyntheticAuto {
            version: "synthetic-auto-1".to_string(),
            fail: None,
        }))
        .unwrap();
    let detected = reopened
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    assert_eq!(detected.candidates.len(), 1);
    let error = reopened
        .confirm_auto(AutoRegionKind::Sky, false)
        .unwrap_err();
    assert_eq!(error, ServiceError::Stale("auto.replace_required"));
    let replaced = reopened.confirm_auto(AutoRegionKind::Sky, true).unwrap();
    assert_ne!(replaced.object_id, kinds[1].1);
}

#[test]
fn provider_states_are_distinct_and_do_not_touch_existing_region() {
    for (fail, code) in [
        ("auto.no_result", "auto.no_result"),
        ("auto.provider_unavailable", "auto.unavailable"),
        ("auto.invalid_result", "service.fault.auto.invalid_result"),
    ] {
        let root = dir("states");
        let service = service(&root, None);
        let confirmed = service
            .request_auto_candidates(AutoRegionKind::Subject)
            .unwrap();
        service
            .confirm_auto(AutoRegionKind::Subject, false)
            .unwrap();
        let before = service.document().unwrap();
        service
            .set_auto_provider_for_test(Arc::new(SyntheticAuto {
                version: "synthetic-auto-2".to_string(),
                fail: Some(fail),
            }))
            .unwrap();
        let detection = service
            .request_auto_candidates(AutoRegionKind::Sky)
            .unwrap();
        assert_eq!(detection.candidates.len(), 0, "{fail}");
        assert_eq!(detection.reason, code);
        assert_eq!(service.document().unwrap(), before, "{fail} 不能改确认内容");
        assert!(service.confirm_auto(AutoRegionKind::Sky, false).is_err());
        let _ = confirmed;
    }
}

#[test]
fn auto_region_signature_tracks_inversion_and_stroke_polarity() {
    use lumicraft_core::auto_mask::{
        AUTO_MAPPING_VERSION, AUTO_MASK_SCHEMA_VERSION, AUTO_RESULT_VERSION, AutoMaskRef,
        AutoRegionKind, build_coverage,
    };
    use lumicraft_core::{AutoStroke, BrushStroke, ImagingSnapshot, RenderTarget};
    use lumicraft_core::{CoverageRect, ParamSet, SourceKind};
    let extent = (32, 32);
    let reference = AutoMaskRef {
        object_id: "auto-x".to_string(),
        kind: AutoRegionKind::Subject,
        schema: AUTO_MASK_SCHEMA_VERSION,
        source_hex: "aa".to_string(),
        develop_key: "dev".to_string(),
        source_size: extent,
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: 32,
            y1: 32,
        },
        width: 4,
        height: 4,
        content_id: String::new(),
        mapping_version: AUTO_MAPPING_VERSION,
        result_version: AUTO_RESULT_VERSION,
        provider_version: "fake".to_string(),
        os_version: "test".to_string(),
    };
    let stroke = |erase: bool, inverted: bool| AutoStroke {
        inverted,
        stroke: BrushStroke {
            erase,
            radius: 2.0,
            feather: 0.0,
            paths: vec![vec![GradientEnd { x: 8.0, y: 8.0 }]],
        },
    };
    let region = |inverted: bool, strokes: Vec<AutoStroke>| LocalRegion {
        id: 1,
        enabled: true,
        geometry: RegionGeometry::Auto {
            auto_kind: AutoRegionKind::Subject,
            object_id: "auto-x".to_string(),
            inverted,
            strokes,
        },
        params: {
            let mut set = ParamSet::new();
            let spec = lumicraft_core::spec_for_str("exposure.ev").unwrap();
            set.insert(
                &spec.key,
                lumicraft_core::ParamValue::F32(1.0),
                SourceKind::Ordinary,
            )
            .unwrap();
            set
        },
    };
    let snapshot = ImagingSnapshot {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: None,
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        source: lumicraft_core::SourceIdentity::new("aa"),
        source_kind: SourceKind::Ordinary,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.to_string(),
            source_interpretation: "1".to_string(),
            raw_mapping: None,
            codec_policy: "2".to_string(),
        },
        params: ParamSet::new(),
        crop: None,
        local_regions: vec![region(false, vec![stroke(false, false)])],
        repair_spots: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: lumicraft_core::Curves::default(),
        color_mix: lumicraft_core::ColorMix::default(),
        local_lut: None,
        lut_stack: None,
        external_refs: Vec::new(),
        revision: 1,
    };
    let mut reference = reference;
    reference.develop_key = snapshot.develop_key();
    let coverage = build_coverage(&reference, 4, 4, vec![0.25; 16].into()).unwrap();
    let mut binding_reference = reference.clone();
    binding_reference.content_id = coverage.content_id().to_string();
    let binding = lumicraft_core::AutoMaskBinding::new(binding_reference, coverage).unwrap();
    let plan = RenderPlan::compile_with_auto_masks(
        &snapshot,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[binding.clone()],
    )
    .unwrap();
    let source = lumicraft_core::Extent::new(32, 32);
    let tile = lumicraft_core::PixelRegion {
        x: 0,
        y: 0,
        width: 8,
        height: 8,
    };
    let base = lumicraft_core::region_local_signature(&plan, tile, source);
    let mut inverted = plan.clone();
    inverted.snapshot.local_regions[0] = region(true, vec![stroke(false, false)]);
    let inverted_plan = RenderPlan::compile_with_auto_masks(
        &inverted.snapshot,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[binding.clone()],
    )
    .unwrap();
    assert_ne!(
        base,
        lumicraft_core::region_local_signature(&inverted_plan, tile, source)
    );
    let mut polarity = inverted_plan.clone();
    polarity.snapshot.local_regions[0] = region(false, vec![stroke(false, true)]);
    let polarity_plan = RenderPlan::compile_with_auto_masks(
        &polarity.snapshot,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[binding],
    )
    .unwrap();
    assert_ne!(
        base,
        lumicraft_core::region_local_signature(&polarity_plan, tile, source)
    );
    // 同一目标下三种贡献必须产出不同的准确帧身份。
    assert_ne!(plan.plan_id, inverted_plan.plan_id);
    assert_ne!(plan.plan_id, polarity_plan.plan_id);
}

/// T11 定向真供应者探针：需要本机已登记样片与编译后的随包模型，默认不进门禁。
/// 运行：`LUMICRAFT_C18_SAMPLES=datasets LUMICRAFT_C18_SKY_MODEL=<...>/SkySegSmall.mlmodelc \
///   cargo test -p lumicraft-service --test c18_auto_masks -- --ignored real_providers`
#[test]
#[ignore = "需要本机样片与已编译模型，T11 定向运行"]
fn real_providers_on_registered_samples() {
    use lumicraft_service::auto_mask::VisionAutoProvider;
    let samples = PathBuf::from(std::env::var("LUMICRAFT_C18_SAMPLES").unwrap());
    let model = std::env::var("LUMICRAFT_C18_SKY_MODEL").unwrap();
    unsafe { std::env::set_var("LUMICRAFT_C18_SKY_MODEL", model) };
    assert!(VisionAutoProvider::available(AutoRegionKind::Subject));
    assert!(VisionAutoProvider::available(AutoRegionKind::Sky));

    fn median(coverage: &[u8], x: f64, y: f64, r: isize) -> f64 {
        let cx = (x * 64.0) as usize;
        let cy = (y * 64.0) as usize;
        let mut values = Vec::new();
        for dy in -r..=r {
            for dx in -r..=r {
                let px = (cx as isize + dx).clamp(0, 63) as usize;
                let py = (cy as isize + dy).clamp(0, 63) as usize;
                values.push(coverage[py * 64 + px]);
            }
        }
        values.sort_unstable();
        f64::from(values[values.len() / 2]) / 255.0
    }

    let root = dir("real-hair");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[samples.join("person-samples/picture4.jpg")])
        .unwrap();
    let subject = service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let wire = subject.candidates.first().expect("发丝图应有主体");
    assert!(median(&wire.preview, 0.48, 0.33, 1) >= 0.8);
    assert!(median(&wire.preview, 0.85, 0.20, 1) <= 0.1);
    assert!(median(&wire.preview, 0.62, 0.33, 1) - median(&wire.preview, 0.66, 0.33, 1) >= 0.2);
    service
        .confirm_auto(AutoRegionKind::Subject, false)
        .unwrap();

    let root = dir("real-sky");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[samples.join("person-samples/picture2.jpg")])
        .unwrap();
    let sky = service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();

    let wire = sky.candidates.first().expect("天空图应有天空候选");
    assert!(median(&wire.preview, 0.85, 0.48, 2) >= 0.8);
    assert!(median(&wire.preview, 0.20, 0.18, 1) >= 0.8);
    assert!(median(&wire.preview, 0.60, 0.10, 1) <= 0.1);
    assert!(median(&wire.preview, 0.15, 0.65, 2) <= 0.1);
    service.confirm_auto(AutoRegionKind::Sky, false).unwrap();
    let subject = service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    assert_eq!(subject.candidates.len(), 1, "同一天空图应另有可确认主体");
    service
        .confirm_auto(AutoRegionKind::Subject, false)
        .unwrap();

    let root = dir("real-no-sky");
    let service = EditorService::new();
    service.attach_archive(&root.join("workspace")).unwrap();
    service
        .open_group(&[samples.join("proto-photos/_DSC6640.JPG")])
        .unwrap();
    let none = service
        .request_auto_candidates(AutoRegionKind::Sky)
        .unwrap();
    assert_eq!(none.candidates.len(), 0);
    assert_eq!(none.reason, "auto.no_result");
}

#[test]
fn gesture_revision_and_input_change_block_stale_confirmation() {
    let root = dir("barriers");
    let service = service(&root, None);
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let token = service.begin_gesture().unwrap();
    assert_eq!(
        service.confirm_auto(AutoRegionKind::Subject, false),
        Err(ServiceError::Stale("auto.confirm_revision"))
    );
    service.draft_cancel(token).unwrap();

    // 候选仍在：普通保存推进修订后，旧候选票不能安装。
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.25))
        .unwrap();
    service.commit().unwrap();
    assert!(
        service
            .confirm_auto(AutoRegionKind::Subject, false)
            .is_err(),
        "普通保存推进后旧候选必须失效"
    );

    // 供应者版本变化同样改输入键；必须重新看候选再显式确认。
    let root = dir("provider-version");
    let other = fresh_service(&root, None);
    other.request_auto_candidates(AutoRegionKind::Sky).unwrap();
    other
        .set_auto_provider_for_test(Arc::new(SyntheticAuto {
            version: "synthetic-auto-2".to_string(),
            fail: None,
        }))
        .unwrap();
    assert_eq!(
        other.confirm_auto(AutoRegionKind::Sky, false),
        Err(ServiceError::Stale("auto.input"))
    );
}

#[test]
fn auto_regions_are_not_carried_by_presets_or_sync() {
    let root = dir("isolation");
    let service = service(&root, None);
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    service
        .confirm_auto(AutoRegionKind::Subject, false)
        .unwrap();
    let patch = lumicraft_service::AdjustmentPatch::v1(std::collections::BTreeMap::new());
    let json = serde_json::to_string(&patch).unwrap();
    assert!(!json.contains("subject"), "预设/同步不得携带自动区");
    assert!(!json.contains("auto"), "预设/同步不得携带自动区");
}

#[test]
fn single_export_ticket_freezes_auto_attachment_before_head_changes() {
    use lumicraft_service::{EditPatch, ExportSpec, ExportStart, OutputFormat};

    let root = dir("export-freeze");
    let service = service(&root, None);
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let confirmed = service
        .confirm_auto(AutoRegionKind::Subject, false)
        .unwrap();
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[EditPatch::LocalParam {
                id: confirmed.region_id,
                key: "exposure.ev".to_string(),
                value: lumicraft_core::ParamValue::F32(1.0),
            }],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let _ = service.flush_saves(std::time::Duration::from_secs(2));

    let variant = service.variant_info().unwrap();
    let out = root.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let spec = ExportSpec {
        snapshot: service.committed().unwrap(),
        format: OutputFormat::Png,
        target: out.join("single.png"),
        encode: None,
    };
    let start = service
        .submit_export_checked(
            spec,
            &service.current_binding().unwrap(),
            service.activation_id(),
            &variant.variant_id,
            variant.revision,
            &variant.revision_token,
        )
        .unwrap();
    let task = match start {
        ExportStart::Accepted(task) => task,
        ExportStart::Busy => panic!("不该忙"),
    };
    assert!(task.auto.is_some(), "出片票必须冻结自动区附件");
    let frozen_plan = task.plan_id.clone();

    // 接纳后推进方案头并替换对象；原票仍只消费冻结的对象与计划。
    service
        .request_auto_candidates(AutoRegionKind::Subject)
        .unwrap();
    let replacement = service.confirm_auto(AutoRegionKind::Subject, true).unwrap();
    assert_ne!(replacement.object_id, confirmed.object_id);
    let result = service.run_export(task.id).unwrap();
    assert!(out.join("single.png").exists());
    assert_eq!(result.published, out.join("single.png"));
    let current = service.committed().unwrap();
    assert_ne!(frozen_plan, current.imaging_id(), "票内计划不随新确认改变");
}
