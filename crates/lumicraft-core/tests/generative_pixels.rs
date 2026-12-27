//! V3-25/2.1 · 生成补片在共享配方中的 O 网格融合、目标取样与分带一致性。
#![allow(
    clippy::unwrap_used,
    clippy::field_reassign_with_default,
    clippy::float_cmp,
    clippy::default_trait_access,
    clippy::identity_op,
    clippy::erasing_op,
    clippy::chunks_exact_to_as_chunks
)]

use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    GENERATIVE_ENGINE_VERSION, GENERATIVE_OBJECT_INTERPRETATION, GENERATIVE_OPERATOR_VERSION,
    GENERATIVE_SEGMENT_VERSION, GenerativeBinding, GenerativeExpansion, GenerativeOrigin,
    GenerativePatch, GenerativePatchData, GenerativePatchKind, GenerativeRect, GenerativeSegment,
    ImageVersions, ImagingSnapshot, ParamSet, PlacementBasis, RenderPlan, RenderTarget,
    SourceIdentity, SourceKind, execute_full_band, execute_plan,
};

const W: u32 = 16;
const H: u32 = 8;

fn versions() -> ImageVersions {
    ImageVersions {
        engine: GENERATIVE_ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

fn segment() -> GenerativeSegment {
    GenerativeSegment {
        version: GENERATIVE_SEGMENT_VERSION,
        patches: vec![GenerativePatch {
            id: "g1".to_string(),
            kind: GenerativePatchKind::Replace,
            enabled: true,
            object_id: "gen-object-1".to_string(),
            content_id: "content-1".to_string(),
            interpretation: GENERATIVE_OBJECT_INTERPRETATION,
            rect: GenerativeRect {
                x: 4,
                y: 2,
                width: 6,
                height: 4,
            },
            blend_radius: 2,
            edge_feather: 0,
            basis: PlacementBasis {
                source_hex: "fixture".to_string(),
                o_width: W,
                o_height: H,
                mapping_key: "mapping".to_string(),
                layer_key: "layers".to_string(),
            },
            origin: GenerativeOrigin {
                provider: "openai".to_string(),
                model: "gpt-image-2.5-sunburst".to_string(),
                request_id: "req-1".to_string(),
            },
        }],
        expansion: None,
    }
}

fn snapshot() -> ImagingSnapshot {
    ImagingSnapshot {
        creative_style: None,
        photo_blur: None,
        layer_composition: None,
        generative: Some(segment()),
        frame_extras: None,
        light_color: None,
        manual_masks: None,
        sampled_repairs: None,
        portrait: None,
        refine: None,
        hdr: None,
        source: SourceIdentity::new("v325-fixture-source"),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Default::default(),
        curves: Default::default(),
        color_mix: Default::default(),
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

fn input_frame() -> WorkingImage {
    let mut data = vec![0.0_f32; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            data[i] = 0.2;
            data[i + 1] = 0.4;
            data[i + 2] = 0.6;
            data[i + 3] = 1.0;
        }
    }
    WorkingImage::from_samples(W, H, W as usize * 4, data).unwrap()
}

fn red_binding() -> GenerativeBinding {
    let patch = segment().patches[0].clone();
    let mut samples = Vec::new();
    for y in 0..patch.rect.height {
        for x in 0..patch.rect.width {
            let coverage =
                if x >= 1 && x < patch.rect.width - 1 && y >= 1 && y < patch.rect.height - 1 {
                    1.0
                } else if x == 0 || y == 0 {
                    0.25
                } else {
                    0.0
                };
            samples.extend_from_slice(&[1.0, 0.0, 0.0, coverage]);
        }
    }
    GenerativeBinding {
        segment: segment(),
        patches: vec![Some(GenerativePatchData {
            width: patch.rect.width,
            height: patch.rect.height,
            samples: samples.into(),
        })],
        expansion: None,
        placement_valid: vec![true],
        expansion_placement_valid: true,
    }
}

#[test]
fn generative_patch_runs_in_plan_and_keeps_identity_and_bands_consistent() {
    let binding = red_binding();
    let full_plan = RenderPlan::compile(&snapshot(), RenderTarget::Full)
        .unwrap()
        .with_generative(Some(binding.clone()));
    assert!(full_plan.has_generative());
    assert!(full_plan.plan_id.contains("fixture") || !full_plan.plan_id.is_empty());
    let full = execute_plan(&full_plan, &input_frame(), u64::MAX).unwrap();

    // 覆盖 1 的区域改为纯红；覆盖 0 的区域保持输入；软边介于两者之间。
    let covered = ((4 * W + 6) * 4) as usize;
    assert_eq!(
        &full.as_slice()[covered..covered + 4],
        &[1.0, 0.0, 0.0, 1.0]
    );
    let untouched = ((0 * W + 0) * 4) as usize;
    assert_eq!(
        &full.as_slice()[untouched..untouched + 4],
        &[0.2, 0.4, 0.6, 1.0]
    );
    let soft = ((2 * W + 4) * 4) as usize;
    let r = full.as_slice()[soft];
    assert!(r > 0.2 && r < 1.0, "软边应部分融合：{r}");

    // Fit 目标从已融合的 O 帧按同一来源取样。
    let fit_plan = RenderPlan::compile(
        &snapshot(),
        RenderTarget::Fit {
            width: 8,
            height: 4,
        },
    )
    .unwrap()
    .with_generative(Some(binding.clone()));
    let fit = execute_plan(&fit_plan, &input_frame(), u64::MAX).unwrap();
    assert_eq!((fit.width(), fit.height()), (8, 4));
    let max_red = fit
        .as_slice()
        .chunks_exact(4)
        .map(|pixel| pixel[0])
        .fold(0.0_f32, f32::max);
    // Fit 缩小时会与保留区一起面积采样，补片红色使最大值明显高于原图 0.2。
    assert!(max_red > 0.5, "Fit 应包含补片融合：{max_red}");
    let min_red = fit
        .as_slice()
        .chunks_exact(4)
        .map(|pixel| pixel[0])
        .fold(1.0_f32, f32::min);
    assert!(min_red < 0.3, "Fit 应保留未覆盖区域：{min_red}");

    // 分带与整幅同源：两带拼接与整幅逐值一致。
    let band_a = execute_full_band(&full_plan, &input_frame(), 0, 4).unwrap();
    let band_b = execute_full_band(&full_plan, &input_frame(), 4, 4).unwrap();
    let mut joined = band_a.as_slice().to_vec();
    joined.extend_from_slice(band_b.as_slice());
    assert_eq!(joined, full.as_slice());
    assert_eq!(band_a.width(), W);
    assert_eq!(band_a.height(), 4);
}

#[test]
fn missing_binding_fails_closed_instead_of_skipping_patch() {
    let plan = RenderPlan::compile(&snapshot(), RenderTarget::Full).unwrap();
    assert!(plan.has_generative());
    let error = execute_plan(&plan, &input_frame(), u64::MAX).unwrap_err();
    assert!(
        error.to_string().contains("generative.missing_binding"),
        "unexpected error: {error}"
    );
}

#[test]
fn disabled_patch_needs_no_pixel_binding() {
    let mut snap = snapshot();
    snap.generative.as_mut().unwrap().patches[0].enabled = false;
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    assert!(!plan.has_generative());
    let out = execute_plan(&plan, &input_frame(), u64::MAX).unwrap();
    assert_eq!(out.as_slice(), input_frame().as_slice());
    let _ = GENERATIVE_OPERATOR_VERSION;
}

#[test]
fn expansion_blends_after_patches_keeps_offset_and_matches_bands_and_fit() {
    let patch_binding = red_binding();
    let mut segment = segment();
    segment.expansion = Some(GenerativeExpansion {
        enabled: true,
        object_id: "gen-exp-1".to_string(),
        content_id: "content-exp-1".to_string(),
        interpretation: GENERATIVE_OBJECT_INTERPRETATION,
        left: 3,
        top: 2,
        right: 1,
        bottom: 1,
        inner_seam: 2,
        basis: segment.patches[0].basis.clone(),
        origin: segment.patches[0].origin.clone(),
    });
    segment.validate().unwrap();
    let (final_w, final_h) = (W + 4, H + 3);
    let mut samples = Vec::with_capacity((final_w * final_h * 4) as usize);
    for fy in 0..final_h {
        for fx in 0..final_w {
            let inside = (3..3 + W).contains(&fx) && (2..2 + H).contains(&fy);
            samples.extend_from_slice(&[0.1, 0.8, 0.2, if inside { 0.5 } else { 1.0 }]);
        }
    }
    let binding = GenerativeBinding {
        segment: segment.clone(),
        patches: patch_binding.patches,
        expansion: Some(GenerativePatchData {
            width: final_w,
            height: final_h,
            samples: samples.into(),
        }),
        placement_valid: vec![true],
        expansion_placement_valid: true,
    };
    let mut snap = snapshot();
    snap.generative = Some(segment);
    let plan = RenderPlan::compile(&snap, RenderTarget::Full)
        .unwrap()
        .with_generative(Some(binding.clone()));
    assert_eq!(
        plan.output_extent(lumicraft_core::Extent::new(W, H))
            .unwrap()
            .width,
        final_w
    );
    let full = execute_plan(&plan, &input_frame(), u64::MAX).unwrap();
    assert_eq!((full.width(), full.height()), (final_w, final_h));

    // 新增区域为扩展对象颜色与覆盖 alpha。
    let new_pixel = full.as_slice()[0..4].to_vec();
    assert!((new_pixel[0] - 0.1).abs() < 1e-5);
    assert!((new_pixel[1] - 0.8).abs() < 1e-5);
    assert_eq!(new_pixel[3], 1.0);
    // 原画幅内先补片再按扩展覆盖混合：O(6,4) 位于最终帧 (9,6)，是补片红叠加扩展覆盖 0.5。
    let o = ((6 * final_w + 9) * 4) as usize;
    let merged = &full.as_slice()[o..o + 4];
    assert!(
        (merged[0] - 0.55).abs() < 1e-5,
        "补片红与扩展绿混合: {merged:?}"
    );
    assert!((merged[1] - 0.4).abs() < 1e-5);
    assert_eq!(merged[3], 1.0, "扩展保留原画幅 alpha");

    // 分带与整幅逐值一致，含跨原/新画幅边界。
    let first = execute_full_band(&plan, &input_frame(), 0, 5).unwrap();
    let second = execute_full_band(&plan, &input_frame(), 5, final_h - 5).unwrap();
    let mut joined = first.as_slice().to_vec();
    joined.extend_from_slice(second.as_slice());
    assert_eq!(joined, full.as_slice());
    assert_eq!(first.width(), final_w);

    // Fit 基于最终画幅取样。
    let fit_plan = RenderPlan::compile(
        &snap,
        RenderTarget::Fit {
            width: 10,
            height: 6,
        },
    )
    .unwrap()
    .with_generative(Some(binding));
    let fit = execute_plan(&fit_plan, &input_frame(), u64::MAX).unwrap();
    let expected = lumicraft_core::target_extent((final_w, final_h), &fit_plan.target);
    assert_eq!((fit.width(), fit.height()), expected);
}
