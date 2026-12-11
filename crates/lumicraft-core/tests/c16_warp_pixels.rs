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
