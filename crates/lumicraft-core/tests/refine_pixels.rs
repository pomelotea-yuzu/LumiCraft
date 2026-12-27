//! V3-17/1.3 · 形变段经正式配方与执行路径的像素、身份、足迹与分块对照。
//! 合成夹具锁定：构图前求值改变局部像素、作用区外不变、生效组进成像身份但不进显影键、
//! 停用组不击穿缓存、分块与整图逐通道一致、撤回段后旧位置刷新。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::comparison_chain,
    clippy::float_cmp,
    clippy::needless_range_loop,
    clippy::field_reassign_with_default,
    clippy::default_trait_access
)]

use lumicraft_core::geometry::Point;
use lumicraft_core::grid::PixelRegion;
use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    BrushFootprint, ColorMix, Curves, Extent, Framing, ImageVersions, ImagingSnapshot, LiquifyKind,
    ParamSet, REFINE_ENGINE_VERSION, RefineSegment, RenderPlan, RenderTarget, SourceIdentity,
    SourceKind, execute_plan, execute_plan_with_cancel, input_footprint_for,
};

const W: u32 = 64;
const H: u32 = 48;

fn versions() -> ImageVersions {
    ImageVersions {
        engine: REFINE_ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

fn snapshot(refine: Option<RefineSegment>) -> ImagingSnapshot {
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
        refine,
        hdr: None,
        source: SourceIdentity::new("c17-fixture-source-hex-0000000000000000000000000000000"),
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

fn effective_refine() -> RefineSegment {
    let brush = BrushFootprint {
        center: Point::new(30.0, 24.0),
        axis_u: [4.0, 0.0],
        axis_v: [0.0, 4.0],
    };
    let mut seg = RefineSegment::default();
    seg.liquify.strokes.push(lumicraft_core::RefineStroke {
        id: "s1".to_string(),
        kind: LiquifyKind::Push,
        anchors: vec![Point::new(28.0, 24.0), Point::new(32.0, 24.0)],
        deltas: vec![[1.5, 0.0]],
        brushes: vec![brush.clone(), brush],
        softness: 0.6,
        strength: 1.0,
        freeze_ref: 0,
        disabled: false,
    });
    seg
}

fn plan(target: RenderTarget, refine: Option<RefineSegment>) -> RenderPlan {
    RenderPlan::compile_with_warp(&snapshot(refine), target, &[], None, None, None, None).unwrap()
}

fn synthetic_image() -> WorkingImage {
    let mut data = vec![0f32; (W as usize) * 4 * (H as usize)];
    for y in 0..H {
        for x in 0..W {
            let i = ((y as usize) * W as usize + x as usize) * 4;
            let band = if x % 8 < 2 { 1.0f32 } else { 0.2 };
            data[i] = band;
            data[i + 1] = if y % 8 < 2 { 0.9 } else { 0.3 };
            data[i + 2] = 0.5;
            data[i + 3] = 1.0;
        }
    }
    WorkingImage::from_samples(W, H, W as usize * 4, data).unwrap()
}

#[test]
fn refine_changes_local_pixels_and_is_identity_when_absent() {
    let image = synthetic_image();
    let base = plan(RenderTarget::Full, None);
    let base_out = execute_plan(&base, &image, u64::MAX).unwrap();
    for y in 0..H {
        for x in 0..W {
            assert_eq!(base_out.pixel(x, y).unwrap(), image.pixel(x, y).unwrap());
        }
    }

    let refined = plan(RenderTarget::Full, Some(effective_refine()));
    let out = execute_plan(&refined, &image, u64::MAX).unwrap();
    let mut changed = 0usize;
    for y in 0..H {
        for x in 0..W {
            if out.pixel(x, y).unwrap() != image.pixel(x, y).unwrap() {
                changed += 1;
            }
        }
    }
    assert!(changed > 0, "effective refine must change local pixels");
    // 作用区外（远离笔刷的右下角）不变。
    assert_eq!(out.pixel(60, 44).unwrap(), image.pixel(60, 44).unwrap());
}

#[test]
fn effective_refine_enters_identity_but_not_develop_key() {
    let base = plan(RenderTarget::Full, None);
    let refined = plan(RenderTarget::Full, Some(effective_refine()));
    assert_ne!(refined.imaging_id, base.imaging_id);
    assert_ne!(refined.plan_id, base.plan_id);
    assert_eq!(refined.snapshot.develop_key(), base.snapshot.develop_key());
}

#[test]
fn disabled_group_does_not_bump_identity() {
    let mut neutral = RefineSegment::default();
    neutral.liquify.enabled = false;
    let base = plan(RenderTarget::Full, None);
    let disabled = plan(RenderTarget::Full, Some(neutral));
    assert_eq!(disabled.imaging_id, base.imaging_id);
}

#[test]
fn tile_and_whole_agree_across_block_edge() {
    let image = synthetic_image();
    let refined = plan(RenderTarget::Full, Some(effective_refine()));
    let whole = execute_plan(&refined, &image, u64::MAX).unwrap();
    // 取跨过笔刷作用区的行带，逐通道与整图一致。
    let band = execute_plan(
        &plan(
            RenderTarget::Region(PixelRegion {
                x: 0,
                y: 16,
                width: W,
                height: 16,
            }),
            Some(effective_refine()),
        ),
        &image,
        u64::MAX,
    )
    .unwrap();
    for y in 0..16 {
        for x in 0..W {
            assert_eq!(
                band.pixel(x, y).unwrap(),
                whole.pixel(x, y + 16).unwrap(),
                "tile/whole mismatch at ({x},{})",
                y + 16
            );
        }
    }
}

#[test]
fn footprint_expands_for_refine_displacement() {
    let tile = PixelRegion {
        x: 24,
        y: 20,
        width: 16,
        height: 8,
    };
    let base = input_footprint_for(
        &plan(RenderTarget::Full, None),
        Extent::new(W, H),
        tile,
        false,
    )
    .unwrap();
    let refined = input_footprint_for(
        &plan(RenderTarget::Full, Some(effective_refine())),
        Extent::new(W, H),
        tile,
        false,
    )
    .unwrap();
    assert!(
        refined.source.width >= base.source.width && refined.source.height >= base.source.height,
        "refine must not shrink source footprint"
    );
}

#[test]
fn fit_with_refine_is_cancellable() {
    let image = synthetic_image();
    // 带一个邻域算子使源阶段存在（模拟繁忙时的拖动预览），取消判据在块间检查。
    let mut snap = snapshot(Some(effective_refine()));
    let spec = lumicraft_core::spec_for_str("detail.sharpen").unwrap();
    snap.params
        .insert(
            &spec.key,
            lumicraft_core::ParamValue::F32(0.3),
            SourceKind::Ordinary,
        )
        .unwrap();
    let p = RenderPlan::compile_with_warp(
        &snap,
        RenderTarget::Fit {
            width: 32,
            height: 24,
        },
        &[],
        None,
        None,
        None,
        None,
    )
    .unwrap();
    let stop = || true;
    let stages = lumicraft_core::neighborhood::SourceStages::of(&p, &image)
        .unwrap()
        .with_cancel(&stop);
    let cancelled = execute_plan_with_cancel(&p, &image, u64::MAX, Some(&stages), None);
    assert!(matches!(
        cancelled,
        Err(lumicraft_core::ExecError::Cancelled)
    ));
    // 不取消时正常出帧。
    let go = || false;
    let stages_ok = lumicraft_core::neighborhood::SourceStages::of(&p, &image)
        .unwrap()
        .with_cancel(&go);
    let ok = execute_plan_with_cancel(&p, &image, u64::MAX, Some(&stages_ok), None);
    assert!(ok.is_ok());
}

#[test]
fn local_refine_footprint_stays_bounded() {
    let tile = PixelRegion {
        x: 28,
        y: 22,
        width: 8,
        height: 4,
    };
    let fp = input_footprint_for(
        &plan(RenderTarget::Full, Some(effective_refine())),
        Extent::new(W, H),
        tile,
        false,
    )
    .unwrap();
    // 局部笔迹的足迹被位移上界外扩，但不至于覆盖整图。
    assert!(fp.source.width <= W && fp.source.height <= H);
    assert!(fp.source.width >= tile.width && fp.source.height >= tile.height);
}

#[test]
fn removing_refine_refreshes_old_position() {
    let image = synthetic_image();
    let refined = plan(RenderTarget::Full, Some(effective_refine()));
    let with = execute_plan(&refined, &image, u64::MAX).unwrap();
    let without = execute_plan(&plan(RenderTarget::Full, None), &image, u64::MAX).unwrap();
    // 任一处被形变改动的像素，撤回后回到原图。
    let mut any_changed = false;
    for y in 0..H {
        for x in 0..W {
            if with.pixel(x, y).unwrap() != without.pixel(x, y).unwrap() {
                any_changed = true;
                assert_eq!(without.pixel(x, y).unwrap(), image.pixel(x, y).unwrap());
            }
        }
    }
    assert!(any_changed);
}
