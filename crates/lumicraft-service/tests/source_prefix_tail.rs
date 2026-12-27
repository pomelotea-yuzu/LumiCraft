//! V4-5.5/2.2 · GPU 源阶段前缀 + CPU 尾段混合执行对照：
//! 验证含构图/裁框/形变、手动蒙版/画笔局部、蒙版作用域 LUT 与胶片/光效的计划，
//! 先由 GPU 颜色链完成源网格前缀，再由同一配方的 CPU 尾段完成剩余阶段与目标取样，
//! 结果与整条 CPU 正式求值一致；并验证正式服务入口确实走 GPU 前缀。
#![cfg(target_os = "macos")]
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::field_reassign_with_default,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "合成夹具、数值容差比较与正式服务入口联调集中在验证文件"
)]

use lumicraft_core::creative_style::{
    ColorGrade, EffectStack, FadeEffect, GradientMap, StyleComponent, StyleRange, StyleStop,
    VignetteEffect,
};
use lumicraft_core::local::{BrushStroke, LocalRegion, RegionGeometry};
use lumicraft_core::manual_mask::{
    BlendOp, ComponentGeometry, EdgeAdjust, ManualMask, ManualMaskSegment, MaskComponent,
};
use lumicraft_core::{
    ColorMix, CreativeStyleSegment, CropRect, CurveChannel, CurvePoint, Curves, FilmComponent,
    FilmStyle, Framing, GradientEnd, ImageVersions, ImagingSnapshot, LOCAL_LUT_INTERPRETATION,
    LocalLutRef, LutCube, ParamSet, ParamValue, PixelRegion, RenderPlan, RenderTarget, STYLE_TICKS,
    SourceIdentity, SourceKind, SourcePrefix, ToneCurve, VerifiedLut, WorkingImage, execute_plan,
    execute_tail_from_source, spec_for_str,
};
use lumicraft_service::preview_metal::{PreviewGpu, color_chain_runs};
use lumicraft_service::{
    EditPatch, EditorService, Observation, PreviewDecision, PreviewEvent, ViewportSignature,
};
use std::sync::Arc;

#[path = "support/ramp.rs"]
mod ramp;

fn param_set(pairs: &[(&str, f32)]) -> ParamSet {
    let mut set = ParamSet::new();
    for (key, value) in pairs {
        let spec = spec_for_str(key).expect("参数键存在");
        set.insert(&spec.key, ParamValue::F32(*value), SourceKind::Ordinary)
            .expect("参数值合法");
    }
    set
}

fn base_snapshot() -> ImagingSnapshot {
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
        source: SourceIdentity::new("v455-tail-fixture-source-hex-000000000000000000000000"),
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
        film_style: None,
        lens_blur: None,
        raw_develop: None,
        versions: ImageVersions {
            engine: lumicraft_core::CREATIVE_STYLE_ENGINE_VERSION.to_string(),
            source_interpretation: "1".to_string(),
            raw_mapping: None,
            codec_policy: "2".to_string(),
        },
        revision: 1,
    }
}

fn sample_image(width: u32, height: u32) -> WorkingImage {
    let mut data = vec![0f32; (width * height * 4) as usize];
    for y in 0..height {
        for x in 0..width {
            let i = ((y * width + x) * 4) as usize;
            let fx = x as f32 / (width - 1).max(1) as f32;
            let fy = y as f32 / (height - 1).max(1) as f32;
            data[i] = -0.05 + 1.3 * fx;
            data[i + 1] = 0.04 + 1.0 * fy;
            data[i + 2] = 0.08 + 0.9 * (1.0 - fx) * fy;
            data[i + 3] = if (x + y) % 6 == 0 { 0.6 } else { 1.0 };
        }
    }
    WorkingImage::from_samples(width, height, width as usize * 4, data).unwrap()
}

fn add_tone(snapshot: &mut ImagingSnapshot) {
    snapshot.params = param_set(&[
        ("exposure.ev", 0.35),
        ("color.temperature", 0.3),
        ("tone.highlights", -0.4),
        ("tone.shadows", 0.45),
        ("tone.contrast", 0.25),
    ]);
    let mut curves = Curves::default();
    curves.set(
        CurveChannel::Rgb,
        Some(ToneCurve {
            interpolation: lumicraft_core::CurveInterpolation::default(),
            points: vec![
                CurvePoint { x: 0, y: 0 },
                CurvePoint { x: 2048, y: 2380 },
                CurvePoint { x: 4096, y: 4096 },
            ],
        }),
    );
    snapshot.curves = curves;
    let mut mix = ColorMix::default();
    mix.blue.hue_shift = 8;
    mix.blue.saturation = 22;
    mix.red.lightness = 6;
    snapshot.color_mix = mix;
}

fn add_linear_local(snapshot: &mut ImagingSnapshot) {
    snapshot.local_regions.push(LocalRegion::linear(
        1,
        GradientEnd { x: 12.0, y: 10.0 },
        GradientEnd { x: 72.0, y: 56.0 },
        0.55,
    ));
}

fn add_style_and_film(snapshot: &mut ImagingSnapshot) {
    let comp = |strength: u8| StyleComponent {
        enabled: true,
        strength_percent: strength,
    };
    let mut style = CreativeStyleSegment::default();
    style.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: comp(60),
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [12, 18, 48],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [240, 210, 140],
                },
            ],
        }),
        ..ColorGrade::default()
    });
    style.effects = Some(EffectStack {
        fade: Some(FadeEffect {
            component: comp(45),
            range: StyleRange::whole_image(),
        }),
        vignette: Some(VignetteEffect {
            component: comp(70),
            inner: 260,
            outer: 900,
        }),
        ..EffectStack::default()
    });
    snapshot.creative_style = Some(style);
    snapshot.film_style = Some(FilmStyle {
        version: 1,
        texture: FilmComponent {
            enabled: true,
            strength_percent: 50,
        },
        grain: FilmComponent {
            enabled: true,
            strength_percent: 35,
        },
        glow: FilmComponent {
            enabled: true,
            strength_percent: 40,
        },
    });
}

fn assert_same(got: &WorkingImage, want: &WorkingImage, label: &str) {
    assert_eq!(
        (got.width(), got.height()),
        (want.width(), want.height()),
        "{label}"
    );
    let mut max_abs = 0f32;
    for (index, (a, b)) in got
        .as_slice()
        .iter()
        .zip(want.as_slice().iter())
        .enumerate()
    {
        let diff = (a - b).abs();
        max_abs = max_abs.max(diff);
        let tolerance = 6.0e-4 * (1.0 + b.abs());
        assert!(
            diff <= tolerance,
            "{label} sample {index}: got {a}, want {b} (tolerance {tolerance})"
        );
    }
    eprintln!("{label}: max_abs={max_abs:.6}");
}

fn check_hybrid(plan: &RenderPlan, src: &WorkingImage, label: &str) {
    let (chain, prefix) = plan.source_prefix_plan().expect("前缀计划应可用");
    let gpu = PreviewGpu::new();
    let prefixed = gpu
        .chain_on_image(None, src, &chain)
        .expect("GPU 前缀应成功");
    let tail =
        execute_tail_from_source(plan, &prefixed, prefix, u64::MAX, None).expect("CPU 尾段应成功");
    // 普通图曝光在工作图解码阶段施加；CPU 对照从同一份已曝光源开始（与实际服务入口一致）。
    let mut cpu_src = WorkingImage::from_samples(
        src.width(),
        src.height(),
        src.stride(),
        src.as_slice().to_vec(),
    )
    .expect("clone");
    if plan.snapshot.source_kind == SourceKind::Ordinary {
        cpu_src.apply_linear_gain(2f32.powf(plan.develop_inputs().exposure_ev));
    }
    let expected = execute_plan(plan, &cpu_src, u64::MAX).expect("CPU 完整求值");
    assert_same(&tail, &expected, label);
}

#[test]
fn gpu_prefix_tail_matches_cpu_with_crop_framing_and_styles() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let src = sample_image(96, 72);
    let mut cases = Vec::new();
    let mut cropped = base_snapshot();
    add_tone(&mut cropped);
    add_linear_local(&mut cropped);
    add_style_and_film(&mut cropped);
    cropped.framing = Framing {
        quarter_turns: 1,
        angle_tenths: 0,
    };
    cropped.crop = Some(CropRect {
        x: 4,
        y: 10,
        width: 64,
        height: 72,
    });
    cases.push(("crop-quarter", cropped));

    let mut rotated = base_snapshot();
    add_tone(&mut rotated);
    add_linear_local(&mut rotated);
    add_style_and_film(&mut rotated);
    rotated.framing = Framing {
        quarter_turns: 3,
        angle_tenths: 150,
    };
    cases.push(("fine-angle", rotated));

    for (name, snapshot) in cases {
        let region = PixelRegion {
            x: 8,
            y: 8,
            width: 40,
            height: 36,
        };
        let targets = [
            RenderTarget::Full,
            RenderTarget::Fit {
                width: 60,
                height: 50,
            },
            RenderTarget::Region(region),
            RenderTarget::Scaled {
                region,
                width: 72,
                height: 60,
            },
        ];
        for target in targets {
            let plan = RenderPlan::compile(&snapshot, target).expect("compile");
            assert!(plan.color_chain().is_none(), "构图/胶片组合不走完整 GPU 链");
            let (_, prefix) = plan.source_prefix_plan().expect("prefix plan");
            assert_eq!(prefix, SourcePrefix::ColorThroughLocals);
            check_hybrid(&plan, &src, &format!("{name}-{target:?}"));
        }
    }
}

#[test]
fn gpu_prefix_tail_matches_cpu_with_manual_masks_and_brush_local() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let src = sample_image(96, 72);
    let mut snapshot = base_snapshot();
    add_tone(&mut snapshot);
    add_style_and_film(&mut snapshot);
    let mask = ManualMask {
        id: 7,
        name: "主体".to_string(),
        enabled: true,
        components: vec![
            MaskComponent {
                id: 1,
                enabled: true,
                blend: BlendOp::Add,
                inverted: false,
                geometry: ComponentGeometry::Linear {
                    start: GradientEnd { x: 8.0, y: 10.0 },
                    end: GradientEnd { x: 70.0, y: 60.0 },
                },
            },
            MaskComponent {
                id: 2,
                enabled: true,
                blend: BlendOp::Subtract,
                inverted: false,
                geometry: ComponentGeometry::Radial {
                    center: GradientEnd { x: 48.0, y: 36.0 },
                    radius_x: 30.0,
                    radius_y: 22.0,
                    feather: 0.5,
                },
            },
        ],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: param_set(&[
            ("exposure.ev", 0.6),
            ("tone.highlights", -0.4),
            ("tone.shadows", 0.3),
            ("color.temperature", 0.35),
            ("color.tint", -0.2),
            ("color.saturation", 0.25),
        ]),
        boundary: None,
        protection: None,
    };
    snapshot.manual_masks = Some(ManualMaskSegment::new(vec![mask]));
    let brush = LocalRegion {
        id: 3,
        enabled: true,
        geometry: RegionGeometry::Brush {
            strokes: vec![BrushStroke {
                erase: false,
                radius: 14.0,
                feather: 0.4,
                paths: vec![vec![
                    GradientEnd { x: 20.0, y: 22.0 },
                    GradientEnd { x: 58.0, y: 40.0 },
                ]],
            }],
        },
        params: param_set(&[("exposure.ev", -0.45), ("tone.highlights", 0.25)]),
    };
    snapshot.local_regions.push(brush);
    let targets = [
        RenderTarget::Full,
        RenderTarget::Fit {
            width: 64,
            height: 48,
        },
        RenderTarget::Region(PixelRegion {
            x: 10,
            y: 8,
            width: 48,
            height: 40,
        }),
    ];
    for target in targets {
        let plan = RenderPlan::compile(&snapshot, target).expect("compile");
        assert!(plan.color_chain().is_none());
        let (_, prefix) = plan.source_prefix_plan().expect("prefix plan");
        assert_eq!(prefix, SourcePrefix::ColorThroughMono);
        check_hybrid(&plan, &src, &format!("masks-{target:?}"));
    }
}

#[test]
fn gpu_prefix_tail_matches_cpu_with_scoped_lut() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let src = sample_image(80, 60);
    let mask = ManualMask {
        id: 5,
        name: "范围".to_string(),
        enabled: true,
        components: vec![MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Linear {
                start: GradientEnd { x: 6.0, y: 6.0 },
                end: GradientEnd { x: 60.0, y: 50.0 },
            },
        }],
        edge: EdgeAdjust::NEUTRAL,
        refine: Vec::new(),
        inverted: false,
        params: param_set(&[("exposure.ev", 0.4), ("tone.shadows", 0.3)]),
        boundary: None,
        protection: None,
    };
    let mut snapshot = base_snapshot();
    add_tone(&mut snapshot);
    snapshot.manual_masks = Some(ManualMaskSegment::new(vec![mask]));
    let size = 3u32;
    let last = (size - 1) as f32;
    let mut samples = Vec::new();
    for z in 0..size {
        for y in 0..size {
            for x in 0..size {
                let r = x as f32 / last;
                let g = y as f32 / last;
                let b = z as f32 / last;
                samples.push((0.08 + 0.72 * r + 0.10 * g).min(1.0));
                samples.push((0.05 + 0.08 * r + 0.70 * g).min(1.0));
                samples.push((0.10 + 0.08 * g + 0.68 * b).min(1.0));
            }
        }
    }
    let sha = "1".repeat(64);
    let cube = LutCube::new(size, Arc::from(samples)).expect("cube");
    let verified = VerifiedLut::new(Arc::new(cube), sha.clone(), LOCAL_LUT_INTERPRETATION, None)
        .expect("verified");
    snapshot.local_lut = Some(
        LocalLutRef::new(sha, LOCAL_LUT_INTERPRETATION, 70)
            .expect("ref")
            .with_mask(5),
    );
    for target in [
        RenderTarget::Full,
        RenderTarget::Fit {
            width: 64,
            height: 48,
        },
    ] {
        let plan = RenderPlan::compile_with_local_lut(
            &snapshot,
            target,
            &[],
            Some(std::slice::from_ref(&verified)),
        )
        .expect("compile scoped lut");
        assert!(plan.color_chain().is_none());
        let (_, prefix) = plan.source_prefix_plan().expect("prefix plan");
        assert_eq!(prefix, SourcePrefix::ColorBeforeLocalLut);
        check_hybrid(&plan, &src, &format!("scoped-lut-{target:?}"));
    }
}

fn render_frame(
    service: &EditorService,
    target: RenderTarget,
    width: u32,
    height: u32,
) -> lumicraft_service::PreviewFrame {
    let seq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64 & 0x7fff_ffff);
    let decision = service
        .request_preview_observed_scoped(
            seq,
            ViewportSignature {
                width,
                height,
                dpr_milli: 2000,
                pan_x: 0,
                pan_y: 0,
            },
            target,
            Observation::After,
            None,
        )
        .expect("preview accepted");
    let task = match decision {
        PreviewDecision::Start(task) | PreviewDecision::Queue(task) => task,
    };
    let outcome = service.execute_preview(&task).expect("preview executes");
    service
        .complete_preview(task.token, Ok(outcome))
        .events
        .into_iter()
        .find_map(|event| match event {
            PreviewEvent::FrameAccepted(frame) => Some(frame),
            _ => None,
        })
        .expect("frame accepted")
}

#[test]
fn service_uses_gpu_prefix_for_crop_and_creative_style_tail() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let dir = std::env::temp_dir().join(format!("lumicraft-source-prefix-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let shot = dir.join("ramp.png");
    std::fs::write(&shot, ramp::ramp_png(400, 300, 255)).unwrap();
    let service = EditorService::new();
    service.open(&shot).unwrap();
    let comp = |strength: u8| StyleComponent {
        enabled: true,
        strength_percent: strength,
    };
    let mut style = CreativeStyleSegment::default();
    style.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: comp(55),
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [14, 22, 52],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [238, 208, 142],
                },
            ],
        }),
        ..ColorGrade::default()
    });
    style.effects = Some(EffectStack {
        fade: Some(FadeEffect {
            component: comp(40),
            range: StyleRange::whole_image(),
        }),
        ..EffectStack::default()
    });
    let token = service.begin_gesture().unwrap();
    service
        .draft_apply(
            token,
            &[
                EditPatch::Crop(Some(CropRect {
                    x: 20,
                    y: 15,
                    width: 320,
                    height: 240,
                })),
                EditPatch::CreativeStyle(Some(Box::new(style))),
            ],
        )
        .unwrap();
    service.draft_commit(token).unwrap();
    let target = RenderTarget::Fit {
        width: 240,
        height: 180,
    };
    let before = color_chain_runs();
    let frame = render_frame(&service, target, 240, 180);
    assert!(color_chain_runs() > before, "裁框+创意风格应走 GPU 源前缀");
    assert!(frame.pixels.width > 0 && frame.pixels.height > 0);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gpu_prefix_tail_matches_cpu_with_repair_base_only_prefix() {
    if !lumicraft_service::pointwise_metal::PointwiseGpu::available() {
        eprintln!("skip: Metal unavailable");
        return;
    }
    let src = sample_image(96, 72);
    let mut snapshot = base_snapshot();
    add_tone(&mut snapshot);
    add_linear_local(&mut snapshot);
    snapshot.repair_spots.push(lumicraft_core::RepairSpot::new(
        1,
        GradientEnd { x: 40.5, y: 30.5 },
    ));
    for target in [
        RenderTarget::Full,
        RenderTarget::Fit {
            width: 64,
            height: 48,
        },
    ] {
        let plan = RenderPlan::compile(&snapshot, target).expect("compile repair plan");
        assert!(plan.color_chain().is_none());
        let (_, prefix) = plan.source_prefix_plan().expect("prefix plan");
        assert_eq!(prefix, SourcePrefix::BaseOnly);
        check_hybrid(&plan, &src, &format!("repair-{target:?}"));
    }
}
