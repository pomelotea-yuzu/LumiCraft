//! C16 · 形变经正式配方与执行路径的像素、身份与足迹对照。
//!
//! 这些是合成夹具：锁定「形变改变局部像素、作用区外不变、进成像/计划身份但不进显影键、
//! 分块与整图逐通道一致、足迹随逆位移外扩」。它们不代替真实人物质量验收（C16-01/02）。
#![allow(
    clippy::unwrap_used,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::comparison_chain,
    clippy::float_cmp,
    clippy::needless_range_loop
)]

use lumicraft_core::geometry::Point;
use lumicraft_core::grid::PixelRegion;
use lumicraft_core::work::WorkingImage;
use lumicraft_core::{
    ColorMix, Curves, Extent, Framing, ImageVersions, ImagingSnapshot, LocalRegion, ParamSet,
    RenderPlan, RenderTarget, SourceIdentity, SourceKind, WARP_ENGINE_VERSION, WarpAnchor,
    WarpBinding, WarpFeature, WarpObject, WarpRef, execute_plan, input_footprint_for,
};

const W: u32 = 64;
const H: u32 = 48;

fn versions() -> ImageVersions {
    ImageVersions {
        engine: WARP_ENGINE_VERSION.to_string(),
        source_interpretation: "1".to_string(),
        raw_mapping: None,
        codec_policy: "2".to_string(),
    }
}

/// 一个含人物区（供形变绑定上游核对）的快照。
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
        source: SourceIdentity::new("c16-fixture-source-hex-00000000000000000000000000000000"),
        source_kind: SourceKind::Ordinary,
        params: ParamSet::default(),
        crop: None,
        local_regions: vec![LocalRegion {
            id: 1,
            enabled: true,
            geometry: lumicraft_core::RegionGeometry::Person {
                object_id: "person-c16".to_string(),
                strokes: Vec::new(),
            },
            params: ParamSet::default(),
        }],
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

fn person() -> lumicraft_core::PersonMaskBinding {
    use lumicraft_core::{
        ANALYSIS_SPEC_VERSION, AnalysisRequestKey, CoverageMap, CoverageRect,
        PERSON_COVERAGE_RESULT_TYPE, PERSON_MAPPING_VERSION, PERSON_MASK_SCHEMA_VERSION,
        PersonMaskRef,
    };
    let size = (W, H);
    let rect = CoverageRect {
        x0: 0,
        y0: 0,
        x1: W,
        y1: H,
    };
    let key = AnalysisRequestKey {
        source_hex: snapshot().source.as_hex().to_string(),
        develop_key: snapshot().develop_key(),
        source_size: size,
        result_type: PERSON_COVERAGE_RESULT_TYPE.to_string(),
        provider_version: "c16-fixture".to_string(),
        spec_version: ANALYSIS_SPEC_VERSION,
    };
    let coverage = CoverageMap::new(key, 1, 1, rect, vec![1.0].into()).unwrap();
    let reference = PersonMaskRef {
        object_id: "person-c16".to_string(),
        schema: PERSON_MASK_SCHEMA_VERSION,
        source_hex: snapshot().source.as_hex().to_string(),
        develop_key: snapshot().develop_key(),
        source_size: size,
        rect,
        width: 1,
        height: 1,
        content_id: coverage.content_id().to_string(),
        mapping_version: PERSON_MAPPING_VERSION,
        provider_version: "c16-fixture".to_string(),
        os_version: "fixture".to_string(),
    };
    lumicraft_core::PersonMaskBinding::new(reference, coverage).unwrap()
}

fn waist_binding(control: f64) -> WarpBinding {
    let snap = snapshot();
    let mut object = WarpObject::neutral();
    object.anchors.push(WarpAnchor {
        feature: WarpFeature::WaistWidth,
        center: Point::new(32.0, 24.0),
        axis: [1.0, 0.0],
        inner: 8.0,
        outer: 16.0,
        weight: 1.0,
    });
    object.controls[WarpFeature::WaistWidth.index()] = control;
    let reference = WarpRef {
        object_id: "warp-c16".to_string(),
        interpretation: object.interpretation,
        person_object_id: "person-c16".to_string(),
        source_hex: snap.source.as_hex().to_string(),
        develop_key: snap.develop_key(),
    };
    WarpBinding::new(object, reference)
}

fn neutral_binding() -> WarpBinding {
    let snap = snapshot();
    let object = WarpObject::neutral();
    let reference = WarpRef {
        object_id: "warp-c16".to_string(),
        interpretation: object.interpretation,
        person_object_id: "person-c16".to_string(),
        source_hex: snap.source.as_hex().to_string(),
        develop_key: snap.develop_key(),
    };
    WarpBinding::new(object, reference)
}

/// 合成图：左半红、右半蓝、中间一条竖直亮线，便于看像素位移。
fn synthetic_image() -> WorkingImage {
    let mut data = vec![0f32; (W as usize) * (H as usize) * 4];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let i = (y * W as usize + x) * 4;
            let (r, g, b) = if x == W as usize / 2 {
                (1.0, 1.0, 1.0)
            } else if x < W as usize / 2 {
                (0.8, 0.1, 0.1)
            } else {
                (0.1, 0.1, 0.8)
            };
            data[i] = r;
            data[i + 1] = g;
            data[i + 2] = b;
            data[i + 3] = 1.0;
        }
    }
    WorkingImage::from_samples(W, H, W as usize * 4, data).unwrap()
}

fn plan(target: RenderTarget, binding: Option<&WarpBinding>) -> RenderPlan {
    let snap = snapshot();
    RenderPlan::compile_with_warp(&snap, target, &[], Some(&person()), None, None, binding).unwrap()
}

#[test]
fn warp_changes_local_pixels_and_is_identity_on_neutral() {
    let image = synthetic_image();
    let neutral = plan(RenderTarget::Full, Some(&neutral_binding()));
    let neutral_out = execute_plan(&neutral, &image, u64::MAX).unwrap();
    // 中性形变逐通道等于原图
    for y in 0..H {
        for x in 0..W {
            assert_eq!(
                neutral_out.pixel(x, y).unwrap(),
                image.pixel(x, y).unwrap(),
                "neutral warp must be pixel identity at ({x},{y})"
            );
        }
    }

    let warped = plan(RenderTarget::Full, Some(&waist_binding(60.0)));
    let warped_out = execute_plan(&warped, &image, u64::MAX).unwrap();
    // 作用区内必须有像素变化（亮线与红/蓝边界被搬动）
    let mut changed = 0usize;
    for y in 0..H {
        for x in 0..W {
            if warped_out.pixel(x, y).unwrap() != image.pixel(x, y).unwrap() {
                changed += 1;
            }
        }
    }
    assert!(changed > 0, "effective warp must change local pixels");
    // 作用区外（远离外半径的左上角）像素不变
    assert_eq!(
        warped_out.pixel(0, 0).unwrap(),
        image.pixel(0, 0).unwrap(),
        "outside influence radius must stay identical"
    );
}

#[test]
fn warp_identity_divides_correctly() {
    let neutral = plan(RenderTarget::Full, Some(&neutral_binding()));
    let warped = plan(RenderTarget::Full, Some(&waist_binding(30.0)));
    let absent = plan(RenderTarget::Full, None);

    // 形变内容与映射进成像与计划身份
    assert_ne!(warped.imaging_id, neutral.imaging_id);
    assert_ne!(warped.plan_id, neutral.plan_id);
    // 显影键只含上游，不被形变改变
    assert_eq!(
        warped.snapshot.develop_key(),
        neutral.snapshot.develop_key()
    );
    assert_eq!(warped.snapshot.develop_key(), absent.snapshot.develop_key());
    // 不同控制值产生不同身份；全中性对象与无绑定身份一致
    let other = plan(RenderTarget::Full, Some(&waist_binding(-30.0)));
    assert_ne!(warped.imaging_id, other.imaging_id);
    assert_eq!(neutral.imaging_id, absent.imaging_id);
}

#[test]
fn warp_footprint_expands_by_displacement_and_stays_local() {
    let snap = snapshot();
    let neutral = plan(RenderTarget::Full, Some(&neutral_binding()));
    let warped = plan(RenderTarget::Full, Some(&waist_binding(60.0)));
    let tile = PixelRegion {
        x: 8,
        y: 8,
        width: 16,
        height: 16,
    };
    let base = input_footprint_for(&neutral, Extent::new(W, H), tile, false).unwrap();
    let expanded = input_footprint_for(&warped, Extent::new(W, H), tile, false).unwrap();
    assert_eq!(
        base.source.width, tile.width,
        "no-neighborhood neutral tile is exact"
    );
    assert!(
        expanded.source.width > base.source.width,
        "warp must widen the source read set by displacement"
    );
    // 足迹仍被源域夹住（右下不超过源尺寸）
    assert!(expanded.source.x + expanded.source.width <= W);
    assert!(expanded.source.y + expanded.source.height <= H);
    let _ = snap;
}

#[test]
fn warp_tiled_region_matches_whole_and_alpha_survives() {
    // 同一计划下，整图 Full 与逐 Region 拼回应逐通道一致（形变走同一反投取样器）。
    let image = synthetic_image();
    let whole_plan = plan(RenderTarget::Full, Some(&waist_binding(50.0)));
    let whole = execute_plan(&whole_plan, &image, u64::MAX).unwrap();

    let mut stitched = vec![0f32; (W as usize) * (H as usize) * 4];
    for by in (0..H).step_by(16) {
        let rows = 16.min(H - by);
        let r = PixelRegion {
            x: 0,
            y: by,
            width: W,
            height: rows,
        };
        let band_plan = plan(RenderTarget::Region(r), Some(&waist_binding(50.0)));
        let band = execute_plan(&band_plan, &image, u64::MAX).unwrap();
        for y in 0..rows as usize {
            let from = y * band.stride();
            let to = ((by as usize) + y) * (W as usize * 4);
            stitched[to..to + W as usize * 4]
                .copy_from_slice(&band.as_slice()[from..from + W as usize * 4]);
        }
    }
    for i in 0..stitched.len() {
        assert!(
            (stitched[i] - whole.as_slice()[i]).abs() <= 1e-6,
            "tiled and whole must match channel-wise at sample {i}"
        );
    }
    // alpha 在形变后仍为 1
    assert_eq!(whole.pixel(32, 24).unwrap()[3], 1.0);
}

fn local_key(plan: &RenderPlan, tile: PixelRegion) -> Vec<String> {
    use lumicraft_core::tiles::{
        SamplingGrid, WorkKey, prefix_dependencies, target_dependencies, tile_signature,
    };
    let source = Extent::new(W, H);
    let grid = SamplingGrid::of(&plan.target, plan.output_extent(source).unwrap());
    let upstream = WorkKey::new(
        "develop",
        prefix_dependencies(&plan.snapshot.canonical_develop(), &plan.contracts()),
    );
    let tile_key = tile_signature(&grid, tile, plan.framing());
    target_dependencies(plan, source, &grid, tile, &upstream, &tile_key, "fixture")
}

#[test]
fn local_key_follows_manual_then_auto_and_reuses_unaffected_warm_blocks() {
    // The probe tile's centre is (25.5, 19.5), outside the automatic support
    // centred at (20, 19.5). The push sends it left to (23.1, 19.5), inside.
    let mut object = WarpObject::neutral();
    object.anchors.push(WarpAnchor {
        feature: WarpFeature::NoseWidth,
        center: Point::new(20.0, 19.5),
        axis: [1.0, 0.0],
        inner: 2.0,
        outer: 4.0,
        weight: 1.0,
    });
    object.controls[1] = 20.0;
    object.strokes.push(lumicraft_core::LiquifyStroke {
        radius: 10.0,
        strength: 0.24,
        points: vec![Point::new(22.0, 19.5), Point::new(30.0, 19.5)],
    });
    let reference = waist_binding(20.0).reference().clone();
    let p = |o: &WarpObject| {
        plan(
            RenderTarget::Full,
            Some(&WarpBinding::new(o.clone(), reference.clone())),
        )
    };
    let first = p(&object);
    object.controls[1] = -20.0;
    let changed = p(&object);
    object.strokes.clear();
    let removed = p(&object);
    let near = PixelRegion {
        x: 25,
        y: 19,
        width: 1,
        height: 1,
    };
    let far = PixelRegion {
        x: 49,
        y: 42,
        width: 7,
        height: 4,
    };
    let neutral = plan(RenderTarget::Full, None);
    let extent = Extent::new(W, H);
    assert_ne!(first.imaging_id, changed.imaging_id);
    assert_ne!(
        local_key(&first, near),
        local_key(&changed, near),
        "must follow M(W) to automatic contribution"
    );
    assert_ne!(
        local_key(&changed, near),
        local_key(&removed, near),
        "old stroke dependency must disappear"
    );
    assert_eq!(local_key(&removed, near), local_key(&neutral, near));
    for q in [&first, &changed, &removed] {
        assert_eq!(local_key(q, far), local_key(&neutral, far));
        assert_eq!(
            input_footprint_for(q, extent, far, false).unwrap().source,
            far
        );
    }
}

#[test]
#[allow(
    clippy::too_many_lines,
    clippy::many_single_char_names,
    reason = "单一夹具串联参考、交界数值、分块与适窗"
)]
fn warp_discrete_alpha_and_fine_rotation_match_whole_grid_reference() {
    use lumicraft_core::{CropRect, FrameGeometry};
    let source = Extent::new(W, H);
    let mut snap = snapshot();
    snap.framing = Framing {
        quarter_turns: 0,
        angle_tenths: 130,
    };
    snap.crop = Some(CropRect {
        x: 17,
        y: 14,
        width: 35,
        height: 31,
    });
    let geometry = FrameGeometry::new(source, snap.framing, snap.crop).unwrap();
    let mut original = WorkingImage::zeros(W, H).unwrap();
    for y in 0..H {
        for x in 0..W {
            // Non-symmetric pattern with HDR and two non-opaque source values.
            original.set_pixel(
                x,
                y,
                [
                    1.1 + ((x * 13 + y * 7) % 31) as f32 * 0.05,
                    ((x * 7 + y * 11) % 37) as f32 / 50.0,
                    ((x * 19 + y * 5) % 23) as f32 / 28.0,
                    if (x + y * 3) % 5 == 0 { 0.33 } else { 0.82 },
                ],
            );
        }
    }
    let mut object = WarpObject::neutral();
    object.strokes.push(lumicraft_core::LiquifyStroke {
        radius: 7.0,
        strength: 0.18,
        points: vec![Point::new(25.5, 23.5), Point::new(38.5, 23.5)],
    });
    object.anchors.push(WarpAnchor {
        feature: WarpFeature::NoseWidth,
        center: Point::new(32.0, 23.0),
        axis: [1.0, 0.0],
        inner: 4.0,
        outer: 9.0,
        weight: 1.0,
    });
    object.controls[1] = 27.0;
    let binding = WarpBinding::new(object, waist_binding(20.0).reference().clone());
    let build = |target| {
        RenderPlan::compile_with_warp(
            &snap,
            target,
            &[],
            Some(&person()),
            None,
            None,
            Some(&binding),
        )
        .unwrap()
    };
    let full = execute_plan(&build(RenderTarget::Full), &original, u64::MAX).unwrap();
    // 独立物化整张 W（只在测试）。手推解析式针对固定水平线，自动解析式针对固定横轴；
    // 未调用实际 WarpField、分块足迹、tile 或缓存接口。
    let inverse = |x: f64, y: f64| {
        let d = (x - x.clamp(25.5, 38.5)).hypot(y - 23.5);
        let t = (1.0 - d / 7.0).max(0.0);
        let m = x - 1.26 * t * t * (3.0 - 2.0 * t);
        let r = (m - 32.0).hypot(y - 23.0);
        (
            m - 0.135 * (m - 32.0) * ((9.0 - r) / 5.0).clamp(0.0, 1.0),
            y,
        )
    };
    let mut w = WorkingImage::zeros(W, H).unwrap();
    for y in 0..H {
        for x in 0..W {
            let (sx, sy) = (f64::from(x) + 0.5, f64::from(y) + 0.5);
            let (qx, qy) = inverse(sx, sy);
            w.set_pixel(x, y, reference_taps(&original, qx, qy, false));
        }
    }
    let (ow, oh) = (full.width(), full.height());
    let mut reference = WorkingImage::zeros(ow, oh).unwrap();
    for y in 0..oh {
        for x in 0..ow {
            let p = geometry.output_pixel_center_to_source(x, y);
            let expect = reference_taps(&w, p.x, p.y, true);
            reference.set_pixel(x, y, expect);
            assert_near_pixel(full.pixel(x, y).unwrap(), expect);
        }
    }
    let probe = geometry.grid_to_output(geometry.source_to_grid(Point::new(31.5, 24.5)));
    let (x, y) = (probe.x.floor() as u32, probe.y.floor() as u32);
    let p = geometry.output_pixel_center_to_source(x, y);
    let (qx, qy) = inverse(p.x, p.y);
    let direct = reference_taps(&original, qx, qy, false);
    assert!((full.pixel(x, y).unwrap()[0] - direct[0]).abs() > 0.04);
    assert!(w.pixel(34, 24).unwrap()[0] > 1.0);
    assert!((0.33..0.82).contains(&w.pixel(34, 24).unwrap()[3]));
    for step in [7, 11] {
        for y in (0..oh).step_by(step) {
            for x in (0..ow).step_by(step) {
                let t = PixelRegion {
                    x,
                    y,
                    width: (ow - x).min(step as u32),
                    height: (oh - y).min(step as u32),
                };
                let p = build(RenderTarget::Region(t));
                let r = execute_plan(&p, &original, u64::MAX).unwrap();
                for j in 0..t.height {
                    for i in 0..t.width {
                        assert_eq!(r.pixel(i, j), full.pixel(x + i, y + j));
                    }
                }
            }
        }
    }
    let fit = execute_plan(
        &build(RenderTarget::Fit {
            width: 22,
            height: 19,
        }),
        &original,
        u64::MAX,
    )
    .unwrap();
    let expected = lumicraft_core::execute(
        &reference,
        &RenderTarget::Fit {
            width: 22,
            height: 19,
        },
        u64::MAX,
    )
    .unwrap();
    assert_eq!(
        (fit.width(), fit.height()),
        (expected.width(), expected.height())
    );
    let fit_plan = build(RenderTarget::Fit {
        width: 22,
        height: 19,
    });
    let downsized =
        lumicraft_core::execute_warp_fit(&fit_plan, &original, u64::MAX, None, Extent::new(5, 6))
            .unwrap();
    assert_eq!(
        downsized.as_slice(),
        fit.as_slice(),
        "small fit work units preserve accumulation order"
    );
    for y in 0..fit.height() {
        for x in 0..fit.width() {
            assert_near_pixel(fit.pixel(x, y).unwrap(), expected.pixel(x, y).unwrap());
        }
    }
}

fn assert_near_pixel(actual: [f32; 4], expected: [f32; 4]) {
    for (a, b) in actual.into_iter().zip(expected) {
        assert!((a - b).abs() <= 2e-6, "{actual:?} != {expected:?}");
    }
}

fn reference_taps(image: &WorkingImage, x: f64, y: f64, legacy: bool) -> [f32; 4] {
    let axis = |v: f64, size: u32| {
        let f = (v - 0.5).clamp(0.0, f64::from(size - 1));
        let i = f as u32;
        [(i, 1.0 - f.fract()), ((i + 1).min(size - 1), f.fract())]
    };
    let mut sum = [0.0; 4];
    for (column, u) in axis(x, image.width()) {
        for (row, v) in axis(y, image.height()) {
            let px = image.pixel(column, row).unwrap();
            let a = f64::from(px[3]);
            let mass = a * u * v;
            for c in 0..3 {
                sum[c] += mass * f64::from(px[c]);
            }
            sum[3] += if legacy { mass * a } else { mass };
        }
    }
    if sum[3] == 0.0 {
        return [0.0; 4];
    }
    [
        (sum[0] / sum[3]) as f32,
        (sum[1] / sum[3]) as f32,
        (sum[2] / sum[3]) as f32,
        sum[3] as f32,
    ]
}

/// C16-05 · 实际读/求值点计数：冷 Region 严格小于整图、确实读到跨缝 taps，
/// 且探针开关不改成像/计划身份与像素。计数只在开启时累计，默认关闭。
#[test]
fn warp_read_metrics_region_is_strictly_below_full_and_identity_unaffected() {
    use lumicraft_core::{
        warp_metrics_disable, warp_metrics_enable, warp_metrics_reset, warp_metrics_snapshot,
    };
    let binding = waist_binding(40.0);
    let image = synthetic_image();

    // 身份先取基线（探针关闭）。
    let full_plan = plan(RenderTarget::Full, Some(&binding));
    let full_id = (full_plan.imaging_id.clone(), full_plan.plan_id.clone());

    let capture = |p: &RenderPlan| {
        warp_metrics_reset();
        warp_metrics_enable();
        let out = execute_plan(p, &image, u64::MAX).unwrap();
        let metrics = warp_metrics_snapshot();
        warp_metrics_disable();
        (metrics, out)
    };

    let (full_metrics, full_out) = capture(&full_plan);
    let region = RenderTarget::Region(PixelRegion {
        x: 24,
        y: 16,
        width: 16,
        height: 12,
    });
    let region_plan = plan(region, Some(&binding));
    let (region_metrics, region_out) = capture(&region_plan);

    assert_eq!(
        (full_plan.imaging_id.clone(), full_plan.plan_id.clone()),
        full_id,
        "enabling the probe must not change plan identity"
    );
    assert_eq!(
        full_out.width() * full_out.height(),
        W * H,
        "Full target covers the whole grid"
    );
    assert_eq!(
        region_out.width() * region_out.height(),
        16 * 12,
        "Region target is a strict sub-window"
    );
    assert!(
        full_metrics.inverse_queries > region_metrics.inverse_queries,
        "cold Region must issue strictly fewer inverse queries than Full: {full_metrics:?} vs {region_metrics:?}"
    );
    assert!(
        region_metrics.inverse_queries > 0 && region_metrics.source_taps > 0,
        "cold Region must actually traverse warp sampling (cross-seam taps): {region_metrics:?}"
    );
    assert!(
        region_metrics.source_taps < full_metrics.source_taps,
        "source tap work must scale with the cold window: {region_metrics:?} vs {full_metrics:?}"
    );
    // 关探针后再次执行，像素与开探针时逐通道一致。
    warp_metrics_reset();
    let plain = execute_plan(&region_plan, &image, u64::MAX).unwrap();
    assert_eq!(
        plain.as_slice(),
        region_out.as_slice(),
        "probe must not change pixels"
    );
    assert_eq!(
        warp_metrics_snapshot().inverse_queries,
        0,
        "disabled probe stays zero"
    );
}

/// C16-05 / C16-R04 · 无细转、原裁框内全不透明，但形变回投到框外半透明 tap：
/// 执行必须真的读到那个半透明值。这是导出侧 `frame_is_opaque` 在有效形变时
/// 一律写 RGBA 的定向依据——不是在测试里直接断言 PNG 头。
#[test]
fn warp_reads_half_transparent_source_outside_an_opaque_crop() {
    use lumicraft_core::CropRect;
    let mut snap = snapshot();
    // 无旋转，裁框落在左半（该半完全不透明）。
    snap.framing = Framing::NEUTRAL;
    snap.crop = Some(CropRect {
        x: 4,
        y: 8,
        width: 20,
        height: 16,
    });
    let mut original = WorkingImage::zeros(W, H).unwrap();
    for y in 0..H {
        for x in 0..W {
            original.set_pixel(x, y, [0.9, 0.4, 0.2, if x < 25 { 1.0 } else { 0.33 }]);
        }
    }
    // 手推在框内从右半（半透明）往左拉：W 落点取 x≈28（框内），M(W) 回到 x≈40（框外半透明）。
    let mut object = WarpObject::neutral();
    object.anchors.push(WarpAnchor {
        feature: WarpFeature::NoseWidth,
        center: Point::new(20.0, 16.0),
        axis: [1.0, 0.0],
        inner: 6.0,
        outer: 14.0,
        weight: 1.0,
    });
    object.controls[WarpFeature::NoseWidth.index()] = -80.0;
    let binding = WarpBinding::new(object, waist_binding(20.0).reference().clone());
    let plan = RenderPlan::compile_with_warp(
        &snap,
        RenderTarget::Full,
        &[],
        Some(&person()),
        None,
        None,
        Some(&binding),
    )
    .unwrap();
    let out = execute_plan(&plan, &original, u64::MAX).unwrap();
    // 裁框原样全不透明；若形变没有回投到框外，输出 alpha 应全为 1。
    let mut saw_transparent = false;
    for y in 0..out.height() {
        for x in 0..out.width() {
            if out.pixel(x, y).unwrap()[3] < 0.999 {
                saw_transparent = true;
            }
        }
    }
    assert!(
        saw_transparent,
        "warp must pull a half-transparent source tap from outside the opaque crop"
    );
    // 见证值：W=23.5 回投到 q.x≈24.9，双线性在 x=24(alpha=1) 与 x=25(alpha=0.33)
    // 之间取到 alpha≈0.73；这正是 RGB／RGBA 预判不能只看原裁框的原因。
    let witness = out.pixel(19, 7).unwrap()[3];
    assert!(
        (witness - 0.73).abs() < 0.05,
        "expected blended alpha near 0.73, got {witness}"
    );
}

/// C16-05 / C16-R05 · 形变与修补共存的前缀综合：无法证明局部时足迹必须保守到
/// 全域并标 conservative，缓存键同时纳入有序形变贡献；没有修补时形变足迹仍局部。
#[test]
fn warp_with_repair_prefix_falls_back_to_conservative_global_footprint() {
    use lumicraft_core::{GradientEnd, RepairSpot};
    let snap = snapshot();
    let binding = waist_binding(40.0);
    let mut with_repair = snap.clone();
    with_repair.repair_spots.push(RepairSpot {
        id: 1,
        center: GradientEnd { x: 12.5, y: 8.5 },
        radius: 6,
    });
    let build = |s: &lumicraft_core::ImagingSnapshot| {
        RenderPlan::compile_with_warp(
            s,
            RenderTarget::Full,
            &[],
            Some(&person()),
            None,
            None,
            Some(&binding),
        )
        .unwrap()
    };
    let repair_plan = build(&with_repair);
    let plain_plan = build(&snap);
    let extent = Extent::new(W, H);
    let tile = PixelRegion {
        x: 24,
        y: 16,
        width: 8,
        height: 8,
    };
    let repair_fp = input_footprint_for(&repair_plan, extent, tile, false).unwrap();
    let plain_fp = input_footprint_for(&plain_plan, extent, tile, false).unwrap();
    assert!(
        repair_fp.conservative,
        "warp + repair prefix cannot prove locality; must stay conservative"
    );
    assert_eq!(
        repair_fp.source.width * repair_fp.source.height,
        W * H,
        "conservative footprint covers the whole source"
    );
    assert!(
        !plain_fp.conservative && plain_fp.source.width * plain_fp.source.height < W * H,
        "warp without repair keeps a strict local footprint"
    );
    let neutral = plan(RenderTarget::Full, None);
    assert_ne!(
        local_key(&plain_plan, tile),
        local_key(&neutral, tile),
        "warp contribution must be part of the ordered block key"
    );
}
