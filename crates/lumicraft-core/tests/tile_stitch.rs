//! C31-02/T06：目标块拼接必须与整图执行逐位一致。
//!
//! 只有能逐位相等的路径才允许走块复用；细转 / 非逐像素足迹若拼接不等，
//! 必须走整图保守路径，不能用块缓存冒充。这里用整图执行作独立参考，
//! 逐块执行只作为被测拼接路径，不调用它生成参考。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    clippy::unwrap_used,
    clippy::default_trait_access
)]

use lumicraft_core::{
    Domain, Extent, Framing, ImageVersions, ImagingSnapshot, ParamKey, ParamValue, RenderPlan,
    RenderTarget, SourceIdentity, SourceKind, WorkKey, WorkingImage, execute_plan,
    input_footprint_for, tile_grid_for, tile_signature,
};

const W: u32 = 70;
const H: u32 = 54;

fn snapshot(framing: Framing) -> ImagingSnapshot {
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
        framing,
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
            img.set_pixel(
                x,
                y,
                [
                    ((x * 7 + y * 3) % 256) as f32 / 255.0,
                    ((x * 2 + y * 11) % 256) as f32 / 255.0,
                    ((x * 13 + y * 5) % 256) as f32 / 255.0,
                    if (x + y) % 17 == 0 { 0.5 } else { 1.0 },
                ],
            );
        }
    }
    img
}

/// 逐块执行 `Region` 后拼回整图；块用 `TileGrid` 固定锚点覆盖整幅。
fn stitched(plan: &RenderPlan, input: &WorkingImage, tile: (u32, u32)) -> WorkingImage {
    let source = Extent::new(input.width(), input.height());
    let grid = tile_grid_for(plan, source, tile.0, tile.1).unwrap();
    let mut out = WorkingImage::zeros(grid.domain.width, grid.domain.height).unwrap();
    for row in 0..grid.rows() {
        for col in 0..grid.columns() {
            let block = grid.tile(col, row).unwrap();
            let region_plan = RenderPlan::for_target(
                plan.recipe().clone(),
                &plan.snapshot,
                RenderTarget::Region(block),
            )
            .unwrap();
            let piece = execute_plan(&region_plan, input, u64::MAX).unwrap();
            for y in 0..piece.height() {
                for x in 0..piece.width() {
                    let px = piece.pixel(x, y).unwrap();
                    assert!(out.set_pixel(block.x + x, block.y + y, px));
                }
            }
        }
    }
    out
}

fn assert_pixels_eq(a: &WorkingImage, b: &WorkingImage) {
    assert_eq!((a.width(), a.height()), (b.width(), b.height()));
    for y in 0..a.height() {
        for x in 0..a.width() {
            assert_eq!(
                a.pixel(x, y).unwrap(),
                b.pixel(x, y).unwrap(),
                "像素 ({x},{y}) 不一致"
            );
        }
    }
}

#[test]
fn neutral_full_stitches_bit_identical_to_whole() {
    let snap = snapshot(Framing::NEUTRAL);
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let input = working();
    let whole = execute_plan(&plan, &input, u64::MAX).unwrap();
    // 两种合法块尺寸都要逐位相等（C31-02）。
    stitched_eq(&plan, &input, &whole, (16, 16));
    stitched_eq(&plan, &input, &whole, (13, 11));
}

#[test]
fn neutral_with_point_ops_stitches_bit_identical() {
    let mut snap = snapshot(Framing::NEUTRAL);
    // 逐像素点算子（对比度）激活，仍属逐像素足迹。
    snap.params
        .insert(
            &ParamKey::new(Domain::Tone, "contrast"),
            ParamValue::F32(0.2),
            SourceKind::Ordinary,
        )
        .unwrap();
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let input = working();
    let whole = execute_plan(&plan, &input, u64::MAX).unwrap();
    stitched_eq(&plan, &input, &whole, (16, 16));
}

#[test]
fn local_region_stitches_bit_identical() {
    let mut snap = snapshot(Framing::NEUTRAL);
    // 局部增益按源像素中心计算，块拼接不得移动权重场。
    snap.local_regions = vec![lumicraft_core::LocalRegion::linear(
        1u32,
        lumicraft_core::GradientEnd { x: 4.0, y: 4.0 },
        lumicraft_core::GradientEnd { x: 60.0, y: 50.0 },
        0.4,
    )];
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let input = working();
    let whole = execute_plan(&plan, &input, u64::MAX).unwrap();
    stitched_eq(&plan, &input, &whole, (16, 16));
}

fn stitched_eq(plan: &RenderPlan, input: &WorkingImage, whole: &WorkingImage, tile: (u32, u32)) {
    let pieces = stitched(plan, input, tile);
    assert_pixels_eq(whole, &pieces);
}

#[test]
fn tile_key_changes_with_grid_phase_and_position() {
    let plan = RenderPlan::compile(
        &snapshot(Framing::NEUTRAL),
        RenderTarget::Fit {
            width: 32,
            height: 24,
        },
    )
    .unwrap();
    let source = Extent::new(W, H);
    let grid = tile_grid_for(&plan, source, 16, 16).unwrap();
    let a = grid.tile(0, 0).unwrap();
    let b = grid.tile(1, 0).unwrap();
    let grid_desc =
        lumicraft_core::SamplingGrid::of(&plan.target, plan.output_extent(source).unwrap());
    let sa = tile_signature(&grid_desc, a, plan.framing());
    let sb = tile_signature(&grid_desc, b, plan.framing());
    assert_ne!(sa, sb, "不同块位置的签名必须不同");
    let fp = input_footprint_for(&plan, source, a, false).unwrap();
    let key = WorkKey::new(
        "target",
        vec![plan.plan_id.clone(), sa, format!("{:?}", fp.source)],
    );
    assert_ne!(key.index(), "");
}

#[test]
fn rotated_stitch_characterization() {
    // 纯粹的表征测试：确认细转逐块拼接与整图是否一致。
    // 若不一致，正式块复用必须排除细转路径（保守走整图）。
    let framing = Framing {
        quarter_turns: 0,
        angle_tenths: 120,
    };
    let source = Extent::new(W, H);
    let viewer = lumicraft_core::FrameGeometry::grid_of(source, framing).unwrap();
    let g = viewer.grid();
    let crop = lumicraft_core::fit_crop(
        &viewer,
        lumicraft_core::CropRect::full(g.width, g.height),
        None,
    )
    .unwrap();
    let mut snap = snapshot(framing);
    snap.crop = Some(crop);
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let input = working();
    let whole = execute_plan(&plan, &input, u64::MAX).unwrap();

    let grid = tile_grid_for(&plan, source, 16, 16).unwrap();
    let mut out = WorkingImage::zeros(grid.domain.width, grid.domain.height).unwrap();
    for row in 0..grid.rows() {
        for col in 0..grid.columns() {
            let block = grid.tile(col, row).unwrap();
            let region_plan = RenderPlan::for_target(
                plan.recipe().clone(),
                &plan.snapshot,
                RenderTarget::Region(block),
            )
            .unwrap();
            let piece = execute_plan(&region_plan, &input, u64::MAX).unwrap();
            for y in 0..piece.height() {
                for x in 0..piece.width() {
                    let px = piece.pixel(x, y).unwrap();
                    out.set_pixel(block.x + x, block.y + y, px);
                }
            }
        }
    }
    // 细转逐块反投各自按 footprint 取 taps，拼接仍须逐位相等；
    // 这是允许细转目标走块复用的前提（若出现差异则必须排除细转）。
    assert_pixels_eq(&whole, &out);
}
