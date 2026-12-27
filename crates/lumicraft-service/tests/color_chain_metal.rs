//! V4-5.5/2.2 · GPU 颜色链（基础光色 + 曲线/明度曲线/混色/分色/分级/黑白/线性径向局部）
//! 与 core CPU 算子逐项对照，并验证正式 100% 手势候选与正式帧一致。
#![cfg(target_os = "macos")]
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::chunks_exact_to_as_chunks,
    clippy::field_reassign_with_default,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "合成夹具用像素坐标换算与常量构造，对照参考按固定四通道表达式书写"
)]

use lumicraft_core::CurvePoint;
use lumicraft_core::creative_style::{
    ColorGrade, Duotone, EffectStack, FadeEffect, GlowExtension, GrainSize, HueMap, HueRegion,
    LightLeak, LocalLight, LuminanceMap, LuminancePair, MatchComponentSpec, ReferenceMatch,
    SaturationMap, SelectiveColor, SplitTone, VignetteEffect,
};
use lumicraft_core::light_color::{ColorGrading, CustomSplit, GradeBand, MonochromeMix};
use lumicraft_core::local::{LocalRegion, RegionGeometry};
use lumicraft_core::plan::{
    ContrastAdjustment, LightAdjustments, SaturationAdjustment, VibranceAdjustment,
};
use lumicraft_core::{
    CREATIVE_STYLE_ENGINE_VERSION, ColorChain, ColorChainFinish, ColorChainLocal,
    ColorChainLocalShape, ColorChainLut, ColorMix, CreativeStyleSegment, CurveChannel, CurveLut,
    CurveOps, Curves, FilmComponent, FilmStyle, Framing, GradientEnd, GradientMap, HdrHighlightOps,
    ImageVersions, ImagingSnapshot, LOCAL_LUT_INTERPRETATION, LUT_INTERPRETATION_P3_SRGB,
    LUT_INTERPRETATION_SRGB_LINEAR, LightShape, LightSpot, LocalLutBinding, LumaCurveOps, LutCube,
    NeighborhoodOps, ParamSet, ParamValue, PixelRegion, RenderPlan, RenderTarget, STYLE_TICKS,
    SourceIdentity, SourceKind, SourceStages, StyleComponent, StyleRange, StyleStop, ToneCurve,
    VerifiedLut, WorkingImage, execute_plan, spec_for_str,
};
use lumicraft_service::preview_metal::PreviewGpu;
use std::sync::Arc;

fn curve(points: &[(u16, u16)]) -> ToneCurve {
    ToneCurve {
        interpolation: lumicraft_core::CurveInterpolation::default(),
        points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
    }
}

fn sample_image(width: u32, height: u32) -> WorkingImage {
    let mut data = vec![0f32; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let fx = x as f32 / (width - 1) as f32;
            let fy = y as f32 / (height - 1) as f32;
            data[i] = -0.08 + 1.35 * fx;
            data[i + 1] = 0.02 + 0.95 * fy;
            data[i + 2] = 0.10 + 0.80 * (1.0 - fx) * fy;
            data[i + 3] = match (x + y) % 5 {
                0 => 0.0,
                1 => 0.5,
                2 => 1.0,
                _ => 0.85,
            };
        }
    }
    WorkingImage::from_samples(width, height, width as usize * 4, data).unwrap()
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn scale_around(y: f32, rgb: &mut [f32; 3], gain: f32) {
    for channel in rgb.iter_mut() {
        *channel = y + (*channel - y) * gain;
    }
}

fn set_local_param(region: &mut LocalRegion, key: &str, value: f32) {
    if let Some(spec) = spec_for_str(key) {
        let _ = region
            .params
            .insert(&spec.key, ParamValue::F32(value), SourceKind::Ordinary);
    }
}

fn local_regions() -> Vec<LocalRegion> {
    let mut linear = LocalRegion::linear(
        1,
        GradientEnd { x: 20.0, y: 15.0 },
        GradientEnd { x: 120.0, y: 90.0 },
        0.7,
    );
    set_local_param(&mut linear, "tone.highlights", -0.5);
    set_local_param(&mut linear, "tone.shadows", 0.4);
    let mut radial = LocalRegion {
        id: 2,
        enabled: true,
        geometry: RegionGeometry::Radial {
            center: GradientEnd { x: 100.0, y: 60.0 },
            radius_x: 45.0,
            radius_y: 30.0,
            feather: 0.4,
        },
        params: lumicraft_core::ParamSet::new(),
    };
    set_local_param(&mut radial, "exposure.ev", -0.8);
    set_local_param(&mut radial, "tone.highlights", 0.3);
    set_local_param(&mut radial, "tone.shadows", -0.2);
    vec![linear, radial]
}

fn chain_locals(regions: &[LocalRegion]) -> Vec<ColorChainLocal> {
    regions
        .iter()
        .map(|region| {
            let shape = match &region.geometry {
                RegionGeometry::Linear { start, end } => ColorChainLocalShape::Linear {
                    start_x: start.x,
                    start_y: start.y,
                    end_x: end.x,
                    end_y: end.y,
                },
                RegionGeometry::Radial {
                    center,
                    radius_x,
                    radius_y,
                    feather,
                } => ColorChainLocalShape::Radial {
                    center_x: center.x,
                    center_y: center.y,
                    radius_x: *radius_x,
                    radius_y: *radius_y,
                    feather: *feather,
                },
                _ => panic!("test only linear/radial"),
            };
            ColorChainLocal {
                shape,
                ev: region.param("exposure.ev"),
                highlights: region.param("tone.highlights"),
                shadows: region.param("tone.shadows"),
            }
        })
        .collect()
}

struct Fixture {
    chain: ColorChain,
    lut: Option<LocalLutBinding>,
    luts: Vec<LocalLutBinding>,
    curves: Option<CurveOps>,
    luma_curve: Option<LumaCurveOps>,
    mix: Option<lumicraft_core::ColorMixOps>,
    split: Option<lumicraft_core::SplitOps>,
    grading: Option<lumicraft_core::GradingOps>,
    mono: Option<lumicraft_core::MonoOps>,
    regions: Vec<LocalRegion>,
}

fn fixture(with_mono: bool) -> Fixture {
    let luma_doc = curve(&[(0, 0), (2048, 2700), (4096, 4096)]);
    let luma_curve = LumaCurveOps::from_curve(Some(&luma_doc));
    let mut curves_doc = Curves::default();
    curves_doc.set(
        CurveChannel::Rgb,
        Some(curve(&[(0, 0), (1200, 900), (3000, 3400), (4096, 4096)])),
    );
    curves_doc.set(
        CurveChannel::Red,
        Some(curve(&[(0, 0), (2048, 2500), (4096, 4096)])),
    );
    curves_doc.set(
        CurveChannel::Blue,
        Some(curve(&[(0, 410), (2048, 1800), (4096, 4096)])),
    );
    let curves = CurveOps::from_curves(&curves_doc);
    let mut mix_doc = ColorMix::default();
    mix_doc.blue.hue_shift = 12;
    mix_doc.blue.saturation = 35;
    mix_doc.blue.lightness = -10;
    mix_doc.red.saturation = -20;
    mix_doc.red.lightness = 8;
    let mix = lumicraft_core::ColorMixOps::from_mix(&mix_doc);
    let split_doc = CustomSplit {
        center_hue_deg: 240,
        width_deg: 25,
        softness_deg: 20,
        hue_shift: 18,
        saturation: 15,
        lightness: -10,
    };
    let split = lumicraft_core::SplitOps::from_split(Some(&split_doc));
    let grading_doc = ColorGrading {
        total: GradeBand {
            hue_shift: 4,
            saturation: 8,
            lightness: 0,
        },
        shadows: GradeBand {
            hue_shift: -6,
            saturation: 12,
            lightness: -5,
        },
        midtones: GradeBand {
            hue_shift: 2,
            saturation: -5,
            lightness: 6,
        },
        highlights: GradeBand {
            hue_shift: 5,
            saturation: 10,
            lightness: 12,
        },
        balance_milli: 120,
        mix_milli: 350,
    };
    let grading = lumicraft_core::GradingOps::from_grading(Some(&grading_doc));
    let mono_doc = MonochromeMix {
        enabled: with_mono,
        weights: [40, 20, 10, 5, 0, -10, 5, 20],
    };
    let mono = lumicraft_core::MonoOps::from_mono(Some(&mono_doc));
    let regions = local_regions();
    let mut chain_curves: [Option<Vec<f32>>; 4] = [None, None, None, None];
    if let Some(ops) = curves.as_ref() {
        let [rgb, red, green, blue] = ops.luts();
        chain_curves = [
            rgb.map(|lut| lut.values().to_vec()),
            red.map(|lut| lut.values().to_vec()),
            green.map(|lut| lut.values().to_vec()),
            blue.map(|lut| lut.values().to_vec()),
        ];
    }
    let mut mix_bands = [[0.0f32; 3]; 8];
    if let Some(ops) = mix.as_ref() {
        for (slot, band) in mix_bands.iter_mut().zip(ops.bands().iter()) {
            *slot = [
                f32::from(band.hue_shift),
                f32::from(band.saturation),
                f32::from(band.lightness),
            ];
        }
    }
    let chain = ColorChain {
        exposure_gain: 1.25,
        white_balance: Some([1.1, 0.97, 0.88]),
        hdr_highlight_ev: None,
        light: Some(LightAdjustments {
            brightness: 0.12,
            highlights: -0.45,
            shadows: 0.5,
            whites: 0.2,
            blacks: -0.18,
        }),
        contrast: Some(ContrastAdjustment { contrast: 0.3 }),
        vibrance: Some(VibranceAdjustment { vibrance: 0.35 }),
        saturation: Some(SaturationAdjustment { saturation: -0.2 }),
        luma_curve: luma_curve.as_ref().map(|ops| ops.lut().values().to_vec()),
        curves: chain_curves,
        mix: mix.as_ref().map(|_| mix_bands),
        split: split.as_ref().map(|ops| {
            let (center, width, softness, hue_shift, saturation, lightness) = ops.params();
            [center, width, softness, hue_shift, saturation, lightness]
        }),
        grading: grading.as_ref().map(lumicraft_core::GradingOps::params),
        mono: mono.as_ref().map(lumicraft_core::MonoOps::weights),
        locals: chain_locals(&regions),
        neighborhood: None,
        local_luts: Vec::new(),
        color_ops: Vec::new(),
        finish: None,
    };
    let _ = CurveLut::build(&luma_doc);
    Fixture {
        chain,
        lut: None,
        luts: Vec::new(),
        curves,
        luma_curve,
        mix,
        split,
        grading,
        mono,
        regions,
    }
}

fn cpu_reference(fx: &Fixture, src: &WorkingImage) -> Vec<f32> {
    let chain = &fx.chain;
    let local = lumicraft_core::LocalOps::compile(&fx.regions, (src.width(), src.height()));
    let mut out = src.as_slice().to_vec();
    for y in 0..src.height() {
        for x in 0..src.width() {
            let i = ((y * src.width() + x) * 4) as usize;
            let mut rgb = [out[i], out[i + 1], out[i + 2]];
            for v in &mut rgb {
                *v *= chain.exposure_gain;
            }
            if let Some(wb) = chain.white_balance {
                for c in 0..3 {
                    rgb[c] *= wb[c];
                }
            }
            if let Some(light) = chain.light {
                let gain = 2.0f32.powf(light.exponent_at(luma(rgb)));
                for v in &mut rgb {
                    *v *= gain;
                }
            }
            if let Some(contrast) = chain.contrast {
                let gain = 2.0f32.powf(contrast.exponent_at(luma(rgb)));
                for v in &mut rgb {
                    *v *= gain;
                }
            }
            if let Some(vibrance) = chain.vibrance {
                let gain = vibrance.gain_at(rgb);
                scale_around(luma(rgb), &mut rgb, gain);
            }
            if let Some(saturation) = chain.saturation {
                let gain = saturation.gain();
                scale_around(luma(rgb), &mut rgb, gain);
            }
            if let Some(luma_curve) = fx.luma_curve.as_ref() {
                luma_curve.apply(&mut rgb);
            }
            if let Some(curves) = fx.curves.as_ref() {
                curves.apply(&mut rgb);
            }
            if !fx.luts.is_empty() {
                for lut in &fx.luts {
                    lut.apply(&mut rgb).expect("cpu lut");
                }
            } else if let Some(lut) = fx.lut.as_ref() {
                lut.apply(&mut rgb).expect("cpu lut");
            }
            if let Some(mix) = fx.mix.as_ref() {
                mix.apply(&mut rgb);
            }
            if let Some(split) = fx.split.as_ref() {
                split.apply(&mut rgb);
            }
            if let Some(grading) = fx.grading.as_ref() {
                grading.apply(&mut rgb);
            }
            if let Some(mono) = fx.mono.as_ref() {
                mono.apply(&mut rgb);
            }
            let gain = local.gain_at_pixel(x, y, rgb);
            out[i] = rgb[0] * gain;
            out[i + 1] = rgb[1] * gain;
            out[i + 2] = rgb[2] * gain;
        }
    }
    out
}

#[test]
fn color_chain_gpu_matches_core_operators() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 160;
    let height = 120;
    let src = sample_image(width, height);
    for with_mono in [false, true] {
        let fx = fixture(with_mono);
        let gpu = PreviewGpu::new();
        let output = gpu
            .chain_on_image(None, &src, &fx.chain)
            .expect("GPU color chain should run");
        let expected = cpu_reference(&fx, &src);
        assert_eq!(output.width(), width);
        assert_eq!(output.height(), height);
        let mut max_abs = 0f32;
        let mut worst = String::new();
        let mut total = 0f64;
        for (i, (got, want)) in output.as_slice().iter().zip(expected.iter()).enumerate() {
            let diff = (got - want).abs();
            total += f64::from(diff);
            if diff > max_abs {
                max_abs = diff;
                worst = format!("sample {i}: got {got}, want {want}");
            }
            let tolerance = 2.0e-4 * (1.0 + want.abs());
            assert!(
                diff <= tolerance,
                "mono={with_mono} sample {i}: got {got}, want {want} (tolerance {tolerance})"
            );
        }
        let mean = total / expected.len() as f64;
        eprintln!("mono={with_mono}: max_abs={max_abs:.6} mean_abs={mean:.8} {worst}");
        // alpha 逐位不变。
        for (got, want) in output
            .as_slice()
            .chunks_exact(4)
            .zip(src.as_slice().chunks_exact(4))
        {
            assert_eq!(got[3].to_bits(), want[3].to_bits());
        }
    }
}

#[test]
fn color_chain_region_reads_cached_base_with_source_coords() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 214;
    let height = 158;
    let src = sample_image(width, height);
    let fx = fixture(false);
    let region = (37u32, 23u32, 96u32, 80u32);
    let gpu = PreviewGpu::new();
    // 第一次上传底图，第二次命中缓存。
    for _ in 0..2 {
        let output = gpu
            .chain_on_region("test-base", &src, region, &fx.chain)
            .expect("GPU region chain should run");
        assert_eq!(output.width(), region.2);
        assert_eq!(output.height(), region.3);
        let expected = cpu_reference(&fx, &src);
        for y in 0..region.3 as usize {
            for x in 0..region.2 as usize {
                let full_index =
                    ((region.1 as usize + y) * width as usize + region.0 as usize + x) * 4;
                let out_index = (y * region.2 as usize + x) * 4;
                for c in 0..4 {
                    let want = expected[full_index + c];
                    let got = output.as_slice()[out_index + c];
                    let tolerance = 2.0e-4 * (1.0 + want.abs());
                    assert!(
                        (got - want).abs() <= tolerance,
                        "region ({x},{y}) ch {c}: got {got}, want {want}"
                    );
                }
            }
        }
    }
}

#[path = "support/ramp.rs"]
mod ramp;

static GPU_ROUTE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, PreviewFrame,
    PreviewTask, ViewportSignature,
};

fn viewport(width: u32, height: u32) -> ViewportSignature {
    ViewportSignature {
        width,
        height,
        dpr_milli: 2000,
        pan_x: 0,
        pan_y: 0,
    }
}

fn render(
    service: &EditorService,
    target: lumicraft_core::RenderTarget,
    intent: Option<u64>,
    width: u32,
    height: u32,
) -> PreviewFrame {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(9000);
    let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let decision = service
        .request_preview_observed_scoped(
            seq,
            viewport(width, height),
            target,
            Observation::After,
            intent,
        )
        .expect("request accepted");
    let task: PreviewTask = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let outcome = service.execute_preview(&task);
    let completion = match outcome {
        Ok(frame) => service.complete_preview(task.token, Ok(frame)),
        Err(error) => service.complete_preview(task.token, Err(error)),
    };
    completion
        .events
        .into_iter()
        .find_map(|event| match event {
            PreviewEvent::FrameAccepted(frame) => Some(frame),
            _ => None,
        })
        .expect("frame accepted")
}

#[test]
fn region_color_chain_candidate_tracks_formal_frame() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-color-chain-region-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let shot = dir.join("ramp-large.png");
    std::fs::write(&shot, ramp::ramp_png(800, 600, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let token = service.begin_gesture_intent(5).unwrap();
    let curve = ToneCurve {
        interpolation: lumicraft_core::CurveInterpolation::default(),
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2600 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    let linear = LocalRegion::linear(
        1,
        GradientEnd { x: 100.0, y: 80.0 },
        GradientEnd { x: 500.0, y: 420.0 },
        0.8,
    );
    service
        .draft_apply_intent(
            token,
            5,
            1,
            &[
                EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(0.4),
                },
                EditPatch::Global {
                    key: "tone.contrast".into(),
                    value: ParamValue::F32(0.25),
                },
                EditPatch::Curve {
                    channel: CurveChannel::Rgb,
                    curve: Some(curve),
                },
                EditPatch::ColorBand {
                    band: lumicraft_core::HueBand::Blue,
                    adjust: lumicraft_core::BandAdjust {
                        hue_shift: 10,
                        saturation: 25,
                        lightness: -8,
                    },
                },
                EditPatch::LocalRegion(linear),
            ],
        )
        .unwrap();
    let target = lumicraft_core::RenderTarget::Region(lumicraft_core::PixelRegion {
        x: 120,
        y: 90,
        width: 320,
        height: 240,
    });
    let runs_before = lumicraft_service::preview_metal::color_chain_runs();
    let nb_before = lumicraft_service::preview_metal::neighborhood_runs();
    let candidate = render(&service, target, Some(5), 800, 600);
    assert!(
        lumicraft_service::preview_metal::color_chain_runs() > runs_before,
        "区域颜色链候选必须实际走 GPU 颜色链"
    );
    assert_eq!(
        lumicraft_service::preview_metal::neighborhood_runs(),
        nb_before
    );
    let formal = render(&service, target, None, 800, 600);
    assert_eq!(candidate.pixels.rgba.len(), formal.pixels.rgba.len());
    let mut max = 0u32;
    let mut mismatches = 0u64;
    for (a, b) in candidate.pixels.rgba.iter().zip(formal.pixels.rgba.iter()) {
        let diff = u32::from(*a).abs_diff(u32::from(*b));
        if diff > 0 {
            mismatches += 1;
            max = max.max(diff);
        }
    }
    let total = candidate.pixels.rgba.len() as u64;
    eprintln!("region chain: mismatches={mismatches}/{total} max={max}");
    assert!(
        max <= 1,
        "GPU 颜色链 100% 候选仅允许显示舍入 1 LSB（max={max}）"
    );
    assert!(
        mismatches * 1000 <= total,
        "差异字节应少于千分之一（{mismatches}/{total}）"
    );
    let _ = std::fs::remove_dir_all(dir);
}

fn apply_base_ops(chain: &ColorChain, rgb: &mut [f32; 3]) {
    for v in rgb.iter_mut() {
        *v *= chain.exposure_gain;
    }
    if let Some(wb) = chain.white_balance {
        for c in 0..3 {
            rgb[c] *= wb[c];
        }
    }
    if let Some(light) = chain.light {
        let gain = 2.0f32.powf(light.exponent_at(luma(*rgb)));
        for v in rgb.iter_mut() {
            *v *= gain;
        }
    }
    if let Some(contrast) = chain.contrast {
        let gain = 2.0f32.powf(contrast.exponent_at(luma(*rgb)));
        for v in rgb.iter_mut() {
            *v *= gain;
        }
    }
    if let Some(vibrance) = chain.vibrance {
        let gain = vibrance.gain_at(*rgb);
        scale_around(luma(*rgb), rgb, gain);
    }
    if let Some(saturation) = chain.saturation {
        let gain = saturation.gain();
        scale_around(luma(*rgb), rgb, gain);
    }
}

fn apply_color_and_local(
    fx: &Fixture,
    rgb: &mut [f32; 3],
    x: u32,
    y: u32,
    local: &lumicraft_core::LocalOps,
) {
    if let Some(luma_curve) = fx.luma_curve.as_ref() {
        luma_curve.apply(rgb);
    }
    if let Some(curves) = fx.curves.as_ref() {
        curves.apply(rgb);
    }
    if !fx.luts.is_empty() {
        for lut in &fx.luts {
            lut.apply(rgb).expect("cpu lut");
        }
    } else if let Some(lut) = fx.lut.as_ref() {
        lut.apply(rgb).expect("cpu lut");
    }
    if let Some(mix) = fx.mix.as_ref() {
        mix.apply(rgb);
    }
    if let Some(split) = fx.split.as_ref() {
        split.apply(rgb);
    }
    if let Some(grading) = fx.grading.as_ref() {
        grading.apply(rgb);
    }
    if let Some(mono) = fx.mono.as_ref() {
        mono.apply(rgb);
    }
    let gain = local.gain_at_pixel(x, y, *rgb);
    for v in rgb.iter_mut() {
        *v *= gain;
    }
}

fn cpu_reference_neighborhood(fx: &Fixture, src: &WorkingImage) -> Vec<f32> {
    let chain = &fx.chain;
    let ops = chain.neighborhood.expect("neighborhood ops");
    let stages = SourceStages {
        ops,
        repair: None,
        sampled: None,
        skin: None,
        makeup: None,
        portrait: None,
        features: None,
        cancel: None,
    };
    let core = PixelRegion {
        x: 0,
        y: 0,
        width: src.width(),
        height: src.height(),
    };
    let processed = lumicraft_core::neighborhood::process_core(src, core, &stages, |rgb, _, _| {
        apply_base_ops(chain, rgb);
    })
    .expect("cpu neighborhood");
    let local = lumicraft_core::LocalOps::compile(&fx.regions, (src.width(), src.height()));
    let mut out = vec![0f32; (src.width() * src.height() * 4) as usize];
    for y in 0..src.height() as usize {
        for x in 0..src.width() as usize {
            let i = (y * src.width() as usize + x) * 4;
            let px = processed[y * src.width() as usize + x];
            let mut rgb = [px[0], px[1], px[2]];
            apply_color_and_local(fx, &mut rgb, x as u32, y as u32, &local);
            out[i] = rgb[0];
            out[i + 1] = rgb[1];
            out[i + 2] = rgb[2];
            out[i + 3] = px[3];
        }
    }
    out
}

#[test]
fn neighborhood_chain_gpu_matches_core_blocks() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 192;
    let height = 144;
    let src = sample_image(width, height);
    let mut fx = fixture(false);
    fx.chain.neighborhood = Some(NeighborhoodOps {
        dehaze: 0.55,
        clarity: 0.7,
        texture: 0.45,
        denoise: 0.8,
        sharpen: 0.6,
    });
    let gpu = PreviewGpu::new();
    let output = gpu
        .chain_on_image(None, &src, &fx.chain)
        .expect("GPU neighborhood chain should run");
    let expected = cpu_reference_neighborhood(&fx, &src);
    let mut max_abs = 0f32;
    let mut worst = String::new();
    let mut total = 0f64;
    for (i, (got, want)) in output.as_slice().iter().zip(expected.iter()).enumerate() {
        let diff = (got - want).abs();
        total += f64::from(diff);
        if diff > max_abs {
            max_abs = diff;
            worst = format!("sample {i}: got {got}, want {want}");
        }
    }
    let mean = total / expected.len() as f64;
    eprintln!("neighborhood: max_abs={max_abs:.6} mean_abs={mean:.8} {worst}");
    for (i, (got, want)) in output.as_slice().iter().zip(expected.iter()).enumerate() {
        let tolerance = 3.0e-3 * (1.0 + want.abs());
        assert!(
            (got - want).abs() <= tolerance,
            "sample {i}: got {got}, want {want} (tolerance {tolerance})"
        );
    }
    for (got, want) in output
        .as_slice()
        .chunks_exact(4)
        .zip(src.as_slice().chunks_exact(4))
    {
        assert_eq!(got[3].to_bits(), want[3].to_bits());
    }
}

#[test]
fn region_neighborhood_candidate_tracks_formal_frame() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-color-chain-nb-region-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let shot = dir.join("ramp-large.png");
    std::fs::write(&shot, ramp::ramp_png(800, 600, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let token = service.begin_gesture_intent(6).unwrap();
    let curve = ToneCurve {
        interpolation: lumicraft_core::CurveInterpolation::default(),
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2500 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    service
        .draft_apply_intent(
            token,
            6,
            1,
            &[
                EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(0.35),
                },
                EditPatch::Global {
                    key: "tone.contrast".into(),
                    value: ParamValue::F32(0.2),
                },
                EditPatch::Global {
                    key: "detail.denoise".into(),
                    value: ParamValue::F32(0.35),
                },
                EditPatch::Global {
                    key: "detail.dehaze".into(),
                    value: ParamValue::F32(0.2),
                },
                EditPatch::Global {
                    key: "detail.clarity".into(),
                    value: ParamValue::F32(0.3),
                },
                EditPatch::Global {
                    key: "detail.texture".into(),
                    value: ParamValue::F32(0.25),
                },
                EditPatch::Global {
                    key: "detail.sharpen".into(),
                    value: ParamValue::F32(0.4),
                },
                EditPatch::Curve {
                    channel: CurveChannel::Rgb,
                    curve: Some(curve),
                },
                EditPatch::LocalRegion(LocalRegion::linear(
                    1,
                    GradientEnd { x: 100.0, y: 80.0 },
                    GradientEnd { x: 500.0, y: 420.0 },
                    0.6,
                )),
            ],
        )
        .unwrap();
    let target = lumicraft_core::RenderTarget::Region(lumicraft_core::PixelRegion {
        x: 120,
        y: 90,
        width: 320,
        height: 240,
    });
    let nb_before = lumicraft_service::preview_metal::neighborhood_runs();
    let candidate = render(&service, target, Some(6), 800, 600);
    assert!(
        lumicraft_service::preview_metal::neighborhood_runs() > nb_before,
        "含邻域的区域候选必须实际走 GPU 邻域链"
    );
    let formal = render(&service, target, None, 800, 600);
    let mut max = 0u32;
    let mut mismatches = 0u64;
    for (a, b) in candidate.pixels.rgba.iter().zip(formal.pixels.rgba.iter()) {
        let diff = u32::from(*a).abs_diff(u32::from(*b));
        if diff > 0 {
            mismatches += 1;
            max = max.max(diff);
        }
    }
    let total = candidate.pixels.rgba.len() as u64;
    eprintln!("region nb chain: mismatches={mismatches}/{total} max={max}");
    assert!(
        max <= 1,
        "GPU 邻域+颜色链 100% 候选仅允许显示舍入 1 LSB（max={max}）"
    );
    assert!(
        mismatches * 1000 <= total * 2,
        "差异字节应少于千分之二（{mismatches}/{total}）"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn color_chain_region_with_neighborhood_uses_cropped_source() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 214;
    let height = 158;
    let src = sample_image(width, height);
    let mut fx = fixture(false);
    fx.chain.locals.clear();
    fx.regions.clear();
    fx.chain.neighborhood = Some(NeighborhoodOps {
        dehaze: 0.4,
        clarity: 0.5,
        texture: 0.3,
        denoise: 0.6,
        sharpen: 0.5,
    });
    let region = (37u32, 23u32, 96u32, 80u32);
    let stride = region.2 as usize * 4;
    let mut data = vec![0f32; stride * region.3 as usize];
    for row in 0..region.3 as usize {
        let start = (region.1 as usize + row) * src.stride() + region.0 as usize * 4;
        data[row * stride..(row + 1) * stride]
            .copy_from_slice(&src.as_slice()[start..start + stride]);
    }
    let sub = WorkingImage::from_samples(region.2, region.3, stride, data).unwrap();
    let expected = cpu_reference_neighborhood(&fx, &sub);
    let gpu = PreviewGpu::new();
    let output = gpu
        .chain_on_region("test-nb-base", &src, region, &fx.chain)
        .expect("GPU region neighborhood chain should run");
    let mut max_abs = 0f32;
    for (i, (got, want)) in output.as_slice().iter().zip(expected.iter()).enumerate() {
        let diff = (got - want).abs();
        max_abs = max_abs.max(diff);
        let tolerance = 3.0e-3 * (1.0 + want.abs());
        assert!(
            diff <= tolerance,
            "sample {i}: got {got}, want {want} (tolerance {tolerance})"
        );
    }
    eprintln!("region nb: max_abs={max_abs:.6}");
}

fn area_scale_reference(
    image: &WorkingImage,
    window: (u32, u32, u32, u32),
    out_w: u32,
    out_h: u32,
) -> Vec<f32> {
    let (wx, wy, sw, sh) = window;
    let mut out = vec![0f32; (out_w * out_h * 4) as usize];
    for oy in 0..out_h {
        let v0 = f64::from(oy) * f64::from(sh) / f64::from(out_h);
        let v1 = f64::from(oy + 1) * f64::from(sh) / f64::from(out_h);
        let ylen = v1 - v0;
        let ylo = (v0.floor() as u32).min(sh - 1);
        let yhi = ((v1.ceil() as u32).max(ylo + 1)).min(sh);
        for ox in 0..out_w {
            let u0 = f64::from(ox) * f64::from(sw) / f64::from(out_w);
            let u1 = f64::from(ox + 1) * f64::from(sw) / f64::from(out_w);
            let xlen = u1 - u0;
            let xlo = (u0.floor() as u32).min(sw - 1);
            let xhi = ((u1.ceil() as u32).max(xlo + 1)).min(sw);
            let mut sum = [0f64; 3];
            let mut pa = 0f64;
            for sy in ylo..yhi {
                let ay = ((v1.min(f64::from(sy + 1)) - v0.max(f64::from(sy))) / ylen).max(0.0);
                for sx in xlo..xhi {
                    let ax = ((u1.min(f64::from(sx + 1)) - u0.max(f64::from(sx))) / xlen).max(0.0);
                    let w = ax * ay;
                    let px = image.pixel(wx + sx, wy + sy).unwrap();
                    let a = f64::from(px[3]);
                    for c in 0..3 {
                        sum[c] += f64::from(px[c]) * a * w;
                    }
                    pa += a * w;
                }
            }
            let i = ((oy * out_w + ox) * 4) as usize;
            if pa == 0.0 {
                out[i..i + 4].fill(0.0);
            } else {
                out[i] = (sum[0] / pa) as f32;
                out[i + 1] = (sum[1] / pa) as f32;
                out[i + 2] = (sum[2] / pa) as f32;
                out[i + 3] = pa as f32;
            }
        }
    }
    out
}

#[test]
fn scaled_chain_matches_staged_area_reference() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 214;
    let height = 158;
    let src = sample_image(width, height);
    let mut fx = fixture(false);
    let region = (27u32, 17u32, 128u32, 96u32);
    let out_w = 192u32;
    let out_h = 144u32;
    let gpu = PreviewGpu::new();
    let staged = gpu
        .chain_on_region("scale-base", &src, region, &fx.chain)
        .expect("staged chain");
    let expected = area_scale_reference(&staged, (0, 0, region.2, region.3), out_w, out_h);
    let scaled = gpu
        .chain_on_region_scaled(
            "scale-base",
            &src,
            region,
            (0, 0, region.2, region.3),
            out_w,
            out_h,
            &fx.chain,
        )
        .expect("scaled chain");
    let mut max_abs = 0f32;
    for (got, want) in scaled.as_slice().iter().zip(expected.iter()) {
        max_abs = max_abs.max((got - want).abs());
        let tolerance = 2.0e-3 * (1.0 + want.abs());
        assert!(
            (got - want).abs() <= tolerance,
            "got {got}, want {want} (tolerance {tolerance})"
        );
    }
    eprintln!("scaled chain: max_abs={max_abs:.6}");

    // 邻域 + 扩展窗口偏移：先对扩展区求值，再对窗口区域缩放。
    fx.chain.locals.clear();
    fx.regions.clear();
    fx.chain.neighborhood = Some(NeighborhoodOps {
        dehaze: 0.35,
        clarity: 0.45,
        texture: 0.2,
        denoise: 0.5,
        sharpen: 0.4,
    });
    let expanded = (7u32, 5u32, 168u32, 128u32);
    let window = (20u32, 12u32, region.2, region.3);
    let staged_nb = gpu
        .chain_on_region("scale-nb-base", &src, expanded, &fx.chain)
        .expect("staged nb chain");
    let expected_nb = area_scale_reference(&staged_nb, window, out_w, out_h);
    let scaled_nb = gpu
        .chain_on_region_scaled(
            "scale-nb-base",
            &src,
            expanded,
            window,
            out_w,
            out_h,
            &fx.chain,
        )
        .expect("scaled nb chain");
    let mut max_abs = 0f32;
    for (got, want) in scaled_nb.as_slice().iter().zip(expected_nb.iter()) {
        max_abs = max_abs.max((got - want).abs());
        let tolerance = 2.0e-3 * (1.0 + want.abs());
        assert!(
            (got - want).abs() <= tolerance,
            "nb got {got}, want {want} (tolerance {tolerance})"
        );
    }
    eprintln!("scaled nb chain: max_abs={max_abs:.6}");
}

#[test]
fn scaled_neighborhood_candidate_tracks_formal_frame() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-color-chain-scaled-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let shot = dir.join("ramp-large.png");
    std::fs::write(&shot, ramp::ramp_png(800, 600, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let token = service.begin_gesture_intent(8).unwrap();
    service
        .draft_apply_intent(
            token,
            8,
            1,
            &[
                EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(0.4),
                },
                EditPatch::Global {
                    key: "tone.contrast".into(),
                    value: ParamValue::F32(0.25),
                },
                EditPatch::Global {
                    key: "detail.denoise".into(),
                    value: ParamValue::F32(0.3),
                },
                EditPatch::Global {
                    key: "detail.clarity".into(),
                    value: ParamValue::F32(0.25),
                },
                EditPatch::Curve {
                    channel: CurveChannel::Rgb,
                    curve: Some(ToneCurve {
                        interpolation: lumicraft_core::CurveInterpolation::default(),
                        points: vec![
                            CurvePoint { x: 0, y: 0 },
                            CurvePoint { x: 2048, y: 2550 },
                            CurvePoint { x: 4096, y: 4096 },
                        ],
                    }),
                },
                EditPatch::LocalRegion(LocalRegion::linear(
                    1,
                    GradientEnd { x: 100.0, y: 80.0 },
                    GradientEnd { x: 420.0, y: 360.0 },
                    0.5,
                )),
            ],
        )
        .unwrap();
    let target = lumicraft_core::RenderTarget::Scaled {
        region: lumicraft_core::PixelRegion {
            x: 110,
            y: 82,
            width: 220,
            height: 164,
        },
        width: 330,
        height: 246,
    };
    let scale_before = lumicraft_service::preview_metal::area_scale_runs();
    let nb_before = lumicraft_service::preview_metal::neighborhood_runs();
    let candidate = render(&service, target, Some(8), 800, 600);
    assert!(
        lumicraft_service::preview_metal::area_scale_runs() > scale_before,
        "自定倍率候选必须实际走 GPU 面积缩放"
    );
    assert!(
        lumicraft_service::preview_metal::neighborhood_runs() > nb_before,
        "含邻域的自定倍率候选必须实际走 GPU 邻域链"
    );
    let formal = render(&service, target, None, 800, 600);
    let mut max = 0u32;
    let mut mismatches = 0u64;
    for (a, b) in candidate.pixels.rgba.iter().zip(formal.pixels.rgba.iter()) {
        let diff = u32::from(*a).abs_diff(u32::from(*b));
        if diff > 0 {
            mismatches += 1;
            max = max.max(diff);
        }
    }
    let total = candidate.pixels.rgba.len() as u64;
    eprintln!("scaled nb chain: mismatches={mismatches}/{total} max={max}");
    assert!(
        max <= 2,
        "GPU 自定倍率候选与正式帧差异应为舍入级（max={max}）"
    );
    assert!(
        mismatches * 100 <= total,
        "差异字节应少于百分之一（{mismatches}/{total}）"
    );
    let _ = std::fs::remove_dir_all(dir);
}

fn synthetic_cube(size: u32) -> Vec<f32> {
    let last = (size - 1) as f32;
    let mut samples = Vec::with_capacity((size * size * size * 3) as usize);
    for z in 0..size {
        for y in 0..size {
            for x in 0..size {
                let r = x as f32 / last;
                let g = y as f32 / last;
                let b = z as f32 / last;
                samples.push((0.08 + 0.72 * r + 0.14 * g + 0.03 * b).min(1.0));
                samples.push((0.05 + 0.10 * r + 0.70 * g + 0.12 * b).min(1.0));
                samples.push((0.10 + 0.06 * r + 0.16 * g + 0.68 * b).min(1.0));
            }
        }
    }
    samples
}

#[test]
fn lut_chain_gpu_matches_core_cube() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 160;
    let height = 120;
    let src = sample_image(width, height);
    let size = 5u32;
    let samples = synthetic_cube(size);
    let interpretations = [
        (LOCAL_LUT_INTERPRETATION, 0u8),
        (LUT_INTERPRETATION_SRGB_LINEAR, 1u8),
        (LUT_INTERPRETATION_P3_SRGB, 2u8),
    ];
    for (interpretation, index) in interpretations {
        let cube = LutCube::new(size, Arc::from(samples.clone())).expect("cube");
        let verified = VerifiedLut::new(Arc::new(cube), "0".repeat(64), interpretation, None)
            .expect("verified");
        let binding = LocalLutBinding::new(verified, 65).expect("binding");
        let mut fx = fixture(false);
        fx.chain.local_luts = vec![ColorChainLut {
            size,
            samples: samples.clone(),
            interpretation: index,
            strength_percent: 65,
        }];
        fx.lut = Some(binding);
        let gpu = PreviewGpu::new();
        let output = gpu
            .chain_on_image(None, &src, &fx.chain)
            .expect("GPU LUT chain should run");
        let expected = cpu_reference(&fx, &src);
        let mut max_abs = 0f32;
        for (got, want) in output.as_slice().iter().zip(expected.iter()) {
            max_abs = max_abs.max((got - want).abs());
            let tolerance = 4.0e-4 * (1.0 + want.abs());
            assert!(
                (got - want).abs() <= tolerance,
                "{interpretation} got {got}, want {want} (tolerance {tolerance})"
            );
        }
        eprintln!("lut {interpretation}: max_abs={max_abs:.6}");
    }
}

#[test]
fn multi_lut_chain_gpu_matches_cpu_order() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let src = sample_image(96, 72);
    let size = 5u32;
    let samples = synthetic_cube(size);
    let mut reversed_samples = samples.clone();
    for chunk in reversed_samples.chunks_exact_mut(3) {
        chunk.swap(0, 2);
    }
    let lut_a = ColorChainLut {
        size,
        samples: samples.clone(),
        interpretation: 0,
        strength_percent: 80,
    };
    let lut_b = ColorChainLut {
        size,
        samples: reversed_samples.clone(),
        interpretation: 1,
        strength_percent: 65,
    };
    let binding_a = LocalLutBinding::new(
        VerifiedLut::new(
            Arc::new(LutCube::new(size, Arc::from(samples)).expect("cube a")),
            "1".repeat(64),
            LOCAL_LUT_INTERPRETATION,
            None,
        )
        .expect("verified a"),
        80,
    )
    .expect("binding a");
    let binding_b = LocalLutBinding::new(
        VerifiedLut::new(
            Arc::new(LutCube::new(size, Arc::from(reversed_samples)).expect("cube b")),
            "2".repeat(64),
            LUT_INTERPRETATION_SRGB_LINEAR,
            None,
        )
        .expect("verified b"),
        65,
    )
    .expect("binding b");
    let mut fx = fixture(false);
    fx.chain.local_luts = vec![lut_a.clone(), lut_b.clone()];
    fx.luts = vec![binding_a.clone(), binding_b.clone()];
    let mut swapped_fx = fixture(false);
    swapped_fx.chain.local_luts = vec![lut_b, lut_a];
    swapped_fx.luts = vec![binding_b, binding_a];
    let gpu = PreviewGpu::new();
    let output = gpu
        .chain_on_image(None, &src, &fx.chain)
        .expect("GPU multi-LUT chain");
    let expected = cpu_reference(&fx, &src);
    // 顺序敏感：换序结果必须不同。
    let swapped_out = gpu
        .chain_on_image(None, &src, &swapped_fx.chain)
        .expect("GPU swapped chain");
    let max_swap = output
        .as_slice()
        .iter()
        .zip(swapped_out.as_slice().iter())
        .map(|(a, b)| (a - b).abs())
        .fold(0.0f32, f32::max);
    assert!(max_swap > 1e-3, "A→B 与 B→A 应可辨: {max_swap}");
    for (got, want) in output.as_slice().iter().zip(expected.iter()) {
        let tolerance = 4.0e-4 * (1.0 + want.abs());
        assert!(
            (got - want).abs() <= tolerance,
            "multi-LUT order mismatch: got {got}, want {want}"
        );
    }
}

#[test]
fn fast_preview_matches_working_image_display_and_histogram() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 192;
    let height = 144;
    let src = sample_image(width, height);
    let mut fx = fixture(false);
    fx.chain.neighborhood = Some(NeighborhoodOps {
        dehaze: 0.3,
        clarity: 0.4,
        texture: 0.2,
        denoise: 0.5,
        sharpen: 0.35,
    });
    let gpu = PreviewGpu::new();
    let image = gpu
        .chain_on_image(None, &src, &fx.chain)
        .expect("working image chain");
    let fast = gpu
        .preview_on_image(None, &src, &fx.chain, None, None)
        .expect("fast preview chain");
    assert_eq!((fast.width, fast.height), (width, height));
    let cpu8 = lumicraft_io::to_srgb8(&image, lumicraft_io::AlphaHandling::Keep);
    let mut max = 0u32;
    let mut mismatches = 0u64;
    for (a, b) in fast.rgba.iter().zip(cpu8.rgba.iter()) {
        let d = u32::from(*a).abs_diff(u32::from(*b));
        if d > 0 {
            mismatches += 1;
            max = max.max(d);
        }
    }
    eprintln!(
        "fast display: mismatches={mismatches}/{} max={max} opaque={} cpu_opaque={}",
        fast.rgba.len(),
        fast.opaque,
        cpu8.opaque
    );
    assert!(
        max <= 1,
        "GPU 显示编码与 CPU to_srgb8 仅允许舍入级差异（max={max}）"
    );
    assert!(mismatches * 100 <= fast.rgba.len() as u64);
    assert_eq!(fast.opaque, cpu8.opaque);
    let cpu_hist = lumicraft_core::accumulate_histogram(&image);
    assert_eq!(fast.histogram.sampled, cpu_hist.sampled);
    assert!((fast.histogram.sample_weight - cpu_hist.sample_weight).abs() < 1e-9);
    assert!((fast.histogram.clipped_white - cpu_hist.clipped_white).abs() < 1e-9);
    assert!((fast.histogram.clipped_black - cpu_hist.clipped_black).abs() < 1e-9);
    for (fg, cg) in [
        (&fast.histogram.luma, &cpu_hist.luma),
        (&fast.histogram.red, &cpu_hist.red),
        (&fast.histogram.green, &cpu_hist.green),
        (&fast.histogram.blue, &cpu_hist.blue),
    ] {
        assert!((fg.below - cg.below).abs() < 1e-9);
        assert!((fg.above - cg.above).abs() < 1e-9);
        for (a, b) in fg.bins.iter().zip(cg.bins.iter()) {
            assert!((a - b).abs() < 1e-9, "bin differs {a} vs {b}");
        }
    }
}

#[test]
fn preview_gpu_cache_respects_work_budget_and_releases() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 192;
    let height = 144;
    let src = sample_image(width, height);
    let fx = fixture(false);
    let texture_bytes = u64::from(width) * u64::from(height) * 16;

    // 预算不足：不强行超租，也不阻塞 GPU 候选（租约为尽力而为，缓存仍可用）。
    let tight = Arc::new(lumicraft_service::budget::ResourceBudget::new(
        lumicraft_service::budget::BudgetConfig {
            max_work_bytes: texture_bytes / 2,
            ..lumicraft_service::budget::BudgetConfig::default()
        },
    ));
    let gpu = PreviewGpu::with_budget(Arc::clone(&tight));
    assert!(
        gpu.preview_on_image(Some("budget-key"), &src, &fx.chain, None, None)
            .is_none(),
        "过渡/缓存纹理租约不足时 GPU 候选应回退，不得无账占用"
    );
    assert_eq!(tight.snapshot().work, 0, "预算不足时不留下超租记录");
    drop(gpu);

    // 预算足够：首帧持租，重复命中缓存不重复计费，释放 GPU 会话后归还。
    let budget = Arc::new(lumicraft_service::budget::ResourceBudget::new(
        lumicraft_service::budget::BudgetConfig {
            max_work_bytes: texture_bytes * 4,
            ..lumicraft_service::budget::BudgetConfig::default()
        },
    ));
    let gpu = PreviewGpu::with_budget(Arc::clone(&budget));
    let first = gpu
        .preview_on_image(Some("budget-key"), &src, &fx.chain, None, None)
        .expect("预算足够时应成功");
    assert_eq!((first.width, first.height), (width, height));
    assert!(budget.snapshot().work >= texture_bytes);
    let held = budget.snapshot().work;
    let second = gpu
        .preview_on_image(Some("budget-key"), &src, &fx.chain, None, None)
        .expect("缓存命中应成功");
    assert_eq!((second.width, second.height), (width, height));
    assert_eq!(budget.snapshot().work, held, "缓存命中不重复申请租约");
    drop(gpu);
    assert_eq!(budget.snapshot().work, 0, "会话释放后归还 GPU 纹理租约");
}

fn comp(strength: u8) -> StyleComponent {
    StyleComponent {
        enabled: true,
        strength_percent: strength,
    }
}

fn style_snapshot(
    creative: Option<CreativeStyleSegment>,
    film: Option<FilmStyle>,
) -> ImagingSnapshot {
    ImagingSnapshot {
        creative_style: creative,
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
        source: SourceIdentity::new("v455-style-fixture-source-hex-00000000000000000000000000"),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: Curves::default(),
        color_mix: ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: None,
        film_style: film,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: CREATIVE_STYLE_ENGINE_VERSION.to_string(),
            source_interpretation: "1".to_string(),
            raw_mapping: None,
            codec_policy: "2".to_string(),
        },
        revision: 1,
    }
}

fn full_style_segment() -> CreativeStyleSegment {
    let shape = LightShape {
        center_x: 380,
        center_y: 420,
        radius_x: 330,
        radius_y: 260,
        feather: 420,
        rotation: 35,
    };
    let match_spec = |strength: u8| MatchComponentSpec {
        component: comp(strength),
        range: StyleRange::whole_image(),
        protection: 850,
    };
    let mut seg = CreativeStyleSegment::default();
    seg.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: comp(80),
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [8, 12, 40],
                },
                StyleStop {
                    position: 500,
                    color: [120, 80, 90],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [250, 210, 120],
                },
            ],
        }),
        duotone: Some(Duotone {
            component: comp(70),
            range: StyleRange::whole_image(),
            shadow: [18, 30, 80],
            highlight: [235, 200, 140],
            balance: 450,
            transition: 500,
        }),
        selective: Some(SelectiveColor {
            component: comp(90),
            range: StyleRange::whole_image(),
            hue_center: 200,
            width: 120,
            feather: 150,
        }),
        split_tone: Some(SplitTone {
            component: comp(75),
            range: StyleRange::whole_image(),
            shadow_hue: 230,
            shadow_sat: 35,
            highlight_hue: 45,
            highlight_sat: 25,
        }),
        film_tone: Some(SplitTone {
            component: comp(65),
            range: StyleRange::whole_image(),
            shadow_hue: 20,
            shadow_sat: 20,
            highlight_hue: 190,
            highlight_sat: 30,
        }),
        reference_match: Some(ReferenceMatch {
            interpretation: 1,
            luminance: Some(LuminanceMap {
                spec: match_spec(80),
                points: [
                    LuminancePair {
                        input: 200,
                        output: 180,
                    },
                    LuminancePair {
                        input: 500,
                        output: 540,
                    },
                    LuminancePair {
                        input: 850,
                        output: 880,
                    },
                ],
            }),
            hue: Some(HueMap {
                spec: match_spec(75),
                shadow: HueRegion {
                    center: 210,
                    weight: 700,
                },
                mid: HueRegion {
                    center: 30,
                    weight: 400,
                },
                high: HueRegion {
                    center: 50,
                    weight: 600,
                },
            }),
            saturation: Some(SaturationMap {
                spec: match_spec(70),
                gain: 1350,
            }),
            protect_neutral: true,
            protect_skin_range_id: String::new(),
        }),
    });
    seg.effects = Some(EffectStack {
        fade: Some(FadeEffect {
            component: comp(60),
            range: StyleRange::whole_image(),
        }),
        vignette: Some(VignetteEffect {
            component: comp(80),
            inner: 250,
            outer: 900,
        }),
        spot: Some(LightSpot {
            component: comp(55),
            color: [255, 180, 90],
            shape,
        }),
        leak: Some(LightLeak {
            component: comp(45),
            color: [120, 160, 255],
            shape: LightShape {
                center_x: 760,
                center_y: 220,
                radius_x: 280,
                radius_y: 420,
                feather: 500,
                rotation: 300,
            },
        }),
        local_light: Some(LocalLight {
            component: comp(50),
            ev_tenths: 16,
            shape: LightShape {
                center_x: 500,
                center_y: 520,
                radius_x: 300,
                radius_y: 300,
                feather: 600,
                rotation: 0,
            },
        }),
        soft_focus: None,
        glow_ext: None::<GlowExtension>,
        grain_size: Some(GrainSize {
            component: comp(55),
            coarseness: 2,
        }),
    });
    seg
}

fn full_film_style() -> FilmStyle {
    FilmStyle {
        version: 1,
        texture: FilmComponent {
            enabled: true,
            strength_percent: 55,
        },
        grain: FilmComponent {
            enabled: true,
            strength_percent: 35,
        },
        glow: FilmComponent {
            enabled: true,
            strength_percent: 45,
        },
    }
}

#[test]
fn creative_style_and_film_gpu_chain_matches_core_pipeline() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 96u32;
    let height = 72u32;
    let src = sample_image(width, height);
    let snap = style_snapshot(Some(full_style_segment()), Some(full_film_style()));
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).expect("compile style plan");
    let chain = plan
        .color_chain()
        .expect("创意调色 + 胶片 + 构图后点光效应可由颜色链表达");
    assert_eq!(
        chain.color_ops.len(),
        8,
        "渐变/双色调/选择性/分区/胶片色调/三项匹配"
    );
    let finish = chain.finish.as_ref().expect("收尾通道存在");
    assert!(finish.film_glow.is_some() && finish.film_grain.is_some());
    assert!(finish.fade.is_some() && finish.vignette.is_some());
    assert!(finish.spot.is_some() && finish.leak.is_some() && finish.local_light.is_some());
    let gpu = PreviewGpu::new();
    let output = gpu
        .chain_on_image(None, &src, &chain)
        .expect("GPU style chain should run");
    let expected = execute_plan(&plan, &src, u64::MAX).expect("CPU reference");
    let mut max_abs = 0f32;
    let mut total = 0f64;
    for (index, (got, want)) in output
        .as_slice()
        .iter()
        .zip(expected.as_slice().iter())
        .enumerate()
    {
        let diff = (got - want).abs();
        total += f64::from(diff);
        max_abs = max_abs.max(diff);
        let tolerance = 5.0e-4 * (1.0 + want.abs());
        assert!(
            diff <= tolerance,
            "sample {index}: got {got}, want {want} (tolerance {tolerance})"
        );
    }
    let mean = total / expected.as_slice().len() as f64;
    eprintln!("style+film+effects: max_abs={max_abs:.6} mean_abs={mean:.8}");
    for (got, want) in output
        .as_slice()
        .chunks_exact(4)
        .zip(src.as_slice().chunks_exact(4))
    {
        assert_eq!(got[3].to_bits(), want[3].to_bits(), "alpha 不得被光效改变");
    }
    assert!(
        lumicraft_service::preview_metal::glow_runs() > 0
            && lumicraft_service::preview_metal::finish_runs() > 0,
        "应实际走到 GPU 辉光与收尾通道"
    );
}

#[test]
fn film_glow_region_halo_matches_full_cpu_reference() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 96u32;
    let height = 72u32;
    let src = sample_image(width, height);
    let snap = style_snapshot(Some(full_style_segment()), Some(full_film_style()));
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).expect("compile style plan");
    let chain = plan.color_chain().expect("chain");
    let halo = chain.spatial_halo(width, height);
    assert!(
        halo >= lumicraft_core::glow_radius(width, height),
        "含辉光半径"
    );
    let core = (28u32, 18u32, 40u32, 30u32);
    let x0 = core.0.saturating_sub(halo);
    let y0 = core.1.saturating_sub(halo);
    let x1 = (core.0 + core.2 + halo).min(width);
    let y1 = (core.1 + core.3 + halo).min(height);
    let expanded = (x0, y0, x1 - x0, y1 - y0);
    let gpu = PreviewGpu::new();
    let output = gpu
        .chain_on_region("style-region-base", &src, expanded, &chain)
        .expect("GPU region with finish");
    assert_eq!((output.width(), output.height()), (expanded.2, expanded.3));
    let expected = execute_plan(&plan, &src, u64::MAX).expect("CPU reference");
    let out_w = expanded.2 as usize;
    let mut max_abs = 0f32;
    for row in 0..core.3 as usize {
        for col in 0..core.2 as usize {
            let gx = core.0 as usize + col;
            let gy = core.1 as usize + row;
            let local = (((gy - y0 as usize) * out_w) + (gx - x0 as usize)) * 4;
            let full = (gy * width as usize + gx) * 4;
            for channel in 0..4 {
                let got = output.as_slice()[local + channel];
                let want = expected.as_slice()[full + channel];
                let diff = (got - want).abs();
                if channel < 3 {
                    max_abs = max_abs.max(diff);
                }
                let tolerance = 5.0e-4 * (1.0 + want.abs());
                assert!(
                    diff <= tolerance,
                    "core ({col},{row}) ch {channel}: got {got}, want {want}"
                );
            }
        }
    }
    eprintln!("film glow region halo: max_abs={max_abs:.6} halo={halo}");
}

#[test]
fn hdr_highlight_gpu_matches_core_operator() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 64u32;
    let height = 48u32;
    let mut data = vec![0f32; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let fx = x as f32 / (width - 1) as f32;
            let fy = y as f32 / (height - 1) as f32;
            data[i] = -0.1 + 2.9 * fx;
            data[i + 1] = 0.2 + 1.6 * fy;
            data[i + 2] = 0.05 + 1.2 * fx * fy;
            data[i + 3] = 1.0;
        }
    }
    let src = WorkingImage::from_samples(width, height, width as usize * 4, data).unwrap();
    let chain = ColorChain {
        exposure_gain: 1.0,
        white_balance: Some([1.05, 0.98, 0.92]),
        hdr_highlight_ev: Some(1.25),
        light: None,
        contrast: None,
        vibrance: None,
        saturation: None,
        luma_curve: None,
        curves: [None, None, None, None],
        mix: None,
        split: None,
        grading: None,
        mono: None,
        locals: Vec::new(),
        neighborhood: None,
        local_luts: Vec::new(),
        color_ops: Vec::new(),
        finish: None::<ColorChainFinish>,
    };
    let gpu = PreviewGpu::new();
    let output = gpu
        .chain_on_image(None, &src, &chain)
        .expect("GPU HDR highlight chain");
    let hdr = HdrHighlightOps::from_ev(1.25).unwrap();
    for y in 0..height as usize {
        for x in 0..width as usize {
            let i = (y * width as usize + x) * 4;
            let mut rgb = [
                src.as_slice()[i] * 1.05,
                src.as_slice()[i + 1] * 0.98,
                src.as_slice()[i + 2] * 0.92,
            ];
            hdr.apply(&mut rgb);
            for (channel, want) in rgb.iter().enumerate() {
                let got = output.as_slice()[i + channel];
                let want = *want;
                let tolerance = 2.0e-4 * (1.0 + want.abs());
                assert!(
                    (got - want).abs() <= tolerance,
                    "hdr ({x},{y}) ch {channel}: got {got}, want {want}"
                );
            }
        }
    }
}

#[test]
fn region_style_film_candidate_tracks_formal_frame() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let dir = std::env::temp_dir().join(format!(
        "lumicraft-color-chain-style-region-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let shot = dir.join("ramp-style.png");
    std::fs::write(&shot, ramp::ramp_png(800, 600, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let token = service.begin_gesture_intent(6).unwrap();
    let curve = ToneCurve {
        interpolation: lumicraft_core::CurveInterpolation::default(),
        points: vec![
            CurvePoint { x: 0, y: 0 },
            CurvePoint { x: 2048, y: 2500 },
            CurvePoint { x: 4096, y: 4096 },
        ],
    };
    let linear = LocalRegion::linear(
        2,
        GradientEnd { x: 140.0, y: 100.0 },
        GradientEnd { x: 520.0, y: 400.0 },
        0.6,
    );
    let film = full_film_style();
    service
        .draft_apply_intent(
            token,
            6,
            1,
            &[
                EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(0.35),
                },
                EditPatch::Global {
                    key: "detail.sharpen".into(),
                    value: ParamValue::F32(0.35),
                },
                EditPatch::Curve {
                    channel: CurveChannel::Rgb,
                    curve: Some(curve),
                },
                EditPatch::LocalRegion(linear),
                EditPatch::CreativeStyle(Some(Box::new(full_style_segment()))),
                EditPatch::Film(lumicraft_core::FilmPatchParts {
                    texture: Some(film.texture),
                    grain: Some(film.grain),
                    glow: Some(film.glow),
                }),
            ],
        )
        .unwrap();
    let target = RenderTarget::Region(PixelRegion {
        x: 160,
        y: 120,
        width: 300,
        height: 220,
    });
    let chain_before = lumicraft_service::preview_metal::color_chain_runs();
    let glow_before = lumicraft_service::preview_metal::glow_runs();
    let finish_before = lumicraft_service::preview_metal::finish_runs();
    let candidate = render(&service, target, Some(6), 800, 600);
    assert!(
        lumicraft_service::preview_metal::color_chain_runs() > chain_before,
        "风格/胶片区域候选必须走 GPU 颜色链"
    );
    assert!(
        lumicraft_service::preview_metal::glow_runs() > glow_before
            && lumicraft_service::preview_metal::finish_runs() > finish_before,
        "应实际执行 GPU 辉光与收尾通道"
    );
    let formal = render(&service, target, None, 800, 600);
    assert_eq!(candidate.pixels.rgba.len(), formal.pixels.rgba.len());
    let mut max = 0u32;
    let mut mismatches = 0u64;
    for (a, b) in candidate.pixels.rgba.iter().zip(formal.pixels.rgba.iter()) {
        let diff = u32::from(*a).abs_diff(u32::from(*b));
        if diff > 0 {
            mismatches += 1;
            max = max.max(diff);
        }
    }
    let total = candidate.pixels.rgba.len() as u64;
    eprintln!("style region: mismatches={mismatches}/{total} max={max}");
    assert!(max <= 1, "风格/胶片区域候选与正式帧仅允许 1 LSB 显示舍入");
    assert!(mismatches * 1000 <= total);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn raw_postprocess_preview_uses_gpu_when_sample_available() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let sample = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../datasets/raw-samples/_DSC3073.NEF");
    if !sample.exists() {
        eprintln!("skip: RAW sample unavailable");
        return;
    }
    let service = EditorService::new();
    service.open(&sample).expect("打开 RAW 样片");
    service
        .set_raw_develop(
            lumicraft_core::RawOverrides::default(),
            lumicraft_core::LensManuals {
                vignette: Some(60),
                defringe: Some(45),
                ..lumicraft_core::LensManuals::default()
            },
        )
        .expect("设置暗角/紫边");
    service.commit().expect("提交显影段");
    let fit = RenderTarget::Fit {
        width: 800,
        height: 600,
    };
    let before = lumicraft_service::preview_metal::raw_post_runs();
    let frame = render(&service, fit, None, 800, 600);
    assert!(
        lumicraft_service::preview_metal::raw_post_runs() > before,
        "RAW 正式适窗应执行 GPU 暗角/紫边后处理"
    );
    assert!(frame.pixels.width > 0 && frame.pixels.height > 0);
    // 下游调参（对比度）不改变显影参数：再次出帧应命中显影纹理缓存，不再重复显影。
    service
        .set_param("tone.contrast", lumicraft_core::ParamValue::F32(0.25))
        .expect("设置对比度");
    service.commit().expect("提交对比度");
    let runs_before = lumicraft_service::preview_metal::raw_develop_runs();
    let hits_before = lumicraft_service::preview_metal::raw_develop_hits();
    let _ = render(&service, fit, None, 800, 600);
    assert_eq!(
        lumicraft_service::preview_metal::raw_develop_runs(),
        runs_before,
        "下游调参不应重新显影"
    );
    assert!(
        lumicraft_service::preview_metal::raw_develop_hits() > hits_before,
        "同显影参数应命中 RAW 显影纹理缓存"
    );
    let region = RenderTarget::Region(PixelRegion {
        x: 900,
        y: 700,
        width: 320,
        height: 240,
    });
    let runs_before = lumicraft_service::preview_metal::raw_develop_runs();
    let hits_before = lumicraft_service::preview_metal::raw_develop_hits();
    let _ = render(&service, region, None, 800, 600);
    assert_eq!(
        lumicraft_service::preview_metal::raw_develop_runs(),
        runs_before,
        "100% 区域应复用已显影并后处理的整幅纹理"
    );
    assert!(lumicraft_service::preview_metal::raw_develop_hits() > hits_before);
    // 改显影参数后的区域首帧走区域显影，仍执行 GPU 暗角/紫边后处理（含去紫边 1 格 halo）。
    service
        .set_param("exposure.ev", lumicraft_core::ParamValue::F32(0.35))
        .expect("设置曝光");
    service.commit().expect("提交曝光");
    let before_region = lumicraft_service::preview_metal::raw_post_runs();
    let runs_before = lumicraft_service::preview_metal::raw_develop_runs();
    let _ = render(&service, region, None, 800, 600);
    assert!(
        lumicraft_service::preview_metal::raw_post_runs() > before_region,
        "RAW 100% 区域应执行 GPU 暗角/紫边后处理（含去紫边 1 格 halo）"
    );
    assert_eq!(
        lumicraft_service::preview_metal::raw_develop_runs(),
        runs_before + 1,
        "同区域改显影参数应只做区域显影"
    );
}

#[test]
fn raw_region_pan_reuses_full_develop_and_matches_region_preview() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let sample = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../datasets/raw-samples/_DSC3073.NEF");
    if !sample.exists() {
        eprintln!("skip: RAW sample unavailable");
        return;
    }
    let service = EditorService::new();
    service.open(&sample).unwrap();
    let token = service.begin_gesture_intent(1).unwrap();
    let mut local = LocalRegion::linear(
        1,
        GradientEnd { x: 700.0, y: 600.0 },
        GradientEnd {
            x: 1300.0,
            y: 1000.0,
        },
        0.5,
    );
    let _ = local.params.insert(
        &spec_for_str("tone.shadows").unwrap().key,
        ParamValue::F32(0.5),
        SourceKind::Ordinary,
    );
    service
        .draft_apply_intent(
            token,
            1,
            1,
            &[
                EditPatch::Global {
                    key: "exposure.ev".into(),
                    value: ParamValue::F32(0.2),
                },
                EditPatch::Global {
                    key: "tone.contrast".into(),
                    value: ParamValue::F32(0.2),
                },
                EditPatch::Global {
                    key: "detail.clarity".into(),
                    value: ParamValue::F32(0.25),
                },
                EditPatch::LocalRegion(local),
            ],
        )
        .unwrap();
    service.draft_commit_intent(token, 1).unwrap();
    let r0 = PixelRegion {
        x: 900,
        y: 700,
        width: 320,
        height: 240,
    };
    let r1 = PixelRegion {
        x: 1000,
        y: 760,
        width: 320,
        height: 240,
    };
    let _ = render(&service, RenderTarget::Region(r0), None, 800, 600);
    service
        .set_param("exposure.ev", ParamValue::F32(0.42))
        .unwrap();
    service.commit().unwrap();
    let runs_before = lumicraft_service::preview_metal::raw_develop_runs();
    let region_frame = render(&service, RenderTarget::Region(r0), None, 800, 600);
    assert_eq!(
        lumicraft_service::preview_metal::raw_develop_runs(),
        runs_before + 1,
        "同区域改显影参数应只做区域显影"
    );
    let runs_before = lumicraft_service::preview_metal::raw_develop_runs();
    let _ = render(&service, RenderTarget::Region(r1), None, 800, 600);
    assert_eq!(
        lumicraft_service::preview_metal::raw_develop_runs(),
        runs_before + 1,
        "平移离开已缓存区域应整幅显影一次"
    );
    let runs_before = lumicraft_service::preview_metal::raw_develop_runs();
    let hits_before = lumicraft_service::preview_metal::raw_develop_hits();
    let full_frame = render(&service, RenderTarget::Region(r0), None, 800, 600);
    assert_eq!(
        lumicraft_service::preview_metal::raw_develop_runs(),
        runs_before,
        "平移回同一区域应命中整幅显影纹理"
    );
    assert!(lumicraft_service::preview_metal::raw_develop_hits() > hits_before);
    assert_eq!(region_frame.pixels.rgba.len(), full_frame.pixels.rgba.len());
    let mut max = 0u32;
    let mut mismatches = 0u64;
    for (a, b) in region_frame
        .pixels
        .rgba
        .iter()
        .zip(full_frame.pixels.rgba.iter())
    {
        let diff = u32::from(*a).abs_diff(u32::from(*b));
        if diff > 0 {
            mismatches += 1;
            max = max.max(diff);
        }
    }
    eprintln!(
        "raw pan full-crop: mismatches={mismatches}/{} max={max}",
        region_frame.pixels.rgba.len()
    );
    assert!(max <= 2, "整幅裁剪 ROI 与区域显影仅允许舍入差（max={max}）");
}

#[test]
fn stage_cache_reuses_base_neighborhood_for_downstream_changes() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 128u32;
    let height = 96u32;
    let src = sample_image(width, height);
    let gpu = PreviewGpu::new();
    let mut fx = fixture(false);
    fx.chain.neighborhood = Some(NeighborhoodOps {
        dehaze: 0.4,
        clarity: 0.5,
        texture: 0.3,
        denoise: 0.6,
        sharpen: 0.4,
    });
    let runs_before = lumicraft_service::preview_metal::stage_cache_runs();
    let first = gpu
        .chain_on_image(Some("stage-cache-base"), &src, &fx.chain)
        .expect("first staged chain");
    assert_eq!((first.width(), first.height()), (width, height));
    assert!(
        lumicraft_service::preview_metal::stage_cache_runs() > runs_before,
        "首次邻域阶段应实际计算"
    );

    // 只改下游颜色/局部：基础光色与邻域参数不变，应命中阶段缓存。
    let runs_mid = lumicraft_service::preview_metal::stage_cache_runs();
    let hits_mid = lumicraft_service::preview_metal::stage_cache_hits();
    let mut downstream = fx.chain.clone();
    downstream.curves = [None, None, None, None];
    downstream.mix = None;
    downstream.locals.clear();
    let second = gpu
        .chain_on_image(Some("stage-cache-base"), &src, &downstream)
        .expect("downstream change");
    assert_eq!((second.width(), second.height()), (width, height));
    assert_eq!(
        lumicraft_service::preview_metal::stage_cache_runs(),
        runs_mid,
        "下游颜色/局部变化不应重算邻域阶段"
    );
    assert!(lumicraft_service::preview_metal::stage_cache_hits() > hits_mid);
    assert_ne!(first.as_slice(), second.as_slice());

    // 改邻域参数：应重新计算并更新缓存。
    let runs_after = lumicraft_service::preview_metal::stage_cache_runs();
    let mut neighborhood = fx.chain.clone();
    neighborhood.neighborhood = Some(NeighborhoodOps {
        dehaze: 0.2,
        clarity: 0.2,
        texture: 0.1,
        denoise: 0.3,
        sharpen: 0.2,
    });
    let _ = gpu
        .chain_on_image(Some("stage-cache-base"), &src, &neighborhood)
        .expect("neighborhood change");
    assert!(lumicraft_service::preview_metal::stage_cache_runs() > runs_after);
}

#[test]
fn native_display_texture_matches_cpu_srgb_and_p3() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 160u32;
    let height = 120u32;
    let src = sample_image(width, height);
    let fx = fixture(false);
    let gpu = PreviewGpu::new();
    let cpu_img = gpu
        .chain_on_image(None, &src, &fx.chain)
        .expect("CPU-chain GPU reference");
    let cpu_hist = lumicraft_core::accumulate_histogram(&cpu_img);
    for (kind, label) in [(0i32, "srgb"), (1i32, "display-p3")] {
        let fast = gpu
            .preview_on_image(None, &src, &fx.chain, Some(kind), None)
            .expect("native preview");
        assert_eq!((fast.width, fast.height), (width, height));
        assert!(fast.rgba.is_empty(), "原生直出路径不应回读 CPU RGBA8");
        let native = fast.native.expect("native texture");
        assert_eq!((native.width, native.height), (width, height));
        assert_eq!(native.color_space, kind);
        let got = native.read_rgba().expect("read native texture");
        let expected = match kind {
            1 => lumicraft_io::to_display_p3_8(&cpu_img, lumicraft_io::AlphaHandling::Keep),
            _ => lumicraft_io::to_srgb8(&cpu_img, lumicraft_io::AlphaHandling::Keep),
        };
        assert_eq!(got.len(), expected.rgba.len());
        let mut max = 0u32;
        let mut mismatches = 0u64;
        for (a, b) in got.iter().zip(expected.rgba.iter()) {
            let diff = u32::from(*a).abs_diff(u32::from(*b));
            if diff > 0 {
                mismatches += 1;
                max = max.max(diff);
            }
        }
        eprintln!(
            "native display {label}: mismatches={mismatches}/{} max={max}",
            got.len()
        );
        assert!(
            max <= 1,
            "显示纹理编码仅允许 1 LSB 舍入差（{label} max={max}）"
        );
        assert!(mismatches * 1000 <= got.len() as u64);
        assert_eq!(fast.histogram.sampled, cpu_hist.sampled);
        assert!((fast.histogram.sample_weight - cpu_hist.sample_weight).abs() < 1e-9);
    }
}

fn half_to_f32(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = (bits >> 10) & 0x1f;
    let mant = f32::from(bits & 0x3ff);
    let value = if exp == 0 {
        mant * 2f32.powi(-24)
    } else if exp == 31 {
        f32::INFINITY
    } else {
        (1.0 + mant / 1024.0) * 2f32.powi(i32::from(exp) - 15)
    };
    sign * value
}

#[test]
#[allow(clippy::similar_names, reason = "SDR/EDR 两个对照差值命名对称")]
fn hdr_gpu_display_matches_cpu_sdr_and_edr_mapping() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 64u32;
    let height = 40u32;
    let mut src = sample_image(width, height);
    for y in 0..height {
        for x in 0..width {
            let peak = if (x + y) % 7 == 0 { 2.5 } else { 1.4 };
            src.set_pixel(x, y, [peak, peak * 0.85, peak * 0.7, 1.0]);
        }
    }
    src.set_pixel(0, 0, [2.5, 1.2, 0.4, 0.5]);
    let fx = fixture(false);
    let gpu = PreviewGpu::new();
    let cpu_img = gpu
        .chain_on_image(None, &src, &fx.chain)
        .expect("CPU-chain GPU reference");
    let headroom = 2.0f32;
    let fast = gpu
        .preview_on_image(None, &src, &fx.chain, Some(0), Some(headroom))
        .expect("HDR fast preview");
    assert_eq!((fast.width, fast.height), (width, height));
    assert_eq!(fast.rgba.len(), (width * height * 4) as usize);
    assert!(fast.native.is_none());
    let edr = fast.edr_native.expect("EDR native texture");
    assert_eq!(edr.color_space, 2);
    assert_eq!((edr.width, edr.height), (width, height));

    let mut sdr_ref = cpu_img.clone();
    lumicraft_io::map_hdr_output(
        &mut sdr_ref,
        lumicraft_io::HdrOutput::Sdr(lumicraft_io::OutputColor::Srgb),
    );
    let sdr_expected = lumicraft_io::to_srgb8(&sdr_ref, lumicraft_io::AlphaHandling::Keep);
    let mut max_sdr = 0u32;
    let mut mismatch_sdr = 0u64;
    for (got, want) in fast.rgba.iter().zip(sdr_expected.rgba.iter()) {
        let diff = u32::from(*got).abs_diff(u32::from(*want));
        if diff > 0 {
            mismatch_sdr += 1;
            max_sdr = max_sdr.max(diff);
        }
    }
    eprintln!(
        "hdr sdr gpu vs cpu: max={max_sdr} mismatches={mismatch_sdr}/{}",
        fast.rgba.len()
    );
    assert!(
        max_sdr <= 2,
        "HDR SDR 回退像素只允许舍入差（max={max_sdr}）"
    );

    let mut edr_ref = cpu_img;
    lumicraft_io::map_hdr_output(&mut edr_ref, lumicraft_io::HdrOutput::Edr(headroom));
    let got_half = edr.read_u16().expect("read EDR texture");
    assert_eq!(got_half.len(), (width * height * 4) as usize);
    let mut max_edr = 0.0f32;
    let stride = edr_ref.stride();
    let data = edr_ref.as_slice();
    for y in 0..height {
        for x in 0..width {
            let offset = y as usize * stride + x as usize * 4;
            let pixel = [
                data[offset],
                data[offset + 1],
                data[offset + 2],
                data[offset + 3],
            ];
            let a = pixel[3].clamp(0.0, 1.0);
            let expected = [pixel[0] * a, pixel[1] * a, pixel[2] * a, a];
            let idx = ((y * width + x) * 4) as usize;
            for (channel, want) in expected.into_iter().enumerate() {
                let got = half_to_f32(got_half[idx + channel]);
                max_edr = max_edr.max((got - want).abs());
            }
        }
    }
    eprintln!("hdr edr gpu vs cpu: max_abs={max_edr}");
    assert!(max_edr <= 0.01, "EDR 映射纹理容差内一致（max={max_edr}）");
    let cpu_hist = lumicraft_core::accumulate_histogram(&sdr_ref);
    assert_eq!(fast.histogram.sampled, cpu_hist.sampled);
}

#[test]
fn service_hdr_preview_produces_native_edr_texture() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/v3-19/iso-staircase.heic");
    if !path.exists() || !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: HDR fixture or Metal unavailable");
        return;
    }
    let service = lumicraft_service::EditorService::new();
    service.open(&path).expect("open HDR fixture");
    let decision = service
        .request_preview_observed_scoped(
            1,
            lumicraft_service::ViewportSignature {
                width: 128,
                height: 96,
                dpr_milli: 1000,
                pan_x: 0,
                pan_y: 0,
            },
            lumicraft_core::RenderTarget::Fit {
                width: 128,
                height: 96,
            },
            lumicraft_service::Observation::After,
            None,
        )
        .expect("preview decision");
    let mut task = match decision {
        lumicraft_service::PreviewDecision::Start(task)
        | lumicraft_service::PreviewDecision::Queue(task) => task,
    };
    task.native_color_space = Some(0);
    let frame = service
        .execute_preview_with_edr(&task, Some(2.0))
        .expect("HDR preview execution");
    let completion = service.complete_preview(task.token, Ok(frame));
    let frame = completion
        .events
        .into_iter()
        .find_map(|event| match event {
            lumicraft_service::PreviewEvent::FrameAccepted(frame) => Some(frame),
            _ => None,
        })
        .expect("HDR frame accepted");
    eprintln!(
        "hdr service frame: native={} edr_native={} edr_pixels={} rgba={}",
        frame.native.is_some(),
        frame.edr_native.is_some(),
        frame.edr_pixels.is_some(),
        frame.pixels.rgba.len()
    );
    assert!(
        frame.edr_native.is_some(),
        "HDR 原生 EDR 帧应走 GPU 快路并携带 RGBA16Float 显示纹理"
    );
    assert!(
        frame.edr_pixels.is_none(),
        "GPU 直出时不再回读 CPU EDR 样本"
    );
    assert!(!frame.pixels.rgba.is_empty(), "SDR 回退像素仍随帧交付");
    let edr = frame.edr_native.expect("EDR texture");
    assert_eq!(edr.color_space, 2);
    assert!(!edr.raw_handle().is_null());
}

#[test]
fn native_display_texture_holds_and_releases_work_lease() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 64u32;
    let height = 48u32;
    let src = sample_image(width, height);
    let fx = fixture(false);
    let pixel16 = u64::from(width) * u64::from(height) * 16;
    let budget = Arc::new(lumicraft_service::budget::ResourceBudget::new(
        lumicraft_service::budget::BudgetConfig {
            max_work_bytes: pixel16 * 4,
            ..lumicraft_service::budget::BudgetConfig::default()
        },
    ));
    let gpu = PreviewGpu::with_budget(Arc::clone(&budget));
    let fast = gpu
        .preview_on_image(Some("native-lease"), &src, &fx.chain, Some(0), None)
        .expect("native preview under budget");
    let native = fast.native.expect("native texture");
    let held = budget.snapshot().work;
    let base_and_transient_floor = pixel16;
    assert!(held >= base_and_transient_floor);
    assert_eq!(
        held,
        pixel16 + u64::from(width) * u64::from(height) * 4,
        "缓存底图与 RGBA8 显示纹理各持一份租约"
    );
    drop(native);
    assert_eq!(budget.snapshot().work, pixel16, "显示纹理释放后归还其租约");
    drop(gpu);
    assert_eq!(budget.snapshot().work, 0, "会话释放后缓存租约全部归还");
}

#[test]
fn failed_gpu_raw_develop_returns_none_without_lease_and_recovers() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 96u32;
    let height = 72u32;
    let src = sample_image(width, height);
    let fx = fixture(false);
    let pixel16 = u64::from(width) * u64::from(height) * 16;
    let budget = Arc::new(lumicraft_service::budget::ResourceBudget::new(
        lumicraft_service::budget::BudgetConfig {
            max_work_bytes: pixel16 * 4,
            ..lumicraft_service::budget::BudgetConfig::default()
        },
    ));
    let gpu = PreviewGpu::with_budget(Arc::clone(&budget));
    let request = lumicraft_service::preview_metal::RawDevelopRequest {
        settings: lumicraft_io::raw::RawSettings {
            exposure_ev: 0.0,
            temperature_offset: 0.0,
            tint_offset: 0.0,
            develop: None,
        },
        scale: 1.0,
        region: None,
        exif_orientation: None,
    };
    let failed = gpu.preview_on_raw(
        "bad-raw-filter",
        b"not a raw image",
        "public.jpeg",
        &request,
        &fx.chain,
        (0.0, 0.0),
        (width, height),
        None,
        None,
        None,
    );
    assert!(failed.is_none(), "非法 RAW 显影必须失败回退");
    assert_eq!(budget.snapshot().work, 0, "GPU 失败不得留下未归还租约");
    let recovered = gpu
        .preview_on_image(Some("recovered"), &src, &fx.chain, None, None)
        .expect("同一会话应能在失败后继续完成预览");
    assert_eq!((recovered.width, recovered.height), (width, height));
    assert!(budget.snapshot().work > 0);
    drop(gpu);
    assert_eq!(budget.snapshot().work, 0, "会话释放后租约全部归还");
}

#[test]
fn native_display_lease_failure_falls_back_without_double_free() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let width = 64u32;
    let height = 48u32;
    let src = sample_image(width, height);
    let fx = fixture(false);
    let pixel16 = u64::from(width) * u64::from(height) * 16;
    // 底图缓存 16B/px + 过渡 16B/px 刚好可租；显示纹理 4B/px 不足时必须干净回退，不能二次释放。
    let budget = Arc::new(lumicraft_service::budget::ResourceBudget::new(
        lumicraft_service::budget::BudgetConfig {
            max_work_bytes: pixel16 * 2,
            ..lumicraft_service::budget::BudgetConfig::default()
        },
    ));
    let gpu = PreviewGpu::with_budget(Arc::clone(&budget));
    let result = gpu.preview_on_image(Some("display-lease-fail"), &src, &fx.chain, Some(0), None);
    assert!(result.is_none(), "显示纹理租约不足应回退而非崩溃");
    assert!(
        budget.snapshot().work <= pixel16,
        "失败后只保留已缓存底图租约"
    );
    drop(gpu);
    assert_eq!(budget.snapshot().work, 0, "会话释放后全部归还");
}

#[test]
fn service_fit_preview_native_direct_with_default_budget() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../artifacts/v4-05-verification/fixtures/_DSC3073.JPG");
    if !path.exists() {
        eprintln!("skip: JPEG fixture unavailable");
        return;
    }
    let service = lumicraft_service::EditorService::new();
    service.open(&path).unwrap();
    // 模拟桌面已有一帧完成原生呈现（native_ready）后请求适窗。
    let decision = service
        .request_preview_observed_scoped(
            1,
            lumicraft_service::ViewportSignature {
                width: 1820,
                height: 1214,
                dpr_milli: 2000,
                pan_x: 0,
                pan_y: 0,
            },
            lumicraft_core::RenderTarget::Fit {
                width: 1820,
                height: 1214,
            },
            lumicraft_service::Observation::After,
            None,
        )
        .unwrap();
    let mut task = match decision {
        lumicraft_service::PreviewDecision::Start(t)
        | lumicraft_service::PreviewDecision::Queue(t) => t,
    };
    task.native_color_space = Some(0);
    let frame = service.execute_preview_with_edr(&task, None).unwrap();
    eprintln!(
        "native={} rgba_len={} render_plan={}",
        frame.native.is_some(),
        frame.pixels.rgba.len(),
        frame.plan_id
    );
    assert!(frame.native.is_some(), "默认预算下适窗应产出原生显示纹理");
    let _ = service.complete_preview(task.token, Ok(frame));
    assert!(service.budget_snapshot().work > 0);
}

#[test]
fn service_interactive_pure_exposure_native_direct() {
    let _route_guard = GPU_ROUTE_LOCK.lock().unwrap();
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../artifacts/v4-05-verification/fixtures/_DSC3073.JPG");
    if !path.exists() {
        eprintln!("skip: JPEG fixture unavailable");
        return;
    }
    let service = lumicraft_service::EditorService::new();
    service.open(&path).unwrap();
    // 先做一帧非原生正式适窗，复现桌面初始 CPU/GPU 底图缓存。
    let warm = service
        .request_preview_observed_scoped(
            100,
            lumicraft_service::ViewportSignature {
                width: 1820,
                height: 1214,
                dpr_milli: 2000,
                pan_x: 0,
                pan_y: 0,
            },
            lumicraft_core::RenderTarget::Fit {
                width: 1820,
                height: 1214,
            },
            lumicraft_service::Observation::After,
            None,
        )
        .unwrap();
    let warm_task = match warm {
        lumicraft_service::PreviewDecision::Start(t)
        | lumicraft_service::PreviewDecision::Queue(t) => t,
    };
    let warm_frame = service.execute_preview_with_edr(&warm_task, None).unwrap();
    let _ = service.complete_preview(warm_task.token, Ok(warm_frame));
    eprintln!("after warm work={}", service.budget_snapshot().work);
    let token = service.begin_gesture_intent(1).unwrap();
    service
        .draft_apply_intent(
            token,
            1,
            1,
            &[lumicraft_service::EditPatch::Global {
                key: "exposure.ev".into(),
                value: lumicraft_core::ParamValue::F32(0.4),
            }],
        )
        .unwrap();
    let decision = service
        .request_preview_observed_scoped(
            101,
            lumicraft_service::ViewportSignature {
                width: 1820,
                height: 1214,
                dpr_milli: 2000,
                pan_x: 0,
                pan_y: 0,
            },
            lumicraft_core::RenderTarget::Fit {
                width: 1820,
                height: 1214,
            },
            lumicraft_service::Observation::After,
            Some(1),
        )
        .unwrap();
    let mut task = match decision {
        lumicraft_service::PreviewDecision::Start(t)
        | lumicraft_service::PreviewDecision::Queue(t) => t,
    };
    task.native_color_space = Some(1);
    let frame = service.execute_preview_with_edr(&task, None).unwrap();
    eprintln!(
        "interactive native={} rgba_len={} render_us? plan={}",
        frame.native.is_some(),
        frame.pixels.rgba.len(),
        frame.plan_id
    );
    assert!(frame.native.is_some(), "交互纯曝光适窗应产出原生显示纹理");
    let _ = service.complete_preview(task.token, Ok(frame));
    let _ = service.draft_cancel_intent(1);
}
