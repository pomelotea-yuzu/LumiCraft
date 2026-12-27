//! C14-04：确认人物区与本地 LUT 共用一张配方时，LUT 必须先于局部增益。
//!
//! 期望值由测试独立按 sRGB 三线性查表与 `2^EV` 局部增益计算，不调用被测
//! 的 `LocalLutBinding::apply` 或 `LocalOps` 产生参考。覆盖内、覆盖外与反序
//! 对照都来自同一组输入样点。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::default_trait_access,
    clippy::float_cmp,
    clippy::needless_range_loop,
    clippy::too_many_lines
)]

use std::sync::Arc;

use lumicraft_core::{
    ANALYSIS_SPEC_VERSION, AnalysisRequestKey, CoverageMap, CoverageRect, Framing, GradientEnd,
    ImageVersions, ImagingSnapshot, LOCAL_LUT_INTERPRETATION, LocalLutRef, LocalRegion,
    LocalRegion as Region, LutCube, PERSON_COVERAGE_RESULT_TYPE, PERSON_DOCUMENT_SCHEMA_VERSION,
    PERSON_ENGINE_VERSION, PERSON_MAPPING_VERSION, PERSON_MASK_SCHEMA_VERSION, PersonMaskBinding,
    PersonMaskRef, RegionGeometry, RenderPlan, RenderTarget, SourceIdentity, SourceKind,
    VerifiedLut, WorkingImage, execute_plan,
};

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn asymmetric_cube() -> Arc<LutCube> {
    let mut samples = Vec::with_capacity(24);
    for b in 0..2usize {
        for g in 0..2usize {
            for r in 0..2usize {
                samples.push(0.05 + 0.85 * r as f32 + 0.03 * g as f32);
                samples.push(0.10 + 0.55 * g as f32 - 0.02 * r as f32);
                samples.push(0.20 + 0.35 * b as f32 + 0.04 * r as f32);
            }
        }
    }
    Arc::new(LutCube::new(2, samples.into()).unwrap())
}

fn encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

fn decode(code: f32) -> f32 {
    if code <= 0.040_45 {
        code / 12.92
    } else {
        ((code + 0.055) / 1.055).powf(2.4)
    }
}

/// 独立三线性采样；表按 (B,G,R) 存放，R 轴最快。
fn look(cube: &LutCube, code: [f32; 3]) -> [f32; 3] {
    let lerp = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    let mut corners = [[0.0f32; 3]; 8];
    let mut at = 0;
    for b in 0..2usize {
        for g in 0..2usize {
            for r in 0..2usize {
                let base = ((b * 2 + g) * 2 + r) * 3;
                corners[at] = [
                    cube.samples[base],
                    cube.samples[base + 1],
                    cube.samples[base + 2],
                ];
                at += 1;
            }
        }
    }
    let mut out = [0.0; 3];
    for channel in 0..3 {
        let c00 = lerp(corners[0][channel], corners[1][channel], code[0]);
        let c10 = lerp(corners[2][channel], corners[3][channel], code[0]);
        let c01 = lerp(corners[4][channel], corners[5][channel], code[0]);
        let c11 = lerp(corners[6][channel], corners[7][channel], code[0]);
        let c0 = lerp(c00, c10, code[1]);
        let c1 = lerp(c01, c11, code[1]);
        out[channel] = lerp(c0, c1, code[2]);
    }
    out
}

fn lut_first(rgb: [f32; 3], strength: f32) -> [f32; 3] {
    let code = [encode(rgb[0]), encode(rgb[1]), encode(rgb[2])];
    let sampled = look(&asymmetric_cube(), code);
    [
        rgb[0] * (1.0 - strength) + decode(sampled[0]) * strength,
        rgb[1] * (1.0 - strength) + decode(sampled[1]) * strength,
        rgb[2] * (1.0 - strength) + decode(sampled[2]) * strength,
    ]
}

fn close(got: f32, want: f32) -> bool {
    (got - want).abs() <= 3e-5 * want.abs().max(1.0)
}

fn person_binding(
    source_hex: &str,
    develop_key: &str,
    size: (u32, u32),
    object_id: &str,
) -> PersonMaskBinding {
    let rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: size.0 / 2,
        y1: size.1,
    };
    let width = size.0 / 2;
    let key = AnalysisRequestKey {
        source_hex: source_hex.to_string(),
        develop_key: develop_key.to_string(),
        source_size: size,
        result_type: PERSON_COVERAGE_RESULT_TYPE.to_string(),
        provider_version: "fixture-person-1".to_string(),
        spec_version: ANALYSIS_SPEC_VERSION,
    };
    let coverage = CoverageMap::new(
        key,
        width,
        size.1,
        rect,
        vec![1.0f32; (width * size.1) as usize].into(),
    )
    .unwrap();
    let mut reference = PersonMaskRef {
        object_id: object_id.to_string(),
        schema: PERSON_MASK_SCHEMA_VERSION,
        source_hex: source_hex.to_string(),
        develop_key: develop_key.to_string(),
        source_size: size,
        rect,
        width,
        height: size.1,
        content_id: String::new(),
        mapping_version: PERSON_MAPPING_VERSION,
        provider_version: "fixture-person-1".to_string(),
        os_version: "fixture-os".to_string(),
    };
    reference.content_id = coverage.content_id().to_string();
    PersonMaskBinding::new(reference, coverage).unwrap()
}

#[test]
fn person_local_exposure_consumes_lut_output_and_not_the_reverse() {
    let size = (8u32, 4u32);
    let source_hex = "c".repeat(64);
    let base = ImagingSnapshot {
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
        source: SourceIdentity::new(source_hex.clone()),
        source_kind: SourceKind::Ordinary,
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Default::default(),
        color_mix: Default::default(),
        external_refs: Vec::new(),
        local_lut: Some(LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 80).unwrap()),
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: PERSON_ENGINE_VERSION.to_string(),
            source_interpretation: "1".to_string(),
            raw_mapping: None,
            codec_policy: "2".to_string(),
        },
        revision: 1,
    };
    let develop_key = base.develop_key();
    let binding = person_binding(&source_hex, &develop_key, size, "pm-fixture");
    let mut region = LocalRegion::linear(
        1,
        GradientEnd { x: 0.0, y: 0.0 },
        GradientEnd { x: 1.0, y: 0.0 },
        1.0,
    );
    region.geometry = RegionGeometry::Person {
        object_id: "pm-fixture".to_string(),
        strokes: Vec::new(),
    };
    let mut snapshot = base.clone();
    snapshot.local_regions = vec![region];
    assert!(
        snapshot
            .versions
            .accepts_document_schema(PERSON_DOCUMENT_SCHEMA_VERSION)
    );

    let lut = VerifiedLut::new(asymmetric_cube(), DIGEST, LOCAL_LUT_INTERPRETATION, None).unwrap();
    let plan = RenderPlan::compile_with_person_and_local_lut(
        &snapshot,
        RenderTarget::Full,
        &[],
        Some(&binding),
        Some(std::slice::from_ref(&lut)),
    )
    .unwrap();
    let stages = plan.stages();
    assert!(stages.contains(&"working.local_lut"));
    assert!(stages.contains(&"working.local_adjustments"));

    let mut input = WorkingImage::zeros(size.0, size.1).unwrap();
    for y in 0..size.1 {
        for x in 0..size.0 {
            input.set_pixel(
                x,
                y,
                [
                    0.12 + 0.015 * x as f32,
                    0.30 + 0.01 * y as f32,
                    0.55 - 0.01 * x as f32,
                    1.0,
                ],
            );
        }
    }
    let mut person_base = base.clone();
    person_base.local_regions = snapshot.local_regions.clone();
    person_base.local_lut = None;
    let person_only = RenderPlan::compile_with_person_and_local_lut(
        &person_base,
        RenderTarget::Full,
        &[],
        Some(&binding),
        None,
    )
    .unwrap();
    let lut_only = RenderPlan::compile_with_local_lut(
        &base,
        RenderTarget::Full,
        &[],
        Some(std::slice::from_ref(&lut)),
    )
    .unwrap();
    let combined = execute_plan(&plan, &input, 1_000_000).unwrap();
    let person = execute_plan(&person_only, &input, 1_000_000).unwrap();
    let lut_frame = execute_plan(&lut_only, &input, 1_000_000).unwrap();

    let mut checked_inside = 0;
    let mut checked_outside = 0;
    for y in 0..size.1 {
        for x in 0..size.0 {
            let src = input.pixel(x, y).unwrap();
            let got = combined.pixel(x, y).unwrap();
            let gain = if x < size.0 / 2 { 2.0f32 } else { 1.0 };
            let want = lut_first([src[0], src[1], src[2]], 0.8);
            for channel in 0..3 {
                let want = want[channel] * gain;
                assert!(
                    close(got[channel], want),
                    "({x},{y}) ch{channel}: got {} want {}",
                    got[channel],
                    want
                );
            }
            assert_eq!(got[3], src[3]);
            if gain > 1.0 {
                checked_inside += 1;
                assert_ne!(got, person.pixel(x, y).unwrap(), "覆盖内必须实际吃到 LUT");
                assert_ne!(
                    got,
                    lut_frame.pixel(x, y).unwrap(),
                    "覆盖内必须实际吃到人物曝光"
                );
            } else {
                checked_outside += 1;
                for channel in 0..3 {
                    assert!(close(got[channel], lut_frame.pixel(x, y).unwrap()[channel]));
                }
            }

            // 反序参考（先乘增益再查表）必须与正确顺序有可辨差异。
            let reversed_input = [src[0] * gain, src[1] * gain, src[2] * gain];
            let reversed = lut_first(reversed_input, 0.8);
            if gain > 1.0 {
                assert!(
                    (got[0] - reversed[0]).abs() > 1e-3,
                    "反序必须可辨：({x},{y}) {} vs {}",
                    got[0],
                    reversed[0]
                );
            }
        }
    }
    assert!(checked_inside > 0 && checked_outside > 0);
}

#[test]
fn person_binding_changes_imaging_identity_but_not_develop_key() {
    let size = (8u32, 4u32);
    let source_hex = "d".repeat(64);
    let base = ImagingSnapshot {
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
        source: SourceIdentity::new(source_hex.clone()),
        source_kind: SourceKind::Ordinary,
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Default::default(),
        color_mix: Default::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: PERSON_ENGINE_VERSION.to_string(),
            source_interpretation: "1".to_string(),
            raw_mapping: None,
            codec_policy: "2".to_string(),
        },
        revision: 1,
    };
    let develop_key = base.develop_key();
    let a = person_binding(&source_hex, &develop_key, size, "pm-fixture");
    let b = person_binding(&source_hex, &develop_key, size, "pm-other");
    let mut snapshot = base.clone();
    let mut region = Region::linear(
        1,
        GradientEnd { x: 0.0, y: 0.0 },
        GradientEnd { x: 1.0, y: 0.0 },
        1.0,
    );
    region.geometry = RegionGeometry::Person {
        object_id: "pm-fixture".to_string(),
        strokes: Vec::new(),
    };
    snapshot.local_regions = vec![region];
    let plan_a = RenderPlan::compile_with_person_and_local_lut(
        &snapshot,
        RenderTarget::Full,
        &[],
        Some(&a),
        None,
    )
    .unwrap();
    assert_ne!(a.identity(), b.identity());
    // 文档引用仍是 pm-fixture，换成 pm-other 附件必须在编译边界拒绝。
    assert!(
        RenderPlan::compile_with_person_and_local_lut(
            &snapshot,
            RenderTarget::Full,
            &[],
            Some(&b),
            None
        )
        .is_err()
    );
    assert_eq!(plan_a.develop_key(), develop_key);
}
