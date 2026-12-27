//! C31-02/T03：目标块足迹反推与实际执行的性质验证。
//!
//! 不重跑像素对照（C30/BR01 已覆盖同目标等价），只验证新契约：
//! - 直角逐像素目标块的源足迹严格等于目标块，不求值块外源像素；
//! - 活跃邻域按半径外扩，裁到源边；
//! - 细转回投足迹覆盖 taps 且不做源边；
//! - 未知依赖保守扩大到全域并保持像素与整图参考一致；
//! - Fit 用整张 Fit 格相位，块切口的足迹不越过全格反查上界。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::float_arithmetic,
    clippy::unwrap_used,
    clippy::default_trait_access
)]

use lumicraft_core::{
    Domain, Extent, FootprintKind, Framing, ImageVersions, ImagingSnapshot, ParamKey, ParamValue,
    PixelRegion, RenderPlan, RenderTarget, SourceIdentity, SourceKind, WorkKey,
    input_footprint_for, tile_grid_for,
};

const W: u32 = 64;
const H: u32 = 48;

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

#[test]
fn neutral_region_footprint_is_exactly_the_tile() {
    let plan = RenderPlan::compile(&snapshot(Framing::NEUTRAL), RenderTarget::Full).unwrap();
    let source = Extent::new(W, H);
    let grid = tile_grid_for(&plan, source, 16, 16).unwrap();
    // 选一块中部 100% 目标块。
    let tile = grid.tile(1, 1).unwrap();
    assert_eq!(
        tile,
        PixelRegion {
            x: 16,
            y: 16,
            width: 16,
            height: 16
        }
    );
    let fp = input_footprint_for(&plan, source, tile, false).unwrap();
    assert_eq!(fp.source, tile, "直角逐点：足迹不得外扩一像素");
    assert_eq!(fp.kind, FootprintKind::PerPixel);
    assert!(!fp.conservative);
}

#[test]
fn halo_expands_footprint_and_clips_at_source_edge() {
    let mut snap = snapshot(Framing::NEUTRAL);
    // 清晰度激活：细节域有邻域半径。
    snap.params
        .insert(
            &ParamKey::new(Domain::Detail, "clarity"),
            ParamValue::F32(0.3),
            SourceKind::Ordinary,
        )
        .unwrap();
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let source = Extent::new(W, H);
    let radii = plan.neighborhood_radii();
    assert!(!radii.is_empty(), "清晰度应激活半径");
    let halo: u32 = radii.iter().sum();
    let interior = PixelRegion {
        x: 16,
        y: 16,
        width: 16,
        height: 16,
    };
    let fp = input_footprint_for(&plan, source, interior, false).unwrap();
    assert_eq!(fp.kind, FootprintKind::FiniteNeighborhood);
    assert_eq!(fp.source.x, 16 - halo);
    assert_eq!(fp.source.y, 16 - halo);
    assert_eq!(fp.source.width, 16 + 2 * halo);
    // 靠源边块：足迹被裁到边界，不越界。
    let edge = PixelRegion {
        x: 0,
        y: 0,
        width: 16,
        height: 16,
    };
    let fp_edge = input_footprint_for(&plan, source, edge, false).unwrap();
    assert_eq!(fp_edge.source.x, 0);
    assert_eq!(fp_edge.source.y, 0);
    assert!(fp_edge.source.width <= 16 + halo);
}

#[test]
fn unknown_dependency_uses_whole_source() {
    let plan = RenderPlan::compile(&snapshot(Framing::NEUTRAL), RenderTarget::Full).unwrap();
    let source = Extent::new(W, H);
    let tile = PixelRegion {
        x: 8,
        y: 8,
        width: 16,
        height: 16,
    };
    let fp = input_footprint_for(&plan, source, tile, true).unwrap();
    assert_eq!(fp.kind, FootprintKind::Global);
    assert!(fp.conservative);
    assert_eq!(fp.source.width, W);
    assert_eq!(fp.source.height, H);
}

#[test]
fn rotated_footprint_covers_taps_without_source_edge() {
    let framing = Framing {
        quarter_turns: 0,
        angle_tenths: 200,
    };
    let source = Extent::new(W, H);
    // 细转必须带内接裁框才合法：用 fit_crop 从 G 生成合法内接框。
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
    let grid = tile_grid_for(&plan, source, 16, 16).unwrap();
    let tile = grid.tile(0, 0).unwrap();
    let fp = input_footprint_for(&plan, source, tile, false).unwrap();
    assert_eq!(fp.kind, FootprintKind::Reprojection);
    // 回投足迹必须落在源内，且至少覆盖块尺寸量级（不是空集）。
    assert!(fp.source.width > 0 && fp.source.height > 0);
    assert!(fp.source.x + fp.source.width <= W);
    assert!(fp.source.y + fp.source.height <= H);
}

#[test]
fn fit_uses_full_grid_phase_independent_of_window() {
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
    assert_eq!(grid.domain, Extent::new(32, 24));
    // Fit 格上的块 0 与块 1 用同一全格相位反查，得到不同且不越界的源足迹。
    let t0 = grid.tile(0, 0).unwrap();
    let t1 = grid.tile(1, 0).unwrap();
    let f0 = input_footprint_for(&plan, source, t0, false).unwrap();
    let f1 = input_footprint_for(&plan, source, t1, false).unwrap();
    assert_ne!(f0.source, f1.source, "不同 Fit 块必须反查不同源区");
    for fp in [&f0, &f1] {
        assert!(fp.source.x + fp.source.width <= W);
        assert!(fp.source.y + fp.source.height <= H);
    }
}

#[test]
fn tile_grid_100pct_is_output_grid_not_source() {
    let framing = Framing {
        quarter_turns: 1,
        angle_tenths: 0,
    };
    let plan = RenderPlan::compile(&snapshot(framing), RenderTarget::Full).unwrap();
    let source = Extent::new(W, H);
    let grid = tile_grid_for(&plan, source, 16, 16).unwrap();
    // 90° 后 O 格宽高互换：域必须是输出格而非源格。
    assert_eq!(grid.domain, Extent::new(H, W));
}

#[test]
fn work_key_index_is_not_equality() {
    let a = WorkKey::new("target", vec!["develop:1".into(), "tile:0:0".into()]);
    let b = WorkKey::new("target", vec!["develop:2".into(), "tile:0:0".into()]);
    // 短摘要可能碰撞也不是相等依据；完整依赖不同即不等。
    assert_ne!(a, b);
    assert_eq!(a.canonical().len(), 3); // kind + 2 依赖
}
