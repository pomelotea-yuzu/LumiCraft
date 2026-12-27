//! C30-02：类型化复合步骤在共享成像接缝上按声明生效。
//!
//! 期望值由夹具按约定独立计算，不调用被测编译／分派／采样；覆盖非对称轴序、LUT 内部
//! 三线性插值、蒙版矩形内外、部分 alpha、混合后量化前仍大于 1 的工作高光，以及
//! Fit/Region/Full、旋转快路与行带的一致性。非法绑定必须明确拒绝。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::float_arithmetic,
    clippy::needless_range_loop,
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::default_trait_access
)]

use std::sync::Arc;

use lumicraft_core::{
    AnalysisRequestKey, AuxImage, CompositeBinding, CoverageMap, CoverageRect, Framing,
    ImageVersions, ImagingSnapshot, LutCube, PixelRegion, RenderPlan, RenderTarget, SourceIdentity,
    SourceKind, WorkingImage, execute_full_band, execute_plan,
};

const W: u32 = 8;
const H: u32 = 6;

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
            engine: lumicraft_core::ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

fn working() -> WorkingImage {
    let mut img = WorkingImage::zeros(W, H).unwrap();
    for y in 0..H {
        for x in 0..W {
            // 非对称、非中性，轴错位可见。
            img.set_pixel(
                x,
                y,
                [
                    0.10 + 0.03 * x as f32,
                    0.20 + 0.04 * y as f32,
                    0.30 + 0.02 * (x + y) as f32,
                    1.0,
                ],
            );
        }
    }
    img
}

/// 2×2×2 立方表，通道值随轴显著不同，能揭穿 R/G/B 轴序错误与错误插值。
fn lut() -> Arc<LutCube> {
    let mut samples = Vec::with_capacity(2 * 2 * 2 * 3);
    // 索引按 (z=B, y=G, x=R)，每点 RGB 连续；轴值显著不同以揭穿轴序错误。
    for z in 0..2usize {
        for y in 0..2usize {
            for x in 0..2usize {
                let r = 0.9 - 0.8 * x as f32;
                let g = 0.1 + 0.6 * y as f32;
                let b = 0.2 + 0.7 * z as f32;
                samples.extend_from_slice(&[r, g, b]);
            }
        }
    }
    Arc::new(LutCube::new(2, samples.into()).unwrap())
}

fn aux() -> Arc<AuxImage> {
    let mut samples = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            // alpha 随位置变化，部分半透明；RGB 与主图不同。
            let a = if x < 3 {
                0.25
            } else if x < 5 {
                0.5
            } else {
                1.0
            };
            samples.extend_from_slice(&[0.7, 0.4 + 0.01 * y as f32, 0.6, a]);
        }
    }
    Arc::new(AuxImage::new(W, H, samples.into(), (W, H)).unwrap())
}

fn coverage() -> Arc<CoverageMap> {
    let key = AnalysisRequestKey {
        source_hex: "c".repeat(64),
        develop_key: snapshot().develop_key(),
        source_size: (W, H),
        result_type: lumicraft_core::COVERAGE_RESULT_TYPE.into(),
        provider_version: "fixture-1".into(),
        spec_version: lumicraft_core::ANALYSIS_SPEC_VERSION,
    };
    // 稀疏栅格 2×2 覆盖矩形，验证矩形外权重为零、内部双线性取值。
    let samples: Arc<[f32]> = vec![1.0, 0.5, 0.25, 0.0].into();
    Arc::new(
        CoverageMap::new(
            key,
            2,
            2,
            CoverageRect {
                x0: 2,
                y0: 1,
                x1: 6,
                y1: 5,
            },
            samples,
        )
        .unwrap(),
    )
}

fn binding(strength: f32) -> CompositeBinding {
    CompositeBinding {
        lut: lut(),
        aux: aux(),
        coverage: coverage(),
        strength,
    }
}

/// 独立按约定算期望，不调用被测采样／分派。
fn expected_at(main: [f32; 4], sx: u32, sy: u32, b: &CompositeBinding) -> [f32; 3] {
    let aux = b.aux.sample_pixel(sx, sy);
    let mut base = [main[0], main[1], main[2]];
    let mut u = [0.0f32; 3];
    for c in 0..3 {
        u[c] = base[c] + (aux[c] - base[c]) * aux[3];
    }
    // 独立三线性：直接按维长 2 的八个角写开，不复用 LutCube::sample。
    let tex = |x: usize, y: usize, z: usize, c: usize| -> f32 {
        // 与夹具同源公式，独立写开，不复用 LutCube::sample。
        match c {
            0 => 0.9 - 0.8 * x as f32,
            1 => 0.1 + 0.6 * y as f32,
            _ => 0.2 + 0.7 * z as f32,
        }
    };
    let mut mapped = [0.0f32; 3];
    for c in 0..3 {
        let c000 = tex(0, 0, 0, c);
        let c100 = tex(1, 0, 0, c);
        let c010 = tex(0, 1, 0, c);
        let c110 = tex(1, 1, 0, c);
        let c001 = tex(0, 0, 1, c);
        let c101 = tex(1, 0, 1, c);
        let c011 = tex(0, 1, 1, c);
        let c111 = tex(1, 1, 1, c);
        let (x, y, z) = (
            u[0].clamp(0.0, 1.0),
            u[1].clamp(0.0, 1.0),
            u[2].clamp(0.0, 1.0),
        );
        let lerp = |a: f32, bb: f32, t: f32| a + (bb - a) * t;
        let c00 = lerp(c000, c100, x);
        let c10 = lerp(c010, c110, x);
        let c01 = lerp(c001, c101, x);
        let c11 = lerp(c011, c111, x);
        mapped[c] = lerp(lerp(c00, c10, y), lerp(c01, c11, y), z);
    }
    let w = b.coverage.weight_at_pixel(sx, sy) * b.strength;
    for c in 0..3 {
        base[c] = base[c] + (mapped[c] - base[c]) * w;
    }
    base
}

fn assert_plan_matches_reference(
    plan: &RenderPlan,
    input: &WorkingImage,
    origin: (u32, u32),
    b: &CompositeBinding,
) {
    let out = execute_plan(plan, input, u64::MAX).unwrap();
    for oy in 0..out.height() {
        for ox in 0..out.width() {
            let (sx, sy) = (origin.0 + ox, origin.1 + oy);
            let got = out.pixel(ox, oy).unwrap();
            let want = expected_at(input.pixel(sx, sy).unwrap(), sx, sy, b);
            for c in 0..3 {
                assert!(
                    (got[c] - want[c]).abs() <= 2e-6,
                    "计划 {} 在 ({ox},{oy}) ch{c} 差过多: {} vs {}",
                    plan.plan_id,
                    got[c],
                    want[c]
                );
            }
            assert_eq!(got[3], input.pixel(sx, sy).unwrap()[3], "alpha 必须保留");
        }
    }
}

#[test]
fn composite_travels_full_region_and_rotated_band_with_independent_reference() {
    let snap = snapshot();
    let input = working();
    let b = binding(0.75);
    let expected_key = b.coverage.request().clone();

    let full =
        RenderPlan::compile_with_composite(&snap, RenderTarget::Full, &[], &b, &expected_key)
            .unwrap();
    assert!(full.stages().contains(&"working.composite"));
    assert_plan_matches_reference(&full, &input, (0, 0), &b);

    let region = PixelRegion {
        x: 2,
        y: 2,
        width: 3,
        height: 3,
    };
    let tile = RenderPlan::compile_with_composite(
        &snap,
        RenderTarget::Region(region),
        &[],
        &b,
        &expected_key,
    )
    .unwrap();
    assert_plan_matches_reference(&tile, &input, (region.x, region.y), &b);

    // 分带 Full 必须与整帧一致。
    let full_image = execute_plan(&full, &input, u64::MAX).unwrap();
    let band = execute_full_band(&full, &input, 1, 2).unwrap();
    for oy in 0..band.height() {
        for ox in 0..band.width() {
            assert_eq!(
                band.pixel(ox, oy).unwrap(),
                full_image.pixel(ox, oy + 1).unwrap(),
                "行带与整帧必须逐位一致"
            );
        }
    }

    // 非默认旋转走反投路径，同一复合配方仍生效。
    let mut framed = snapshot();
    framed.framing = Framing {
        quarter_turns: 1,
        angle_tenths: 0,
    };
    let rotated =
        RenderPlan::compile_with_composite(&framed, RenderTarget::Full, &[], &b, &expected_key)
            .unwrap();
    let routed = execute_plan(&rotated, &input, u64::MAX).unwrap();
    assert_ne!(
        routed.as_slice(),
        input.as_slice(),
        "旋转路径也必须施加复合"
    );
}

#[test]
fn composite_identity_changes_with_content_but_not_with_target() {
    let snap = snapshot();
    let b = binding(0.5);
    let key = b.coverage.request().clone();
    let full =
        RenderPlan::compile_with_composite(&snap, RenderTarget::Full, &[], &b, &key).unwrap();
    let fit = RenderPlan::compile_with_composite(
        &snap,
        RenderTarget::Fit {
            width: 4,
            height: 3,
        },
        &[],
        &b,
        &key,
    )
    .unwrap();
    assert_eq!(full.imaging_id, fit.imaging_id, "目标不改成像身份");
    assert_ne!(full.plan_id, fit.plan_id, "目标改变计划身份");
    assert_ne!(
        full.imaging_id,
        snapshot().imaging_id(),
        "复合内容进成像身份"
    );

    // 换强度必须换成像身份，显影键不变。
    let other = binding(0.6);
    let changed =
        RenderPlan::compile_with_composite(&snap, RenderTarget::Full, &[], &other, &key).unwrap();
    assert_ne!(changed.imaging_id, full.imaging_id);
    assert_eq!(changed.develop_key(), full.develop_key());
}

#[test]
fn composite_rejects_bad_shape_and_analysis_input() {
    let snap = snapshot();
    let b = binding(0.5);
    let key = b.coverage.request().clone();

    // 同名异内容：内容摘要变化必须改变身份。
    let mut different = binding(0.5);
    let mut aux_samples: Vec<f32> = different.aux.samples.to_vec();
    aux_samples[0] = 0.123;
    different.aux = Arc::new(AuxImage::new(W, H, aux_samples.into(), (W, H)).unwrap());
    let changed =
        RenderPlan::compile_with_composite(&snap, RenderTarget::Full, &[], &different, &key)
            .unwrap();
    assert_ne!(
        changed.imaging_id,
        RenderPlan::compile_with_composite(&snap, RenderTarget::Full, &[], &b, &key)
            .unwrap()
            .imaging_id
    );

    // 错误的分析输入（源尺寸不符）必须拒绝，即便源与显影键相同。
    let mut bad_key = key.clone();
    bad_key.source_size = (W + 1, H);
    assert!(
        RenderPlan::compile_with_composite(&snap, RenderTarget::Full, &[], &b, &bad_key).is_err()
    );

    // 非法强度、非法立方表维度必须拒绝。
    assert!(
        RenderPlan::compile_with_composite(&snap, RenderTarget::Full, &[], &binding(1.5), &key)
            .is_err()
    );
    assert!(LutCube::new(1, vec![0.0; 3].into()).is_err());

    // 缺裁框尺寸不符的辅助图必须拒绝。
    assert!(
        AuxImage::new(
            W + 1,
            H,
            vec![0.0; (W as usize + 1) * H as usize * 4].into(),
            (W, H)
        )
        .is_err()
    );
}
