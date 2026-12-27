//! C13-02：单 LUT 算子的独立像素参考。
//!
//! 期望值由测试按 sRGB 公式与三线性采样独立重写，不调用被测的 `LocalLutBinding::apply`
//! 产生期望；覆盖立方角、非轴向内点、0／中间／满强度、半透明像素、工作域旁路、
//! 扩展表输出与有限码值解码溢出的失败分类。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::float_arithmetic,
    clippy::too_many_arguments,
    clippy::default_trait_access,
    clippy::too_many_lines,
    clippy::cast_sign_loss
)]

use std::sync::Arc;

use lumicraft_core::{
    LOCAL_LUT_INTERPRETATION, LocalLutBinding, LocalLutRef, LutCube, LutError, RenderTarget,
    VerifiedLut,
};

const DIGEST: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn asymmetric_cube() -> Arc<LutCube> {
    // 2×2×2：R 轴最强、G 次之、B 最弱，另有非对称交叉项揭穿轴序错误。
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

fn binding(strength: u8) -> LocalLutBinding {
    let lut = VerifiedLut::new(asymmetric_cube(), DIGEST, LOCAL_LUT_INTERPRETATION, None).unwrap();
    LocalLutBinding::new(lut, strength).unwrap()
}

fn reference_encode(linear: f32) -> f32 {
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

fn reference_decode(code: f32) -> f32 {
    if code <= 0.040_45 {
        code / 12.92
    } else {
        ((code + 0.055) / 1.055).powf(2.4)
    }
}

/// 独立三线性采样：按 (B,G,R) 索引，R 轴最快，逐轴线性插值。
fn reference_look(cube: &LutCube, code: [f32; 3]) -> [f32; 3] {
    let size = 2usize;
    let mut corner = [[0.0f32; 3]; 8];
    let mut index = 0;
    for b in 0..size {
        for g in 0..size {
            for r in 0..size {
                let base = ((b * size + g) * size + r) * 3;
                corner[index] = [
                    cube.samples[base],
                    cube.samples[base + 1],
                    cube.samples[base + 2],
                ];
                index += 1;
            }
        }
    }
    let lerp = |a: f32, b: f32, t: f32| a * (1.0 - t) + b * t;
    let mut out = [0.0; 3];
    for channel in 0..3 {
        let c00 = lerp(corner[0][channel], corner[1][channel], code[0]);
        let c10 = lerp(corner[2][channel], corner[3][channel], code[0]);
        let c01 = lerp(corner[4][channel], corner[5][channel], code[0]);
        let c11 = lerp(corner[6][channel], corner[7][channel], code[0]);
        let c0 = lerp(c00, c10, code[1]);
        let c1 = lerp(c01, c11, code[1]);
        out[channel] = lerp(c0, c1, code[2]);
    }
    out
}

fn close(got: f32, want: f32) -> bool {
    (got - want).abs() <= 3e-6 * want.abs().max(1.0)
}

#[test]
fn spec_matches_independent_reference_at_corners_and_interior() {
    let cube = asymmetric_cube();
    let points = [
        [0.0f32, 0.0, 0.0],
        [1.0, 1.0, 1.0],
        [0.18, 0.5, 0.9],
        [0.037, 0.61, 0.24],
    ];
    for strength in [100u8, 45, 1] {
        let step = binding(strength);
        let mix = f32::from(strength) / 100.0;
        for point in points {
            let encoded = [
                reference_encode(point[0]),
                reference_encode(point[1]),
                reference_encode(point[2]),
            ];
            let looked = reference_look(&cube, encoded);
            let want = [
                point[0] * (1.0 - mix) + reference_decode(looked[0]) * mix,
                point[1] * (1.0 - mix) + reference_decode(looked[1]) * mix,
                point[2] * (1.0 - mix) + reference_decode(looked[2]) * mix,
            ];
            let mut got = point;
            step.apply(&mut got).unwrap();
            for channel in 0..3 {
                assert!(
                    close(got[channel], want[channel]),
                    "strength {strength} point {point:?} ch{channel}: {} vs {}",
                    got[channel],
                    want[channel]
                );
            }
        }
    }
}

#[test]
fn domain_bypass_and_finite_failures_are_classified() {
    let step = binding(100);
    // 有限但越界整组旁路，保留工作高光。
    let mut highlight = [1.4f32, 0.5, -0.1];
    step.apply(&mut highlight).unwrap();
    assert_eq!(highlight, [1.4, 0.5, -0.1]);
    // 非有限输入报错而不是旁路。
    let mut nan = [f32::NAN, 0.5, 0.5];
    assert_eq!(step.apply(&mut nan), Err(LutError::NonFiniteInput));

    // 有限码值在解码时溢出必须明确失败。
    let mut samples = Vec::with_capacity(24);
    for _ in 0..8 {
        samples.extend_from_slice(&[1.0e20f32, 0.0, 0.0]);
    }
    let overflow = VerifiedLut::new(
        Arc::new(LutCube::new(2, samples.into()).unwrap()),
        DIGEST,
        LOCAL_LUT_INTERPRETATION,
        None,
    )
    .unwrap();
    let step = LocalLutBinding::new(overflow, 100).unwrap();
    let mut rgb = [1.0f32, 1.0, 1.0];
    assert_eq!(step.apply(&mut rgb), Err(LutError::NonFiniteDecode));
}

#[test]
fn reference_validation_and_zero_strength_contract() {
    assert!(
        LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 0)
            .unwrap()
            .validate()
            .is_ok()
    );
    assert_eq!(
        LocalLutRef::new("A".repeat(64), LOCAL_LUT_INTERPRETATION, 10).unwrap_err(),
        LutError::InvalidDigest
    );
}

#[test]
fn composite_and_local_lut_share_one_recipe_and_missing_binding_is_rejected() {
    use lumicraft_core::{
        AnalysisRequestKey, AuxImage, COMPOSITE_COVERAGE_RESULT_TYPE, CompositeBinding,
        CoverageMap, CoverageRect, Framing, ImageVersions, ImagingSnapshot, PixelRegion,
        RenderPlan, RenderTarget, SourceIdentity, SourceKind,
    };

    let mut snap = ImagingSnapshot {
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
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Default::default(),
        color_mix: Default::default(),
        external_refs: Vec::new(),
        local_lut: Some(LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 60).unwrap()),
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    };
    let cube = asymmetric_cube();
    let aux = Arc::new(
        AuxImage::new(
            8,
            6,
            vec![[0.7f32, 0.4, 0.6, 0.5]; 48]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .into(),
            (8, 6),
        )
        .unwrap(),
    );
    let key = AnalysisRequestKey {
        source_hex: "c".repeat(64),
        develop_key: snap.develop_key(),
        source_size: (8, 6),
        result_type: COMPOSITE_COVERAGE_RESULT_TYPE.into(),
        provider_version: "fixture-1".into(),
        spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
    };
    let coverage = Arc::new(
        CoverageMap::new(
            key.clone(),
            2,
            2,
            CoverageRect {
                x0: 2,
                y0: 1,
                x1: 6,
                y1: 5,
            },
            vec![1.0f32, 0.5, 0.25, 0.0].into(),
        )
        .unwrap(),
    );
    let composite = CompositeBinding {
        lut: Arc::new(
            LutCube::new(
                2,
                vec![
                    0.9, 0.1, 0.2, 0.1, 0.1, 0.2, 0.9, 0.7, 0.2, 0.1, 0.1, 0.2, 0.9, 0.7, 0.9, 0.1,
                    0.1, 0.2, 0.9, 0.7, 0.9, 0.7, 0.9, 0.2,
                ]
                .into(),
            )
            .unwrap(),
        ),
        aux,
        coverage,
        strength: 0.75,
    };
    let lut = VerifiedLut::new(cube, DIGEST, LOCAL_LUT_INTERPRETATION, None).unwrap();

    let full = RenderPlan::compile_with_composite_and_local_lut(
        &snap,
        RenderTarget::Full,
        &[],
        &composite,
        &key,
        Some(std::slice::from_ref(&lut)),
    )
    .unwrap();
    let region = RenderPlan::compile_with_composite_and_local_lut(
        &snap,
        RenderTarget::Region(PixelRegion {
            x: 1,
            y: 1,
            width: 2,
            height: 2,
        }),
        &[],
        &composite,
        &key,
        Some(std::slice::from_ref(&lut)),
    )
    .unwrap();
    assert_eq!(full.imaging_id, region.imaging_id);
    assert_ne!(full.plan_id, region.plan_id);
    let stages = full.stages();
    assert!(stages.contains(&"working.composite"));
    assert!(stages.contains(&"working.local_lut"));
    assert!(
        full.steps
            .iter()
            .position(|s| matches!(s, lumicraft_core::PlanStep::Composite))
            .unwrap()
            < full
                .steps
                .iter()
                .position(|s| matches!(s, lumicraft_core::PlanStep::LocalLut))
                .unwrap()
    );

    // 只缺一个实际附件就拒绝，不降级为无组合。
    assert!(
        RenderPlan::compile_with_composite_and_local_lut(
            &snap,
            RenderTarget::Full,
            &[],
            &composite,
            &key,
            None,
        )
        .is_err()
    );
    snap.local_lut = None;
    assert!(
        RenderPlan::compile_with_composite_and_local_lut(
            &snap,
            RenderTarget::Full,
            &[],
            &composite,
            &key,
            Some(std::slice::from_ref(&lut)),
        )
        .is_ok()
    );
}

#[test]
fn one_recipe_executes_full_region_and_fit_with_independent_reference() {
    use lumicraft_core::{
        ImageVersions, PixelRegion, RenderTarget, SourceIdentity, WorkingImage, execute_plan,
    };

    let cube = asymmetric_cube();
    let lut = VerifiedLut::new(cube, DIGEST, LOCAL_LUT_INTERPRETATION, None).unwrap();
    let mut snap = lumicraft_core::ImagingSnapshot {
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
        source: SourceIdentity::new("t".repeat(64)),
        source_kind: lumicraft_core::SourceKind::Ordinary,
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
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
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    };
    let (w, h) = (12u32, 8u32);
    let mut input = WorkingImage::zeros(w, h).unwrap();
    for y in 0..h {
        for x in 0..w {
            input.set_pixel(
                x,
                y,
                [
                    0.08 + 0.05 * x as f32,
                    0.12 + 0.04 * y as f32,
                    0.22 + 0.02 * (x + y) as f32,
                    0.5,
                ],
            );
        }
    }
    let reference_at = |rgb: [f32; 3]| -> [f32; 3] {
        let encoded = [
            reference_encode(rgb[0]),
            reference_encode(rgb[1]),
            reference_encode(rgb[2]),
        ];
        let looked = reference_look(&asymmetric_cube(), encoded);
        [
            rgb[0] * 0.2 + reference_decode(looked[0]) * 0.8,
            rgb[1] * 0.2 + reference_decode(looked[1]) * 0.8,
            rgb[2] * 0.2 + reference_decode(looked[2]) * 0.8,
        ]
    };

    let region = PixelRegion {
        x: 2,
        y: 1,
        width: 6,
        height: 4,
    };
    let targets = [
        RenderTarget::Full,
        RenderTarget::Region(region),
        RenderTarget::Fit {
            width: 6,
            height: 4,
        },
    ];
    let mut first_id = String::new();
    for target in targets {
        let plan = lumicraft_core::RenderPlan::compile_with_local_lut(
            &snap,
            target,
            &[],
            Some(std::slice::from_ref(&lut)),
        )
        .unwrap();
        if first_id.is_empty() {
            first_id = plan.imaging_id.clone();
        } else {
            assert_eq!(plan.imaging_id, first_id);
        }
        let output = execute_plan(&plan, &input, 1_000_000).unwrap();
        // Fit 目标含重采样，不能拿最近邻源点做参考；只核身份与目标尺寸。
        if let RenderTarget::Fit { .. } = target {
            assert_eq!(output.width(), 6);
            assert_eq!(output.height(), 4);
            continue;
        }
        let region = match target {
            RenderTarget::Region(region) => Some(region),
            _ => None,
        };
        for (ox, oy) in [(0, 0), (1, 2), (output.width() - 1, output.height() - 1)] {
            let (sx, sy) = match region {
                Some(r) => (r.x + ox, r.y + oy),
                None => (ox, oy),
            };
            let source = input.pixel(sx, sy).unwrap();
            let got = output.pixel(ox, oy).unwrap();
            let want = reference_at([source[0], source[1], source[2]]);
            for c in 0..3 {
                assert!(
                    close(got[c], want[c]),
                    "target {target:?} ({ox},{oy}) ch{c}: {} vs {}",
                    got[c],
                    want[c]
                );
            }
            assert_eq!(got[3], source[3]);
        }
    }

    // 零强度与无槽的同目标身份和像素一致。
    snap.local_lut = Some(LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 0).unwrap());
    let zero =
        lumicraft_core::RenderPlan::compile_with_local_lut(&snap, RenderTarget::Full, &[], None)
            .unwrap();
    snap.local_lut = None;
    let none =
        lumicraft_core::RenderPlan::compile_with_local_lut(&snap, RenderTarget::Full, &[], None)
            .unwrap();
    assert_eq!(zero.plan_id, none.plan_id);
    assert_eq!(
        execute_plan(&zero, &input, 1_000_000).unwrap().pixel(3, 2),
        execute_plan(&none, &input, 1_000_000).unwrap().pixel(3, 2)
    );
}

#[test]
fn sub_8bit_pre_quantization_differences_survive_in_working_f32() {
    use lumicraft_core::{ImageVersions, SourceIdentity, WorkingImage, execute_plan};

    // 两张表相差 1/1020（约 0.25 个 8-bit 阶）：8-bit 成片相同，工作 f32 必须不同。
    let mut a = Vec::with_capacity(24);
    let mut b = Vec::with_capacity(24);
    for i in 0..8usize {
        let base = i as f32 / 7.0 * 0.8 + 0.05;
        a.extend_from_slice(&[base, 0.5, 1.0 - base]);
        b.extend_from_slice(&[base + 1.0 / 1020.0, 0.5, 1.0 - base]);
    }
    let lut_a = VerifiedLut::new(
        Arc::new(LutCube::new(2, a.into()).unwrap()),
        DIGEST,
        LOCAL_LUT_INTERPRETATION,
        None,
    )
    .unwrap();
    let lut_b = VerifiedLut::new(
        Arc::new(LutCube::new(2, b.into()).unwrap()),
        "1".repeat(64),
        LOCAL_LUT_INTERPRETATION,
        None,
    )
    .unwrap();
    let step_a = LocalLutBinding::new(lut_a.clone(), 100).unwrap();
    let step_b = LocalLutBinding::new(lut_b.clone(), 100).unwrap();

    let mut rgb_a = [0.18f32, 0.5, 0.82];
    let mut rgb_b = rgb_a;
    step_a.apply(&mut rgb_a).unwrap();
    step_b.apply(&mut rgb_b).unwrap();
    let delta = (rgb_a[0] - rgb_b[0]).abs();
    assert!(delta > 0.0, "量化前 f32 差值必须存在");
    assert!(delta < 1.0 / 255.0, "差值小于一个 8-bit 阶");
    // 量化到 8-bit 后应相同，证明只有工作 f32 能分辨。
    let byte = |v: f32| (v * 255.0).round() as u8;
    assert_eq!(byte(rgb_a[0]), byte(rgb_b[0]));

    let make_snapshot = |reference: LocalLutRef| lumicraft_core::ImagingSnapshot {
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
        source: SourceIdentity::new("q".repeat(64)),
        source_kind: lumicraft_core::SourceKind::Ordinary,
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: Default::default(),
        color_mix: Default::default(),
        external_refs: Vec::new(),
        local_lut: Some(reference),
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    };
    let ref_a = LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 100).unwrap();
    let ref_b = LocalLutRef::new("1".repeat(64), LOCAL_LUT_INTERPRETATION, 100).unwrap();
    let plan_a = lumicraft_core::RenderPlan::compile_with_local_lut(
        &make_snapshot(ref_a),
        RenderTarget::Full,
        &[],
        Some(std::slice::from_ref(&lut_a)),
    )
    .unwrap();
    let plan_b = lumicraft_core::RenderPlan::compile_with_local_lut(
        &make_snapshot(ref_b),
        RenderTarget::Full,
        &[],
        Some(std::slice::from_ref(&lut_b)),
    )
    .unwrap();
    let mut input = WorkingImage::zeros(1, 1).unwrap();
    input.set_pixel(0, 0, [0.18, 0.5, 0.82, 1.0]);
    let out_a = execute_plan(&plan_a, &input, 16).unwrap();
    let out_b = execute_plan(&plan_b, &input, 16).unwrap();
    assert_ne!(out_a.pixel(0, 0).unwrap()[0], out_b.pixel(0, 0).unwrap()[0]);
}

#[test]
fn finite_decode_overflow_fails_execution_without_a_frame() {
    use lumicraft_core::{ExecError, ImageVersions, SourceIdentity, WorkingImage, execute_plan};

    let mut samples = Vec::with_capacity(24);
    for _ in 0..8 {
        samples.extend_from_slice(&[1.0e20f32, 0.0, 0.0]);
    }
    let lut = VerifiedLut::new(
        Arc::new(LutCube::new(2, samples.into()).unwrap()),
        DIGEST,
        LOCAL_LUT_INTERPRETATION,
        None,
    )
    .unwrap();
    let snapshot = lumicraft_core::ImagingSnapshot {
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
        source: SourceIdentity::new("f".repeat(64)),
        source_kind: lumicraft_core::SourceKind::Ordinary,
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: lumicraft_core::Framing::NEUTRAL,
        curves: Default::default(),
        color_mix: Default::default(),
        external_refs: Vec::new(),
        local_lut: Some(LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 100).unwrap()),
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    };
    let plan = lumicraft_core::RenderPlan::compile_with_local_lut(
        &snapshot,
        RenderTarget::Full,
        &[],
        Some(std::slice::from_ref(&lut)),
    )
    .unwrap();
    let mut input = WorkingImage::zeros(1, 1).unwrap();
    input.set_pixel(0, 0, [0.9, 0.5, 0.2, 1.0]);
    let error = execute_plan(&plan, &input, 16).unwrap_err();
    assert!(
        matches!(error, ExecError::Lut(_)),
        "失败必须经共享分派向上返回: {error}"
    );
    // 输入仍是原值，没有“看起来正常”的部分帧被留下。
    assert_eq!(input.pixel(0, 0).unwrap(), [0.9, 0.5, 0.2, 1.0]);
}

#[test]
fn composite_and_lut_match_independent_samples_and_reject_wrong_bindings() {
    use lumicraft_core::{
        AnalysisRequestKey, AuxImage, COMPOSITE_COVERAGE_RESULT_TYPE, CompositeBinding,
        CoverageMap, CoverageRect, Framing, ImageVersions, ImagingSnapshot, SourceIdentity,
        SourceKind, WorkingImage, execute_plan,
    };

    let w = 8u32;
    let h = 6u32;
    let snap = ImagingSnapshot {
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
        source: SourceIdentity::new("p".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params: Default::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Default::default(),
        color_mix: Default::default(),
        external_refs: Vec::new(),
        local_lut: Some(LocalLutRef::new(DIGEST, LOCAL_LUT_INTERPRETATION, 75).unwrap()),
        lut_stack: None,
        composition: None,
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    };
    let mut input = WorkingImage::zeros(w, h).unwrap();
    let mut aux_data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            input.set_pixel(
                x,
                y,
                [
                    0.1 + 0.03 * x as f32,
                    0.2 + 0.04 * y as f32,
                    0.3 + 0.02 * (x + y) as f32,
                    1.0,
                ],
            );
            let a = if x < 3 {
                0.25
            } else if x < 5 {
                0.5
            } else {
                1.0
            };
            aux_data.extend_from_slice(&[0.7, 0.4 + 0.01 * y as f32, 0.6, a]);
        }
    }
    let aux = Arc::new(AuxImage::new(w, h, aux_data.into(), (w, h)).unwrap());
    let key = AnalysisRequestKey {
        source_hex: "p".repeat(64),
        develop_key: snap.develop_key(),
        source_size: (w, h),
        result_type: COMPOSITE_COVERAGE_RESULT_TYPE.into(),
        provider_version: "fixture-9".into(),
        spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
    };
    let coverage = Arc::new(
        CoverageMap::new(
            key.clone(),
            2,
            2,
            CoverageRect {
                x0: 2,
                y0: 1,
                x1: 6,
                y1: 5,
            },
            vec![1.0f32, 0.5, 0.25, 0.0].into(),
        )
        .unwrap(),
    );
    let binding = CompositeBinding {
        lut: Arc::new(
            LutCube::new(
                2,
                vec![
                    0.9, 0.1, 0.2, 0.1, 0.1, 0.2, 0.9, 0.7, 0.2, 0.1, 0.1, 0.2, 0.9, 0.7, 0.9, 0.1,
                    0.1, 0.2, 0.9, 0.7, 0.9, 0.7, 0.9, 0.2,
                ]
                .into(),
            )
            .unwrap(),
        ),
        aux: aux.clone(),
        coverage: coverage.clone(),
        strength: 0.75,
    };
    let single =
        VerifiedLut::new(asymmetric_cube(), DIGEST, LOCAL_LUT_INTERPRETATION, None).unwrap();

    // C30 复合段已独立验证；这里取它的准确帧作为本轮新增单 LUT 段的输入。
    let mut base_snap = snap.clone();
    base_snap.local_lut = None;
    let composite_only = lumicraft_core::RenderPlan::compile_with_composite(
        &base_snap,
        RenderTarget::Full,
        &[],
        &binding,
        &key,
    )
    .unwrap();
    let base = execute_plan(&composite_only, &input, 1_000_000).unwrap();

    let combined = lumicraft_core::RenderPlan::compile_with_composite_and_local_lut(
        &snap,
        RenderTarget::Full,
        &[],
        &binding,
        &key,
        Some(std::slice::from_ref(&single)),
    )
    .unwrap();
    let out = execute_plan(&combined, &input, 1_000_000).unwrap();

    // 单 LUT 段独立参考：量化前 f32，覆盖外/内/过渡样点都核对。
    let mut checked = 0;
    for y in 0..h {
        for x in 0..w {
            let src = base.pixel(x, y).unwrap();
            let got = out.pixel(x, y).unwrap();
            assert_eq!(got[3], src[3]);
            let weight = coverage.weight_at_pixel(x, y) * binding.strength;
            if weight > 0.0 && weight < binding.strength {
                checked += 1; // 过渡样点
            }
            if src[0] < 0.0
                || src[0] > 1.0
                || src[1] < 0.0
                || src[1] > 1.0
                || src[2] < 0.0
                || src[2] > 1.0
            {
                assert_eq!(got, src, "域外整组旁路");
                continue;
            }
            let encoded = [
                reference_encode(src[0]),
                reference_encode(src[1]),
                reference_encode(src[2]),
            ];
            let looked = reference_look(&asymmetric_cube(), encoded);
            let want = [
                src[0] * 0.25 + reference_decode(looked[0]) * 0.75,
                src[1] * 0.25 + reference_decode(looked[1]) * 0.75,
                src[2] * 0.25 + reference_decode(looked[2]) * 0.75,
            ];
            for c in 0..3 {
                assert!(
                    close(got[c], want[c]),
                    "({x},{y}) ch{c}: got {} want {}",
                    got[c],
                    want[c]
                );
            }
        }
    }
    assert!(checked > 0, "必须覆盖到覆盖度过渡样点");

    // 三类反例：独立要求不符、缺单 LUT、缺复合辅助都拒绝，不降级到部分计划。
    let mut bad_key = key.clone();
    bad_key.provider_version = "fixture-other".into();
    assert!(
        lumicraft_core::RenderPlan::compile_with_composite_and_local_lut(
            &snap,
            RenderTarget::Full,
            &[],
            &binding,
            &bad_key,
            Some(std::slice::from_ref(&single)),
        )
        .is_err()
    );
    assert!(
        lumicraft_core::RenderPlan::compile_with_composite_and_local_lut(
            &snap,
            RenderTarget::Full,
            &[],
            &binding,
            &key,
            None,
        )
        .is_err()
    );
    let no_aux = CompositeBinding {
        lut: binding.lut.clone(),
        aux: Arc::new(
            AuxImage::new(w, h, vec![0.0f32; (w * h * 4) as usize].into(), (w, h)).unwrap(),
        ),
        coverage: binding.coverage.clone(),
        strength: binding.strength,
    };
    let changed = execute_plan(
        &lumicraft_core::RenderPlan::compile_with_composite_and_local_lut(
            &snap,
            RenderTarget::Full,
            &[],
            &no_aux,
            &key,
            Some(std::slice::from_ref(&single)),
        )
        .unwrap(),
        &input,
        1_000_000,
    )
    .unwrap();
    assert_ne!(
        changed.pixel(3, 2).unwrap(),
        out.pixel(3, 2).unwrap(),
        "丢辅助必须改变参考"
    );
}
