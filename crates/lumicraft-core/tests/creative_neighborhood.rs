//! V4-14/6 · 共享构图后邻域算子（柔焦 → 扩展辉光）的像素与同源回归：
//! 半径/阈值/半径变化、整幅与分带/ROI 逐像素对照、接缝、透明边缘与颗粒坐标。

#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::float_cmp,
    clippy::field_reassign_with_default,
    clippy::uninlined_format_args
)]

use lumicraft_core::{
    CREATIVE_STYLE_ENGINE_VERSION, ColorMix, CreativeStyleSegment, Curves, EffectStack, Framing,
    GlowExtension, GrainSize, ImageVersions, ImagingSnapshot, ParamSet, PixelRegion, RenderPlan,
    RenderTarget, SoftFocus, SourceIdentity, SourceKind, StyleComponent, WorkingImage,
    execute_full_band, execute_plan,
};

const W: u32 = 64;
const H: u32 = 32;

fn versions() -> ImageVersions {
    ImageVersions {
        engine: CREATIVE_STYLE_ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

fn snapshot(style: CreativeStyleSegment) -> ImagingSnapshot {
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
        source: SourceIdentity::new("v414-neighborhood-source-hex-0000000000000000000000000000"),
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

fn fixture() -> WorkingImage {
    let mut data = vec![0.0f32; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            let level = if x < W / 2 { 0.2 } else { 0.8 };
            let (r, g, b) = if (8..14).contains(&y) && (40..48).contains(&x) {
                (1.6, 1.5, 1.2) // 高光亮源
            } else {
                (level, level, level)
            };
            let alpha = if x >= W - 4 { 0.0 } else { 1.0 };
            data[i] = r;
            data[i + 1] = g;
            data[i + 2] = b;
            data[i + 3] = alpha;
        }
    }
    WorkingImage::from_samples(W, H, W as usize * 4, data).unwrap()
}

fn comp(strength: u8) -> StyleComponent {
    StyleComponent {
        enabled: true,
        strength_percent: strength,
    }
}

fn style_with(
    soft: Option<(u8, u8)>,
    glow: Option<(u16, u8, u8)>,
    grain: Option<u8>,
) -> CreativeStyleSegment {
    let mut seg = CreativeStyleSegment::default();
    seg.version = lumicraft_core::CREATIVE_STYLE_V2_SEGMENT_VERSION;
    seg.effects = Some(EffectStack {
        soft_focus: soft.map(|(u, r)| SoftFocus {
            component: comp(u),
            radius: r,
        }),
        glow_ext: glow.map(|(threshold, radius, u)| GlowExtension {
            component: comp(u),
            threshold,
            radius,
        }),
        grain_size: grain.map(|coarseness| GrainSize {
            component: comp(60),
            coarseness,
        }),
        ..EffectStack::default()
    });
    seg
}

fn run_full(style: CreativeStyleSegment) -> WorkingImage {
    let plan = RenderPlan::compile(&snapshot(style), RenderTarget::Full).unwrap();
    execute_plan(&plan, &fixture(), u64::MAX).unwrap()
}

fn pixel(image: &WorkingImage, x: u32, y: u32) -> [f32; 4] {
    let i = ((y * image.width() + x) * 4) as usize;
    let s = image.as_slice();
    [s[i], s[i + 1], s[i + 2], s[i + 3]]
}

fn max_diff(a: &[f32], b: &[f32]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| (x - y).abs())
        .fold(0.0f32, f32::max)
}

#[test]
fn soft_focus_radius_changes_edge_and_preserves_alpha() {
    let small = run_full(style_with(Some((100, 2)), None, None));
    let large = run_full(style_with(Some((100, 8)), None, None));
    let edge = (31, 16);
    assert!(
        (pixel(&small, edge.0, edge.1)[0] - pixel(&large, edge.0, edge.1)[0]).abs() > 1e-3,
        "不同柔焦半径必须在清晰边界产生不同像素"
    );
    assert!(
        (pixel(&small, 4, 16)[0] - pixel(&large, 4, 16)[0]).abs() < 1e-4,
        "远离边界的平坦区不应因柔焦半径改变"
    );
    assert_eq!(pixel(&large, W - 2, 16)[3], 0.0, "透明边缘 alpha 保持原值");
    assert_eq!(
        pixel(&large, W - 2, 16)[0],
        0.8,
        "透明像素不被邻域改写（不漏色）"
    );
}

#[test]
fn glow_threshold_and_radius_change_highlight_neighborhood() {
    let low_t = run_full(style_with(None, Some((500, 4, 100)), None));
    let high_t = run_full(style_with(None, Some((900, 4, 100)), None));
    let wide = run_full(style_with(None, Some((500, 12, 100)), None));
    let near = (50, 16);
    assert!(
        (pixel(&low_t, near.0, near.1)[0] - pixel(&high_t, near.0, near.1)[0]).abs() > 1e-3,
        "不同辉光阈值必须改变高光邻域"
    );
    assert!(
        (pixel(&low_t, near.0, near.1)[0] - pixel(&wide, near.0, near.1)[0]).abs() > 1e-4,
        "不同扩散半径必须改变邻域贡献"
    );
    assert!(
        (pixel(&low_t, 4, 16)[0] - pixel(&wide, 4, 16)[0]).abs() < 1e-4,
        "远处暗区不参与辉光扩散"
    );
    assert_eq!(
        pixel(&wide, W - 2, 10)[3],
        0.0,
        "高光旁的透明边缘 alpha 保持原值"
    );
}

#[test]
fn full_bands_and_region_match_with_both_neighborhoods_and_grain() {
    let style = style_with(Some((70, 6)), Some((650, 10, 80)), Some(3));
    let full = run_full(style.clone());
    let plan = RenderPlan::compile(&snapshot(style.clone()), RenderTarget::Full).unwrap();
    let input = fixture();
    let top = execute_full_band(&plan, &input, 0, 16).unwrap();
    let bottom = execute_full_band(&plan, &input, 16, 16).unwrap();
    let mut stitched = Vec::with_capacity((W * H * 4) as usize);
    stitched.extend_from_slice(top.as_slice());
    stitched.extend_from_slice(bottom.as_slice());
    assert!(
        max_diff(full.as_slice(), &stitched) < 1e-5,
        "整幅与两带拼接必须逐像素一致（含接缝、透明区与颗粒位置）"
    );

    let region_plan = RenderPlan::compile(
        &snapshot(style),
        RenderTarget::Region(PixelRegion {
            x: 0,
            y: 8,
            width: W,
            height: 16,
        }),
    )
    .unwrap();
    let region = execute_plan(&region_plan, &input, u64::MAX).unwrap();
    let expected = &full.as_slice()[(8 * W as usize * 4)..(24 * W as usize * 4)];
    assert!(
        max_diff(region.as_slice(), expected) < 1e-5,
        "ROI 与整幅对应区域必须逐像素一致"
    );
    // 横向偏移的 ROI 也必须与整幅同一窗逐像素一致。
    let (rx, rw, ry, rh) = (5u32, 20u32, 6u32, 14u32);
    let offset_plan = RenderPlan::compile(
        &snapshot(style_with(Some((70, 6)), Some((650, 10, 80)), Some(3))),
        RenderTarget::Region(PixelRegion {
            x: rx,
            y: ry,
            width: rw,
            height: rh,
        }),
    )
    .unwrap();
    let offset = execute_plan(&offset_plan, &input, u64::MAX).unwrap();
    let mut want = Vec::with_capacity((rw * rh * 4) as usize);
    for y in ry..ry + rh {
        let start = ((y * W + rx) * 4) as usize;
        want.extend_from_slice(&full.as_slice()[start..start + rw as usize * 4]);
    }
    assert_eq!(
        max_diff(offset.as_slice(), &want),
        0.0,
        "横纵向偏移的 ROI 必须与整幅对应窗口逐像素一致"
    );
}

#[test]
fn creative_identity_distinguishes_soft_focus_and_glow_parameters() {
    let a = style_with(Some((70, 2)), Some((650, 4, 80)), None);
    let b = style_with(Some((70, 8)), Some((650, 4, 80)), None);
    let c = style_with(Some((70, 2)), Some((900, 4, 80)), None);
    assert_ne!(a.imaging_identity(), b.imaging_identity());
    assert_ne!(a.imaging_identity(), c.imaging_identity());
}

#[test]
fn offset_roi_beyond_halo_matches_full_crop() {
    // 区域首行不在图像顶端（read_y0 > 0）时，邻域滑窗必须与整幅同一窗口一致；
    // 旧实现漏预填窗口会让首行结果依赖缓冲区起点。
    let style = style_with(Some((70, 2)), Some((650, 4, 80)), None);
    let full = run_full(style.clone());
    let (rx, ry, rw, rh) = (36u32, 16u32, 16u32, 12u32);
    let plan = RenderPlan::compile(
        &snapshot(style),
        RenderTarget::Region(PixelRegion {
            x: rx,
            y: ry,
            width: rw,
            height: rh,
        }),
    )
    .unwrap();
    let region = execute_plan(&plan, &fixture(), u64::MAX).unwrap();
    let mut want = Vec::with_capacity((rw * rh * 4) as usize);
    for y in ry..ry + rh {
        let start = ((y * W + rx) * 4) as usize;
        want.extend_from_slice(&full.as_slice()[start..start + rw as usize * 4]);
    }
    assert!(
        max_diff(region.as_slice(), &want) < 1e-5,
        "read_y0 > 0 的 ROI 滑窗必须与整幅对应窗口一致"
    );
}
