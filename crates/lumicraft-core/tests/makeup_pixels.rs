//! C17 · 美妆混色顺序、硬排除、目标一致性与块贡献键。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation
)]

use lumicraft_core::analysis::AnalysisRequestKey;
use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, ColorMix, CoverageMap, CoverageRect, Curves, Framing, ImageVersions,
    ImagingSnapshot, LocalRegion, MAKEUP_ENGINE_VERSION, MAKEUP_MAPPING_VERSION,
    MAKEUP_RESULT_VERSION, MakeupBinding, MakeupMask, MakeupMaskRef, MakeupParams, MakeupPart,
    PERSON_COVERAGE_RESULT_TYPE, PERSON_MAPPING_VERSION, PERSON_MASK_SCHEMA_VERSION, ParamSet,
    PersonMaskBinding, PersonMaskRef, PixelRegion, RegionGeometry, RenderPlan, RenderTarget,
    SourceIdentity, SourceKind, SourceStages, execute_plan_with_stages,
};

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
            engine: MAKEUP_ENGINE_VERSION.to_string(),
            source_interpretation: "1".to_string(),
            raw_mapping: None,
            codec_policy: "2".to_string(),
        },
        revision: 1,
    }
}

fn dev() -> String {
    snapshot().develop_key()
}

fn key(result: &str, size: (u32, u32)) -> AnalysisRequestKey {
    AnalysisRequestKey {
        source_hex: "c".repeat(64),
        develop_key: dev(),
        source_size: size,
        result_type: result.to_string(),
        provider_version: "c17-fixture".to_string(),
        spec_version: ANALYSIS_SPEC_VERSION,
    }
}

fn person(size: (u32, u32)) -> PersonMaskBinding {
    let rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: size.0,
        y1: size.1,
    };
    let coverage = CoverageMap::new(
        key(PERSON_COVERAGE_RESULT_TYPE, size),
        1,
        1,
        rect,
        vec![1.0].into(),
    )
    .unwrap();
    let reference = PersonMaskRef {
        object_id: "pm-fixture".to_string(),
        schema: PERSON_MASK_SCHEMA_VERSION,
        source_hex: "c".repeat(64),
        develop_key: dev(),
        source_size: size,
        rect,
        width: 1,
        height: 1,
        content_id: coverage.content_id().to_string(),
        mapping_version: PERSON_MAPPING_VERSION,
        provider_version: "c17-fixture".to_string(),
        os_version: "fixture".to_string(),
    };
    PersonMaskBinding::new(reference, coverage).unwrap()
}

fn binding(size: (u32, u32), params: MakeupParams, hole: bool) -> MakeupBinding {
    let rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: size.0,
        y1: size.1,
    };
    let coverage = CoverageMap::new(
        key(lumicraft_core::MAKEUP_COVERAGE_RESULT_TYPE, size),
        size.0,
        size.1,
        rect,
        vec![1.0; (size.0 * size.1) as usize].into(),
    )
    .unwrap();
    let reference = MakeupMaskRef {
        object_id: "makeup-fixture".to_string(),
        schema: lumicraft_core::MAKEUP_MASK_SCHEMA_VERSION,
        source_hex: "c".repeat(64),
        develop_key: dev(),
        source_size: size,
        rect,
        width: size.0,
        height: size.1,
        lip_content_id: coverage.content_id().to_string(),
        blush_content_id: String::new(),
        mapping_version: MAKEUP_MAPPING_VERSION,
        result_version: MAKEUP_RESULT_VERSION,
        provider_version: "c17-fixture".to_string(),
        os_version: "fixture".to_string(),
        person_object_id: "pm-fixture".to_string(),
        person_content_id: "person-content".to_string(),
        person_range_id: "range-fixture".to_string(),
        interpretation: 1,
    };
    let mut lip_exclusion = vec![0u8; (size.0 * size.1) as usize];
    if hole {
        // 非整数映射处的孔洞：像素中心落在 (8,8)，只排除样点 8/8/9/9。
        lip_exclusion[8 * size.0 as usize + 8] = 1;
        lip_exclusion[8 * size.0 as usize + 9] = 1;
        lip_exclusion[9 * size.0 as usize + 8] = 1;
        lip_exclusion[9 * size.0 as usize + 9] = 1;
    }
    let mask = MakeupMask::new(
        reference,
        [Some(coverage), None],
        [lip_exclusion, vec![0u8; (size.0 * size.1) as usize]],
    )
    .unwrap();
    MakeupBinding::new(mask, params)
}

fn input(size: (u32, u32)) -> WorkingImage {
    let mut samples = vec![0f32; (size.0 * size.1 * 4) as usize];
    for y in 0..size.1 {
        for x in 0..size.0 {
            let at = ((y * size.0 + x) * 4) as usize;
            samples[at] = 0.12 + x as f32 * 0.002;
            samples[at + 1] = 0.10;
            samples[at + 2] = 0.08;
            samples[at + 3] = 0.73;
        }
    }
    WorkingImage::from_samples(size.0, size.1, (size.0 * 4) as usize, samples).unwrap()
}

fn render(target: RenderTarget, binding: &MakeupBinding, image: &WorkingImage) -> WorkingImage {
    let plan = RenderPlan::compile_with_makeup(
        &snapshot(),
        target,
        &[],
        Some(&person((image.width(), image.height()))),
        None,
        None,
        None,
        Some(binding),
    )
    .unwrap();
    let stages = SourceStages::of(&plan, image);
    execute_plan_with_stages(&plan, image, 1_000_000, stages.as_ref()).unwrap()
}

#[test]
fn neutral_binding_leaves_identity_and_pixels_untouched() {
    let size = (16, 16);
    let image = input(size);
    let neutral = binding(size, MakeupParams::neutral(), false);
    let active = binding(
        size,
        MakeupParams {
            lip: 1.0,
            blush: 0.0,
        },
        false,
    );
    let base_plan = RenderPlan::compile_with_makeup(
        &snapshot(),
        RenderTarget::Full,
        &[],
        Some(&person(size)),
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let neutral_plan = RenderPlan::compile_with_makeup(
        &snapshot(),
        RenderTarget::Full,
        &[],
        Some(&person(size)),
        None,
        None,
        None,
        Some(&neutral),
    )
    .unwrap();
    assert_eq!(base_plan.plan_id, neutral_plan.plan_id);
    assert_ne!(base_plan.plan_id, {
        RenderPlan::compile_with_makeup(
            &snapshot(),
            RenderTarget::Full,
            &[],
            Some(&person(size)),
            None,
            None,
            None,
            Some(&active),
        )
        .unwrap()
        .plan_id
    });
    let plain = render(RenderTarget::Full, &neutral, &image);
    for y in 0..size.1 {
        for x in 0..size.0 {
            for channel in 0..4 {
                assert_eq!(
                    plain.pixel(x, y).unwrap()[channel],
                    image.pixel(x, y).unwrap()[channel]
                );
            }
        }
    }
}

#[test]
fn full_and_region_targets_agree_on_overlap_and_keep_alpha() {
    let size = (16, 16);
    let image = input(size);
    let binding = binding(
        size,
        MakeupParams {
            lip: 0.85,
            blush: 0.0,
        },
        false,
    );
    let full = render(RenderTarget::Full, &binding, &image);
    let region = render(
        RenderTarget::Region(PixelRegion {
            x: 4,
            y: 4,
            width: 8,
            height: 8,
        }),
        &binding,
        &image,
    );
    let mut changed = 0usize;
    for y in 0..8 {
        for x in 0..8 {
            for channel in 0..4 {
                assert_eq!(
                    full.pixel(x + 4, y + 4).unwrap()[channel],
                    region.pixel(x, y).unwrap()[channel],
                    "同配方目标必须逐通道相等"
                );
            }
            assert_eq!(region.pixel(x, y).unwrap()[3], 0.73, "alpha 原样保留");
            if (full.pixel(x + 4, y + 4).unwrap()[0] - image.pixel(x + 4, y + 4).unwrap()[0]).abs()
                > 1e-6
            {
                changed += 1;
            }
        }
    }
    assert!(changed > 20, "目标核心必须实际显色");
}

#[test]
fn hard_hole_is_zero_after_interpolation_and_key_only_bites_covered_region() {
    let size = (16, 16);
    let hole = binding(
        size,
        MakeupParams {
            lip: 1.0,
            blush: 0.0,
        },
        true,
    );
    let image = input(size);
    let rendered = render(RenderTarget::Full, &hole, &image);
    assert_eq!(
        rendered.pixel(8, 8).unwrap()[0],
        image.pixel(8, 8).unwrap()[0]
    );
    assert!(rendered.pixel(4, 4).unwrap()[0] > image.pixel(4, 4).unwrap()[0]);

    let mut affected = Vec::new();
    hole.extend_key_for_region(
        &mut affected,
        PixelRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        },
    );
    let mut unrelated = Vec::new();
    hole.extend_key_for_region(
        &mut unrelated,
        PixelRegion {
            x: 100,
            y: 100,
            width: 8,
            height: 8,
        },
    );
    assert_eq!(affected.len(), 1);
    assert_eq!(unrelated.len(), 0);
    let reset = binding(size, MakeupParams::neutral(), true);
    let mut after_reset = Vec::new();
    reset.extend_key_for_region(
        &mut after_reset,
        PixelRegion {
            x: 0,
            y: 0,
            width: 8,
            height: 8,
        },
    );
    assert_eq!(after_reset.len(), 0, "旧贡献归零也改变块键");
    let _ = MakeupPart::all();
}
