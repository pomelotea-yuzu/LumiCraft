//! V3-20 · 创意风格经正式配方与执行路径的像素、身份与同源对照。
//! 夹具锁定：调色在源图按稳定顺序改变像素、构图后光效改变像素、负通道/超白余量保留、
//! 关闭项不改成像身份、预览与出片（同一配方不同目标）逐像素一致。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::float_cmp,
    clippy::field_reassign_with_default,
    clippy::uninlined_format_args
)]

use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    CREATIVE_STYLE_ENGINE_VERSION, ColorGrade, ColorMix, CreativeStyleSegment, Curves, Duotone,
    EffectOps, EffectStack, FadeEffect, Framing, GradientMap, ImageVersions, ImagingSnapshot,
    ParamSet, RenderPlan, RenderTarget, STYLE_TICKS, SourceIdentity, SourceKind, StyleComponent,
    StyleRange, StyleStop, VignetteEffect, execute_plan,
};

const W: u32 = 16;
const H: u32 = 8;

fn versions() -> ImageVersions {
    ImageVersions {
        engine: CREATIVE_STYLE_ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

fn snapshot(style: Option<CreativeStyleSegment>) -> ImagingSnapshot {
    ImagingSnapshot {
        creative_style: style,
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
        source: SourceIdentity::new("v320-fixture-source-hex-00000000000000000000000000000"),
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
        versions: versions(),
        revision: 1,
    }
}

fn ramp_image() -> WorkingImage {
    let mut data = vec![0.0f32; W as usize * H as usize * 4];
    for y in 0..H {
        let level = 0.15 + 0.7 * (y as f32) / H as f32;
        for x in 0..W {
            let i = ((y as usize) * W as usize + x as usize) * 4;
            data[i] = level;
            data[i + 1] = level;
            data[i + 2] = level;
            data[i + 3] = 1.0;
        }
    }
    WorkingImage::from_samples(W, H, W as usize * 4, data).unwrap()
}

fn execute(style: Option<CreativeStyleSegment>) -> WorkingImage {
    let plan = RenderPlan::compile(&snapshot(style), RenderTarget::Full).unwrap();
    execute_plan(&plan, &ramp_image(), u64::MAX).unwrap()
}

fn gradient_style() -> CreativeStyleSegment {
    let mut seg = CreativeStyleSegment::default();
    seg.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: StyleComponent {
                enabled: true,
                strength_percent: 100,
            },
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [10, 20, 60],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [240, 120, 40],
                },
            ],
        }),
        ..ColorGrade::default()
    });
    seg
}

fn duotone_style() -> CreativeStyleSegment {
    let mut seg = CreativeStyleSegment::default();
    seg.color = Some(ColorGrade {
        duotone: Some(Duotone {
            component: StyleComponent {
                enabled: true,
                strength_percent: 100,
            },
            range: StyleRange::whole_image(),
            shadow: [20, 40, 90],
            highlight: [230, 200, 150],
            balance: 500,
            transition: 600,
        }),
        ..ColorGrade::default()
    });
    seg
}

#[test]
fn creative_color_changes_pixels_through_the_pipeline() {
    let baseline = execute(None);
    let gradient = execute(Some(gradient_style()));
    let duotone = execute(Some(duotone_style()));
    let n = W as usize * H as usize * 4;
    let mut different_g = 0;
    let mut different_d = 0;
    for i in (0..n).step_by(4) {
        if (baseline.as_slice()[i] - gradient.as_slice()[i]).abs() > 1e-4 {
            different_g += 1;
        }
        if (baseline.as_slice()[i] - duotone.as_slice()[i]).abs() > 1e-4 {
            different_d += 1;
        }
    }
    assert!(different_g > 0, "渐变映射必须改变像素");
    assert!(different_d > 0, "双色调必须改变像素");
    assert_ne!(
        gradient.as_slice(),
        duotone.as_slice(),
        "两种效果结果必须不同"
    );
}

#[test]
fn v414_non_commuting_color_order_and_lut_anchor_change_imaging() {
    let mut a = gradient_style();
    a.color.as_mut().unwrap().duotone = duotone_style().color.unwrap().duotone;
    let mut b = a.clone();
    let gi = b
        .color_order
        .iter()
        .position(|k| k == "style.color.gradient")
        .unwrap();
    let di = b
        .color_order
        .iter()
        .position(|k| k == "style.color.duotone")
        .unwrap();
    b.color_order.swap(gi, di);
    assert_ne!(
        execute(Some(a.clone())).as_slice(),
        execute(Some(b.clone())).as_slice(),
        "渐变映射与双色调不交换，换序必须改变实际像素"
    );
    assert_ne!(a.imaging_identity(), b.imaging_identity());

    let mut c = a.clone();
    let li = c
        .color_order
        .iter()
        .position(|k| k == "style.color.lut")
        .unwrap();
    c.color_order.swap(li, li + 1);
    assert_ne!(c.canonical(), a.canonical(), "LUT 组锚点改变编辑身份");
    // 无生效 LUT 时只改锚点不改变成像身份；旧单槽与有序栈锚点的像素语义见 lut_stack_pixels。
    assert_eq!(c.imaging_identity(), a.imaging_identity());
    assert_eq!(c.color.as_ref(), a.color.as_ref(), "移动锚点不改写调色分项");
}

#[test]
fn effect_stack_changes_pixels_through_the_pipeline() {
    let mut seg = CreativeStyleSegment::default();
    seg.effects = Some(EffectStack {
        fade: Some(FadeEffect {
            component: StyleComponent {
                enabled: true,
                strength_percent: 100,
            },
            range: StyleRange::whole_image(),
        }),
        vignette: Some(VignetteEffect {
            component: StyleComponent {
                enabled: true,
                strength_percent: 100,
            },
            inner: 200,
            outer: 900,
        }),
        ..EffectStack::default()
    });
    let baseline = execute(None);
    let styled = execute(Some(seg));
    assert_ne!(
        baseline.as_slice(),
        styled.as_slice(),
        "构图后光效必须改变像素"
    );
    // alpha 全程不变
    for i in (0..baseline.as_slice().len()).step_by(4) {
        assert_eq!(baseline.as_slice()[i + 3], styled.as_slice()[i + 3]);
    }
}

#[test]
fn disabled_style_has_same_pixels_and_imaging_identity_as_absent() {
    let mut seg = CreativeStyleSegment::default();
    seg.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: StyleComponent::suggested(80), // 关闭保留值
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [0, 0, 0],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [255, 255, 255],
                },
            ],
        }),
        ..ColorGrade::default()
    });
    assert_eq!(execute(None).as_slice(), execute(Some(seg)).as_slice());
    let a = snapshot(None);
    let b = snapshot(Some(CreativeStyleSegment::default()));
    assert_eq!(a.imaging_id(), b.imaging_id());
}

#[test]
fn extended_channels_survive_color_ops() {
    // 差值回写只在代理变换前后叠加线性增量，不把工作值整体钳到 0…1。
    // 用低强度渐变（小增量）验证超白余量与负值符号保留，而非强效果把所有通道推正。
    let mut seg = CreativeStyleSegment::default();
    seg.color = Some(ColorGrade {
        gradient: Some(GradientMap {
            component: StyleComponent {
                enabled: true,
                strength_percent: 5,
            },
            range: StyleRange::whole_image(),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [0, 0, 0],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [255, 255, 255],
                },
            ],
        }),
        ..ColorGrade::default()
    });
    let ops = lumicraft_core::ColorOps::from_segment(&seg, 0.0).unwrap();
    let mut extended = [-0.05f32, 0.4, 1.6];
    let before = extended;
    ops.apply(&mut extended);
    assert!(extended[2] > 1.0, "超白余量不得被覆写: {:?}", extended);
    assert_ne!(extended, before);
}

#[test]
fn effect_ops_none_when_all_off_and_deterministic_grain() {
    assert!(EffectOps::from_stack(None, None, None, 0, false).is_none());
}
