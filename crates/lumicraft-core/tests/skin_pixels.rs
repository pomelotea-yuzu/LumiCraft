//! C15 · 限域精修的像素、保护、顺序与跨块一致性。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use lumicraft_core::analysis::AnalysisRequestKey;
use lumicraft_core::grid::PixelRegion;
use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, CoverageMap, CoverageRect, EditDocument, Framing, ImageVersions,
    ImagingSnapshot, LocalRegion, PERSON_COVERAGE_RESULT_TYPE, PERSON_MAPPING_VERSION,
    PERSON_MASK_SCHEMA_VERSION, PersonMaskBinding, PersonMaskRef, RegionGeometry, RenderPlan,
    RenderTarget, SKIN_ENGINE_VERSION, SKIN_HALO, SKIN_MAPPING_VERSION, SKIN_MASK_SCHEMA_VERSION,
    SKIN_RESULT_VERSION, SkinBinding, SkinMask, SkinMaskRef, SkinParams, SkinSlot, SkinSpot,
    SourceIdentity, SourceKind, SourceStages, execute_plan_with_stages, input_footprint_for,
};
use lumicraft_core::{ColorMix, CurveChannel, CurvePoint, Curves, ParamSet, ToneCurve};

fn snapshot() -> ImagingSnapshot {
    ImagingSnapshot {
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
        source: SourceIdentity::new("c".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: vec![LocalRegion {
            id: 1,
            enabled: true,
            geometry: RegionGeometry::Person {
                object_id: "pm-fixture".to_string(),
                strokes: Vec::new(),
            },
            params: ParamSet::default(),
        }],
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: SKIN_ENGINE_VERSION.to_string(),
            source_interpretation: "1".to_string(),
            raw_mapping: None,
            codec_policy: "2".to_string(),
        },
        revision: 1,
    }
}

fn key(source: &str, develop: &str, result: &str, size: (u32, u32)) -> AnalysisRequestKey {
    AnalysisRequestKey {
        source_hex: source.to_string(),
        develop_key: develop.to_string(),
        source_size: size,
        result_type: result.to_string(),
        provider_version: "c15-fixture".to_string(),
        spec_version: ANALYSIS_SPEC_VERSION,
    }
}

fn person_binding(source: &str, develop: &str, size: (u32, u32)) -> PersonMaskBinding {
    let rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: size.0,
        y1: size.1,
    };
    let coverage = CoverageMap::new(
        key(source, develop, PERSON_COVERAGE_RESULT_TYPE, size),
        1,
        1,
        rect,
        vec![1.0].into(),
    )
    .unwrap();
    let mut reference = PersonMaskRef {
        object_id: "pm-fixture".to_string(),
        schema: PERSON_MASK_SCHEMA_VERSION,
        source_hex: source.to_string(),
        develop_key: develop.to_string(),
        source_size: size,
        rect,
        width: 1,
        height: 1,
        content_id: coverage.content_id().to_string(),
        mapping_version: PERSON_MAPPING_VERSION,
        provider_version: "c15-fixture".to_string(),
        os_version: "fixture".to_string(),
    };
    reference.content_id = coverage.content_id().to_string();
    PersonMaskBinding::new(reference, coverage).unwrap()
}

fn skin_binding(source: &str, develop: &str, size: (u32, u32), exclusion: &[u8]) -> SkinBinding {
    let rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: size.0,
        y1: size.1,
    };
    let coverage = CoverageMap::new(
        key(
            source,
            develop,
            lumicraft_core::SKIN_COVERAGE_RESULT_TYPE,
            size,
        ),
        size.0,
        size.1,
        rect,
        vec![1.0; (size.0 * size.1) as usize].into(),
    )
    .unwrap();
    let reference = SkinMaskRef {
        object_id: "skin-fixture".to_string(),
        schema: SKIN_MASK_SCHEMA_VERSION,
        source_hex: source.to_string(),
        develop_key: develop.to_string(),
        source_size: size,
        rect,
        width: size.0,
        height: size.1,
        content_id: coverage.content_id().to_string(),
        mapping_version: SKIN_MAPPING_VERSION,
        result_version: SKIN_RESULT_VERSION,
        provider_version: "c15-fixture".to_string(),
        os_version: "fixture".to_string(),
        person_object_id: "pm-fixture".to_string(),
        person_content_id: "fixture".to_string(),
    };
    let mask = SkinMask::new(reference, coverage, exclusion.to_vec().into()).unwrap();
    SkinBinding::new(
        mask,
        SkinParams {
            smooth: 0.8,
            cool_warm: 0.35,
            reduce_red: 0.2,
        },
        Vec::new(),
        Vec::new(),
    )
}

fn input(size: (u32, u32)) -> WorkingImage {
    let mut samples = vec![0f32; (size.0 * size.1 * 4) as usize];
    for y in 0..size.1 {
        for x in 0..size.0 {
            let at = ((y * size.0 + x) * 4) as usize;
            let base = 0.1 + x as f32 * 0.02 + (y % 3) as f32 * 0.01;
            samples[at] = base + 0.01;
            samples[at + 1] = base;
            samples[at + 2] = base - 0.01;
            samples[at + 3] = 1.0;
        }
    }
    WorkingImage::from_samples(size.0, size.1, (size.0 * 4) as usize, samples).unwrap()
}

fn render(
    snapshot: &ImagingSnapshot,
    person: &PersonMaskBinding,
    skin: &SkinBinding,
    target: RenderTarget,
    image: &WorkingImage,
) -> WorkingImage {
    let plan = RenderPlan::compile_with_skin(snapshot, target, &[], Some(person), None, Some(skin))
        .unwrap();
    let stages = SourceStages::of(&plan, image);
    execute_plan_with_stages(&plan, image, 1_000_000, stages.as_ref()).unwrap()
}

#[test]
fn skin_effect_is_limited_and_stitches_across_blocks() {
    let size = (16u32, 16u32);
    let mut base = snapshot();
    base.local_regions = vec![LocalRegion {
        id: 1,
        enabled: true,
        geometry: RegionGeometry::Person {
            object_id: "pm-fixture".to_string(),
            strokes: Vec::new(),
        },
        params: ParamSet::default(),
    }];
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let mut exclusion = vec![0u8; (size.0 * size.1) as usize];
    for y in 4..6 {
        for x in 4..6 {
            exclusion[(y * size.0 + x) as usize] = 1;
        }
    }
    let skin = skin_binding(&source, &develop, size, &exclusion);
    let image = input(size);
    let full = render(&base, &person, &skin, RenderTarget::Full, &image);
    let left = render(
        &base,
        &person,
        &skin,
        RenderTarget::Region(PixelRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 16,
        }),
        &image,
    );
    let right = render(
        &base,
        &person,
        &skin,
        RenderTarget::Region(PixelRegion {
            x: 8,
            y: 0,
            width: 8,
            height: 16,
        }),
        &image,
    );
    for y in 0..16 {
        for x in 0..16 {
            let expect = if x < 8 {
                left.pixel(x, y).unwrap()
            } else {
                right.pixel(x - 8, y).unwrap()
            };
            let actual = full.pixel(x, y).unwrap();
            for channel in 0..3 {
                assert!(
                    (expect[channel] - actual[channel]).abs() < 1e-6,
                    "跨块不一致 {x},{y}"
                );
            }
        }
    }
    for y in 4..6 {
        for x in 4..6 {
            let before = image.pixel(x, y).unwrap();
            let after = full.pixel(x, y).unwrap();
            for channel in 0..3 {
                assert!(
                    (before[channel] - after[channel]).abs() < 1e-6,
                    "保护区被改写 {x},{y}"
                );
            }
        }
    }
    let changed = (0..16).any(|y| {
        (0..16).any(|x| {
            let before = image.pixel(x, y).unwrap();
            let after = full.pixel(x, y).unwrap();
            (before[0] - after[0]).abs() > 1e-4
        })
    });
    assert!(changed, "柔肤/肤色必须在实际区域生效");
}

#[test]
fn neutral_skin_does_not_change_identity_or_pixels() {
    let size = (8u32, 8u32);
    let base = snapshot();
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let neutral = SkinBinding::new(
        skin_binding(&source, &develop, size, &[0u8; 64])
            .mask()
            .clone(),
        SkinParams::identity(),
        Vec::new(),
        Vec::new(),
    );
    let image = input(size);
    let plain = RenderPlan::compile_with_person_and_local_lut(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
    )
    .unwrap();
    let with = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&neutral),
    )
    .unwrap();
    assert_eq!(plain.imaging_id, with.imaging_id, "全中性不追加成像身份");
    assert!(
        !with
            .recipe()
            .steps()
            .contains(&lumicraft_core::PlanStep::SkinRefinement)
    );
    let stages = SourceStages::of(&with, &image);
    let out = execute_plan_with_stages(&with, &image, 1_000_000, stages.as_ref()).unwrap();
    for y in 0..8 {
        for x in 0..8 {
            assert_eq!(out.pixel(x, y).unwrap(), image.pixel(x, y).unwrap());
        }
    }
}

#[test]
fn exclusion_change_alone_changes_imaging_identity() {
    let size = (8u32, 8u32);
    let base = snapshot();
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let a = skin_binding(&source, &develop, size, &[0u8; 64]);
    let mut exclusion = vec![0u8; 64];
    exclusion[0] = 1;
    let b = skin_binding(&source, &develop, size, &exclusion);
    let pa = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&a),
    )
    .unwrap();
    let pb = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&b),
    )
    .unwrap();
    assert_ne!(pa.imaging_id, pb.imaging_id);
    assert_ne!(pa.plan_id, pb.plan_id);
    assert_eq!(pa.develop_key(), pb.develop_key(), "精修不改变显影前缀");
}

#[test]
fn document_v7_roundtrip_preserves_skin_slot() {
    let mut doc = EditDocument::baseline();
    doc.skin = Some(SkinSlot {
        object_id: "skin-local".to_string(),
        provider_version: "fixture".to_string(),
        person_object_id: "pm-local".to_string(),
        enabled: true,
        params: SkinParams {
            smooth: 0.4,
            cool_warm: -0.1,
            reduce_red: 0.2,
        },
        strokes: Vec::new(),
        spots: vec![SkinSpot {
            id: 1,
            x: 4.5,
            y: 4.5,
            radius: 3.0,
            donor: Some((8.5, 4.5)),
        }],
    });
    doc.schema = doc.effective_schema();
    let json = doc.to_json().unwrap();
    let restored = EditDocument::from_json(&json).unwrap();
    assert_eq!(restored, doc);
    assert_eq!(doc.schema, 7);
}

#[test]
fn cold_tile_read_set_upper_bound_includes_skin_halo() {
    let size = (32u32, 32u32);
    let base = snapshot();
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let skin = skin_binding(&source, &develop, size, &[0u8; 1024]);
    let plan = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&skin),
    )
    .unwrap();
    let tile = PixelRegion {
        x: 16,
        y: 16,
        width: 16,
        height: 16,
    };
    let fp = input_footprint_for(
        &plan,
        lumicraft_core::Extent::new(size.0, size.1),
        tile,
        false,
    )
    .unwrap();
    assert!(
        fp.source.x <= tile.x.saturating_sub(SKIN_HALO),
        "冷区域读集必须包含柔肤 halo（上界 {fp:?}）"
    );
    // 块右缘贴着源边界，右侧 halo 被裁掉；宽度至少要覆盖左侧 halo。
    assert!(
        fp.source.width >= tile.width + SKIN_HALO,
        "读集宽度必须覆盖 halo（上界 {fp:?}）"
    );
    assert!(!fp.conservative, "已知依赖不应保守扩到全域");
}

#[test]
fn skin_binding_changes_invalidate_tiled_block_cache_key() {
    let size = (8u32, 8u32);
    let base = snapshot();
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let a = skin_binding(&source, &develop, size, &[0u8; 64]);
    let b = SkinBinding::new(
        a.mask().clone(),
        SkinParams {
            smooth: 0.2,
            ..a.params()
        },
        Vec::new(),
        Vec::new(),
    );
    let pa = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&a),
    )
    .unwrap();
    let pb = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&b),
    )
    .unwrap();
    assert_ne!(
        pa.recipe().canonical_no_local(),
        pb.recipe().canonical_no_local(),
        "改精修参数必须失效分块缓存键"
    );
}

#[test]
fn cool_warm_and_reduce_red_act_independently() {
    let size = (8u32, 8u32);
    let base = snapshot();
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let mask = skin_binding(&source, &develop, size, &[0u8; 64])
        .mask()
        .clone();
    let make = |params: SkinParams| SkinBinding::new(mask.clone(), params, Vec::new(), Vec::new());
    let image = input(size);
    let plain = render(
        &base,
        &person,
        &make(SkinParams::identity()),
        RenderTarget::Full,
        &image,
    );
    let warm = render(
        &base,
        &person,
        &make(SkinParams {
            cool_warm: 0.9,
            ..SkinParams::identity()
        }),
        RenderTarget::Full,
        &image,
    );
    let red = render(
        &base,
        &person,
        &make(SkinParams {
            reduce_red: 0.9,
            ..SkinParams::identity()
        }),
        RenderTarget::Full,
        &image,
    );
    let delta = |a: &WorkingImage, b: &WorkingImage, ch: usize| -> f32 {
        (0..8)
            .flat_map(|y| (0..8).map(move |x| (x, y)))
            .map(|(x, y)| (a.pixel(x, y).unwrap()[ch] - b.pixel(x, y).unwrap()[ch]).abs())
            .fold(0.0f32, f32::max)
    };
    assert!(delta(&warm, &plain, 0) > 1e-5, "冷暖必须改变红通道");
    assert!(delta(&warm, &plain, 2) > 1e-5, "冷暖必须改变蓝通道");
    assert!(
        delta(&warm, &plain, 1) < delta(&warm, &plain, 0),
        "冷暖对绿通道的幅度应小于红/蓝"
    );
    assert!(delta(&red, &plain, 0) > 1e-5, "减红必须改变红通道");
    assert!(delta(&red, &plain, 2) < 1e-6, "减红不应改变蓝通道");
    assert!(delta(&warm, &red, 0) > 1e-5, "两项调节不得互相替代");
}

#[test]
fn skin_spot_rejects_bad_donor_but_accepts_valid_one() {
    let spot = SkinSpot {
        id: 1,
        x: 8.5,
        y: 8.5,
        radius: 3.0,
        donor: Some((2.5, 2.5)),
    };
    assert!(spot.validate((16, 16)).is_ok());
    for bad in [(16.0, 2.5), (2.5, 16.0), (-0.5, 2.5), (f32::NAN, 2.5)] {
        let mut invalid = spot.clone();
        invalid.donor = Some(bad);
        assert!(
            invalid.validate((16, 16)).is_err(),
            "坏供体 {bad:?} 必须拒绝"
        );
    }
    let mut no_donor = spot;
    no_donor.donor = None;
    assert!(
        no_donor.validate((16, 16)).is_ok(),
        "无供体即无写入，保留原值"
    );
}

#[test]
fn skin_stage_sits_after_c08_and_before_curves() {
    let size = (8u32, 8u32);
    let mut base = snapshot();
    base.curves.set(
        CurveChannel::Rgb,
        Some(ToneCurve {
            interpolation: lumicraft_core::CurveInterpolation::default(),
            points: vec![
                CurvePoint { x: 0, y: 0 },
                CurvePoint { x: 2048, y: 2600 },
                CurvePoint { x: 4096, y: 4096 },
            ],
        }),
    );
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let skin = skin_binding(&source, &develop, size, &[0u8; 64]);
    let plan = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&skin),
    )
    .unwrap();
    let steps = plan.recipe().steps();
    let skin_at = steps
        .iter()
        .position(|s| *s == lumicraft_core::PlanStep::SkinRefinement)
        .unwrap();
    assert!(
        steps[skin_at..].contains(&lumicraft_core::PlanStep::Curves),
        "精修必须在曲线之前: {steps:?}"
    );
    assert!(steps[..skin_at].iter().all(|s| {
        !matches!(
            s,
            lumicraft_core::PlanStep::Curves
                | lumicraft_core::PlanStep::LocalLut
                | lumicraft_core::PlanStep::ColorMix
        )
    }));
}

#[test]
fn budget_rejection_fails_before_any_pixel_is_written() {
    let size = (16u32, 16u32);
    let base = snapshot();
    let develop = base.develop_key();
    let source = base.source.as_hex().to_string();
    let person = person_binding(&source, &develop, size);
    let skin = skin_binding(&source, &develop, size, &[0u8; 256]);
    let plan = RenderPlan::compile_with_skin(
        &base,
        RenderTarget::Full,
        &[],
        Some(&person),
        None,
        Some(&skin),
    )
    .unwrap();
    let image = input(size);
    let stages = SourceStages::of(&plan, &image);
    let err = execute_plan_with_stages(&plan, &image, 64, stages.as_ref()).unwrap_err();
    assert!(
        matches!(err, lumicraft_core::ExecError::OverBudget { .. }),
        "预算不足必须在分配前明确失败，得到 {err:?}"
    );
}
