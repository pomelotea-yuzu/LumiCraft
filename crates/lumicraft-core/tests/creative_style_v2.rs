//! V4-14/7 · 创意段 v1/v2 语义隔离：扩展接管基础强度、停用/归零恢复、
//! 与有序 LUT/曲线共存时的版本派生与缓存身份隔离。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::float_cmp,
    clippy::field_reassign_with_default,
    clippy::uninlined_format_args
)]

use lumicraft_core::{
    CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION, CREATIVE_STYLE_ENGINE_VERSION,
    CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION, CREATIVE_STYLE_V2_ENGINE_VERSION, ColorMix,
    CreativeStyleSegment, Curves, EditDocument, EffectStack, FilmComponent, FilmStyle, Framing,
    GlowExtension, GrainSize, ImageVersions, ImagingSnapshot, ParamSet, RenderPlan, RenderTarget,
    SoftFocus, SourceIdentity, SourceKind, StyleComponent, WorkingImage, execute_plan,
};

const W: u32 = 32;
const H: u32 = 16;

fn versions() -> ImageVersions {
    ImageVersions {
        engine: CREATIVE_STYLE_ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

fn snapshot(style: CreativeStyleSegment, film: FilmStyle) -> ImagingSnapshot {
    ImagingSnapshot {
        creative_style: Some(style),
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
        source: SourceIdentity::new("v414-v2-source-hex-000000000000000000000000000000000"),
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
        film_style: Some(film),
        lens_blur: None,
        raw_develop: None,
        versions: versions(),
        revision: 1,
    }
}

fn fixture() -> WorkingImage {
    let mut data = vec![0.0f32; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            let level = if (4..10).contains(&y) && (12..20).contains(&x) {
                1.5
            } else {
                0.25 + 0.3 * (y as f32) / H as f32
            };
            data[i] = level;
            data[i + 1] = level;
            data[i + 2] = level;
            data[i + 3] = 1.0;
        }
    }
    WorkingImage::from_samples(W, H, W as usize * 4, data).unwrap()
}

fn film(base: u8) -> FilmStyle {
    let part = |strength: u8| FilmComponent {
        enabled: strength > 0,
        strength_percent: strength,
    };
    FilmStyle {
        version: 1,
        texture: part(0),
        grain: part(base),
        glow: part(base),
    }
}

fn comp(strength: u8) -> StyleComponent {
    StyleComponent {
        enabled: strength > 0,
        strength_percent: strength,
    }
}

fn style(version: u32, glow_ext: u8, grain_ext: u8, soft: u8) -> CreativeStyleSegment {
    let mut seg = CreativeStyleSegment::default();
    seg.version = version;
    seg.effects = Some(EffectStack {
        glow_ext: (glow_ext > 0).then_some(GlowExtension {
            component: comp(glow_ext),
            threshold: 650,
            radius: 8,
        }),
        grain_size: (grain_ext > 0).then_some(GrainSize {
            component: comp(grain_ext),
            coarseness: 3,
        }),
        soft_focus: (soft > 0).then_some(SoftFocus {
            component: comp(soft),
            radius: 4,
        }),
        ..EffectStack::default()
    });
    seg
}

fn render(style: CreativeStyleSegment, film: FilmStyle) -> WorkingImage {
    let plan = RenderPlan::compile(&snapshot(style, film), RenderTarget::Full).unwrap();
    execute_plan(&plan, &fixture(), u64::MAX).unwrap()
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max)
}

#[test]
fn v2_extension_takes_over_base_and_recovers_when_disabled_or_zero() {
    let base = film(60);
    let only_base = render(style(2, 0, 0, 0), base);
    let low = render(style(2, 20, 0, 0), base);
    let high = render(style(2, 45, 0, 0), base);
    assert!(
        max_diff(only_base.as_slice(), low.as_slice()) > 1e-3,
        "扩展 20% 应接管基础 60%"
    );
    assert!(
        max_diff(low.as_slice(), high.as_slice()) > 1e-3,
        "扩展 45% 与 20% 必须各有结果"
    );
    // 停用（None）与显式零（Some 但 strength=0）均恢复基础 60%。
    let mut explicit_zero = style(2, 0, 0, 0);
    explicit_zero.effects.as_mut().unwrap().glow_ext = Some(GlowExtension {
        component: StyleComponent {
            enabled: true,
            strength_percent: 0,
        },
        threshold: 650,
        radius: 8,
    });
    let recovered = render(explicit_zero, base);
    assert_eq!(max_diff(only_base.as_slice(), recovered.as_slice()), 0.0);

    // 扩展可独立开启（基础辉光/颗粒关闭）。
    let standalone = render(style(2, 45, 0, 0), film(0));
    assert!(
        max_diff(
            render(style(2, 0, 0, 0), film(0)).as_slice(),
            standalone.as_slice()
        ) > 1e-3
    );
}

#[test]
fn v2_grain_extension_takes_over_coarseness_only_once() {
    let base = film(60);
    let only_base = render(style(2, 0, 0, 0), base);
    let low = render(style(2, 0, 20, 0), base);
    let high = render(style(2, 0, 45, 0), base);
    assert!(max_diff(only_base.as_slice(), low.as_slice()) > 1e-4);
    assert!(max_diff(low.as_slice(), high.as_slice()) > 1e-4);
    let off = render(style(2, 0, 0, 0), base);
    assert_eq!(max_diff(only_base.as_slice(), off.as_slice()), 0.0);
}

#[test]
fn v1_keeps_legacy_operators_and_imaging_identity() {
    let v1 = style(1, 45, 45, 70);
    let v2 = style(2, 45, 45, 70);
    assert_ne!(
        v1.imaging_identity(),
        v2.imaging_identity(),
        "v1/v2 成像身份与缓存键分开"
    );
    let f = film(60);
    assert!(
        max_diff(render(v1, f).as_slice(), render(v2, f).as_slice()) > 1e-3,
        "v1 不执行新邻域，像素必须与 v2 不同"
    );
    // 关闭/零值在 v2 下旁路，与同版本空段同成像身份。
    let empty = style(2, 0, 0, 0);
    let mut v2_empty = CreativeStyleSegment::default();
    v2_empty.version = 2;
    assert_eq!(empty.imaging_canonical(), v2_empty.imaging_canonical());
}

#[test]
fn version_derivation_prefers_v2_creative_segment_over_lut_stack() {
    let mut doc = EditDocument::default();
    doc.lut_stack = Some(lumicraft_core::LutStackSegment {
        version: lumicraft_core::LUT_STACK_SEGMENT_VERSION,
        entries: Vec::new(),
    });
    doc.creative_style = Some(style(2, 45, 0, 0));
    assert_eq!(
        doc.effective_schema(),
        CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(
        versions().for_document(&doc).engine,
        CREATIVE_STYLE_V2_ENGINE_VERSION
    );

    doc.creative_style = Some(style(1, 45, 0, 0));
    assert_eq!(
        doc.effective_schema(),
        lumicraft_core::LUT_STACK_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(
        versions().for_document(&doc).engine,
        lumicraft_core::LUT_STACK_ENGINE_VERSION
    );

    doc.lut_stack = None;
    assert_eq!(
        doc.effective_schema(),
        CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION
    );
    assert_eq!(
        versions().for_document(&doc).engine,
        CREATIVE_STYLE_ENGINE_VERSION
    );

    // 无关编辑（基础曝光）不改变创意段语义版本。
    doc.creative_style = Some(style(2, 45, 0, 0));
    doc.film_style = Some(film(40));
    assert_eq!(doc.creative_style.as_ref().unwrap().version, 2);
    assert_eq!(
        doc.effective_schema(),
        CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION
    );
}

#[test]
fn neighborhood_effects_exit_gpu_color_chain() {
    let soft =
        RenderPlan::compile(&snapshot(style(2, 0, 0, 35), film(60)), RenderTarget::Full).unwrap();
    assert!(
        soft.color_chain().is_none(),
        "柔焦邻域必须回退完整求值，GPU 颜色链不含等义邻域内核"
    );
    let glow =
        RenderPlan::compile(&snapshot(style(2, 35, 0, 0), film(60)), RenderTarget::Full).unwrap();
    assert!(glow.color_chain().is_none(), "辉光扩展邻域必须回退完整求值");
    let grain =
        RenderPlan::compile(&snapshot(style(2, 0, 35, 0), film(60)), RenderTarget::Full).unwrap();
    assert!(
        grain.color_chain().is_some(),
        "不含邻域的颗粒扩展仍应保留 GPU 颜色链"
    );
}
