//! BR01-02/03：旧编排冻结参考 + 目标无关编译的定向回归。
//!
//! 期望值来自 `36ea1b5`（BR01 前）源码跑出的 `fixtures/expected/br01_composite_reference.json`，
//! 不经 BR01 的阶段选择、编译或分派回填。组合夹具同时启用修补、邻域、曲线／混色、
//! 局部和非默认裁框，并带透明边。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    clippy::similar_names
)]

use std::path::PathBuf;

use lumicraft_core::{
    BandAdjust, ColorMix, CropRect, CurveChannel, CurvePoint, Curves, Domain, Framing, GradientEnd,
    HueBand, ImageVersions, ImagingSnapshot, LocalRegion, ParamKey, ParamSet, ParamValue,
    PixelRegion, RenderPlan, RenderTarget, RepairSpot, SourceIdentity, SourceKind, ToneCurve,
    WorkingImage, execute_plan,
};
use serde_json::Value;

fn param(set: &mut ParamSet, key: &str, value: f32) {
    let (domain, name) = key.split_once('.').unwrap();
    let domain = match domain {
        "tone" => Domain::Tone,
        "color" => Domain::Color,
        "detail" => Domain::Detail,
        other => panic!("unsupported domain: {other}"),
    };
    let key = ParamKey::new(domain, name);
    set.insert(&key, ParamValue::F32(value), SourceKind::Ordinary)
        .expect("param admitted");
}

fn fixture() -> ImagingSnapshot {
    let mut params = ParamSet::new();
    param(&mut params, "tone.brightness", 0.2);
    param(&mut params, "tone.contrast", 0.15);
    param(&mut params, "color.vibrance", 0.2);
    param(&mut params, "color.saturation", -0.1);
    param(&mut params, "detail.dehaze", 0.1);
    param(&mut params, "detail.clarity", -0.15);
    param(&mut params, "detail.texture", 0.25);
    param(&mut params, "detail.denoise", 0.2);
    param(&mut params, "detail.sharpen", 0.15);

    let mut curves = Curves::default();
    curves.set(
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
    let mut color_mix = ColorMix::default();
    color_mix.set(
        HueBand::Blue,
        BandAdjust {
            hue_shift: -10,
            saturation: 20,
            lightness: 10,
        },
    );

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
        source: SourceIdentity::new("b".repeat(64)),
        source_kind: SourceKind::Ordinary,
        params,
        crop: Some(CropRect {
            x: 2,
            y: 2,
            width: 20,
            height: 12,
        }),
        local_regions: vec![LocalRegion::linear(
            7,
            GradientEnd { x: 2.0, y: 2.0 },
            GradientEnd { x: 20.0, y: 12.0 },
            0.4,
        )],
        repair_spots: vec![RepairSpot {
            id: 3,
            center: GradientEnd { x: 12.5, y: 8.5 },
            radius: 6,
        }],
        framing: Framing::NEUTRAL,
        curves,
        color_mix,
        external_refs: Vec::new(),
        local_lut: None,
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
        revision: 9,
    }
}

fn image() -> WorkingImage {
    let (w, h) = (24, 16);
    let mut samples = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let alpha = if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                0.0
            } else {
                1.0
            };
            samples.extend_from_slice(&[
                0.08 + 0.02 * x as f32,
                0.22 + 0.015 * y as f32,
                0.55 - 0.01 * x as f32,
                alpha,
            ]);
        }
    }
    WorkingImage::from_samples(w, h, (w * 4) as usize, samples).unwrap()
}

fn table() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/expected/br01_composite_reference.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("read frozen reference"))
        .expect("parse frozen reference")
}

fn samples(image: &WorkingImage) -> Vec<Vec<f32>> {
    (0..image.height())
        .flat_map(|y| (0..image.width()).map(move |x| image.pixel(x, y).unwrap().to_vec()))
        .collect()
}

/// 冻结参考表由 Apple Silicon 生成；Intel 的 libm 超越函数（powf/exp/log2 等）
/// 会有数个 ULP 差异，并在后续非线性阶段传播。沿用 `reference_c05` 的跨平台容差；
/// 同机两条执行路径的逐位一致性由 `cpu_reference`、`tile_stitch` 等测试保障。
fn tol(expected: f32) -> f32 {
    3e-6 * expected.abs().max(1.0)
}

fn assert_pixels_match_reference(got: &[Vec<f32>], want: &[Vec<f32>], name: &str) {
    assert_eq!(got.len(), want.len(), "{name} 像素数");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        assert_eq!(g.len(), w.len(), "{name} 通道数 @px{i}");
        for (c, (&actual, &expected)) in g.iter().zip(w).enumerate() {
            let diff = (actual - expected).abs();
            let limit = tol(expected);
            assert!(
                diff <= limit,
                "{name} 像素与旧编排参考不一致 @px{i}/c{c}: {actual} vs {expected} (diff {diff}, tol {limit})"
            );
        }
    }
}

#[test]
fn composite_fixture_matches_the_frozen_old_orchestration() {
    let frozen = table();
    let snapshot = fixture();
    let input = image();
    assert_eq!(
        snapshot.imaging_id(),
        frozen["imaging_id"].as_str().unwrap()
    );
    assert_eq!(
        snapshot.develop_key(),
        frozen["develop_key"].as_str().unwrap()
    );
    let stages: Vec<&str> = frozen["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(
        snapshot
            .steps()
            .iter()
            .map(|step| step.stage())
            .collect::<Vec<_>>(),
        stages
    );

    for (name, target) in [
        ("full", RenderTarget::Full),
        (
            "fit",
            RenderTarget::Fit {
                width: 8,
                height: 6,
            },
        ),
        (
            "region",
            RenderTarget::Region(PixelRegion {
                x: 3,
                y: 2,
                width: 7,
                height: 5,
            }),
        ),
    ] {
        let plan = RenderPlan::compile(&snapshot, target).expect("compile");
        let rendered = execute_plan(&plan, &input, u64::MAX).expect("execute");
        let expected = &frozen[name];
        assert_eq!(
            plan.plan_id,
            expected["plan_id"].as_str().unwrap(),
            "{name}"
        );
        assert_eq!(
            rendered.width(),
            expected["width"].as_u64().unwrap() as u32,
            "{name}"
        );
        assert_eq!(
            rendered.height(),
            expected["height"].as_u64().unwrap() as u32,
            "{name}"
        );
        let want: Vec<Vec<f32>> = expected["samples"]
            .as_array()
            .unwrap()
            .iter()
            .map(|px| {
                px.as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_f64().unwrap() as f32)
                    .collect()
            })
            .collect();
        assert_pixels_match_reference(&samples(&rendered), &want, name);
    }
}

#[test]
fn target_identity_uses_enum_and_parameters_not_final_size() {
    let snapshot = fixture();
    // Fit 的框不小于成片网格时按 V1「只缩不放」返回同尺寸，但计划身份仍随目标不同。
    let fit = RenderPlan::compile(
        &snapshot,
        RenderTarget::Fit {
            width: 20,
            height: 12,
        },
    )
    .unwrap();
    let full = RenderPlan::compile(&snapshot, RenderTarget::Full).unwrap();
    assert_eq!(
        fit.output_extent((24, 16).into()).unwrap(),
        full.output_extent((24, 16).into()).unwrap()
    );
    assert_eq!(fit.imaging_id, full.imaging_id);
    assert_eq!(fit.develop_key(), full.develop_key());
    assert_ne!(fit.plan_id, full.plan_id);
    // 目标无关的阶段表与带值配置跨目标一致。
    assert_eq!(fit.steps, full.steps);
    let input = image();
    assert_eq!(
        samples(&execute_plan(&fit, &input, u64::MAX).unwrap()),
        samples(&execute_plan(&full, &input, u64::MAX).unwrap())
    );
}
