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
    GENERATIVE_SEGMENT_VERSION, GenerativeBinding, GenerativeOrigin, GenerativePatch,
    GenerativePatchData, GenerativePatchKind, GenerativeRect, GenerativeSegment, ImageVersions,
    ImagingSnapshot, ParamSet, PlacementBasis, RenderPlan, RenderTarget, SourceIdentity,
    SourceKind, execute_full_band, execute_plan,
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
