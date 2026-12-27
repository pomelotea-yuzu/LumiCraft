//! C33 T06 · 每尝试一个共享生产者 + 分带只裁行（不逐带重做完整散景）。
//!
//! 用 C21 现成夹具形态构造生效散景 plan；见证计数证明 `produce`=1、`band`=N、
//! `full_recompute`=0；拼接结果与完整帧逐点一致，且与旧逐带路径量化一致。

#![allow(
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::needless_range_loop,
    reason = "生产者夹具用显式索引、固定 4 通道分块与 clamp 后量化表达见证"
)]

use std::sync::Arc;

use lumicraft_core::*;

const W: u32 = 300;
const H: u32 = 160;
const BAND: u32 = 17; // 不整除 H：跨块边且末尾带更短。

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
        source: SourceIdentity::new("c33-producer"),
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
        versions: ImageVersions {
            engine: ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
        revision: 1,
    }
}

fn input() -> WorkingImage {
    let mut samples = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        for x in 0..W {
            let v = if x % 4 < 2 { 0.9 } else { 0.1 };
            let near = (200..212).contains(&x) && (100..112).contains(&y);
            let v = if near { 0.75 } else { v };
            samples.extend_from_slice(&[v, v, v, 1.0]);
        }
    }
    WorkingImage::from_samples(W, H, (W * 4) as usize, samples).unwrap()
}

fn lens_ops() -> LensOps {
    let mut raster = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for x in 0..W {
            let d = if (200..212).contains(&x) && (100..112).contains(&y) {
                0.95
            } else if y < H / 2 {
                0.7
            } else {
                0.1
            };
            raster.extend_from_slice(&encode_depth(d).to_le_bytes());
            raster.push(128);
        }
    }
    LensOps {
        raster: Arc::from(raster),
        rect: CoverageRect {
            x0: 0,
            y0: 0,
            x1: W,
            y1: H,
        },
        source_width: W,
        source_height: H,
        focus_x: 0.5,
        focus_y: 0.25,
        focus_depth: 0.7,
        strength_percent: 100,
        interpretation: LENS_OPERATOR_VERSION,
        content_identity: "c33-producer".into(),
    }
}

fn plan() -> RenderPlan {
    let snap = snapshot();
    let lens = lens_ops();
    RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&lens),
    )
    .unwrap()
}

#[test]
fn one_producer_many_bands_zero_recompute_and_exact_stitch() {
    let plan = plan();
    let input = input();
    assert!(plan.steps.contains(&PlanStep::LensBlur));

    lens_metrics_enable();
    lens_metrics_reset();
    let frame = produce_lens_shared_frame(&plan, &input, None).unwrap();
    assert_eq!(frame.width(), W);
    assert_eq!(frame.height(), H);

    // 分带只裁行；拼回完整帧，逐点一致。
    let mut stitched = vec![0.0f32; (W * H * 4) as usize];
    let mut y = 0u32;
    let mut bands = 0u32;
    while y < H {
        let rows = BAND.min(H - y);
        let band = band_from_lens_frame(&frame, y, rows).unwrap();
        assert_eq!(band.width(), W);
        assert_eq!(band.height(), rows);
        let row_bytes = (W * 4) as usize;
        let dst = y as usize * row_bytes;
        let len = rows as usize * row_bytes;
        stitched[dst..dst + len].copy_from_slice(band.as_slice());
        y += rows;
        bands += 1;
    }
    let m = lens_metrics_snapshot();
    lens_metrics_disable();
    assert_eq!(m.produce_calls, 1, "每次尝试只生产一次");
    assert_eq!(m.band_from_frame, u64::from(bands), "每带一次裁行");
    assert_eq!(m.full_recompute, 0, "共享生产者下不得逐带重算");
    assert_eq!(m.core_evaluations, 1, "有效核心只求值一次");
    assert_eq!(m.prefix_builds, 1, "完整 O 前缀只构造一次");
    assert!(m.uploaded_bytes > 0, "须有上传/快照见证");
    assert_eq!(stitched, frame.as_slice());
}

#[test]
fn shared_frame_matches_old_per_band_path_quantized() {
    let plan = plan();
    let input = input();
    let frame = produce_lens_shared_frame(&plan, &input, None).unwrap();

    let mut y = 0u32;
    while y < H {
        let rows = BAND.min(H - y);
        let shared = band_from_lens_frame(&frame, y, rows).unwrap();
        let old = execute_full_band_with_stages(&plan, &input, y, rows, None).unwrap();
        assert_eq!(shared.width(), old.width());
        assert_eq!(shared.height(), old.height());
        for (a, b) in shared.as_slice().iter().zip(old.as_slice()) {
            let qa = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
            let qb = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
            assert_eq!(qa, qb, "共享裁行与旧逐带路径量化层应一致");
        }
        y += rows;
    }
}

#[test]
fn non_effective_lens_is_rejected_explicitly() {
    let snap = snapshot();
    let plan = RenderPlan::compile(&snap, RenderTarget::Full).unwrap();
    let input = input();
    assert_eq!(
        produce_lens_shared_frame(&plan, &input, None).err(),
        Some(ExecError::Composition("lens_not_effective"))
    );
}

/// C33 T10 · 两档合法工作单元：不同分带高度从同一共享帧裁行，核心求值/前缀计数不随
/// 工作单元变化，拼接均与完整帧逐点一致（工作单元只改交付分块，不改成像）。
#[test]
fn two_work_units_same_core_evaluation_and_exact_stitch() {
    let plan = plan();
    let input = input();
    let frame = produce_lens_shared_frame(&plan, &input, None).unwrap();

    for band in [1u32, 7, BAND, H] {
        lens_metrics_enable();
        lens_metrics_reset();
        let mut y = 0u32;
        let mut stitched = vec![0.0f32; (W * H * 4) as usize];
        while y < H {
            let rows = band.min(H - y);
            let b = band_from_lens_frame(&frame, y, rows).unwrap();
            let row_bytes = (W * 4) as usize;
            let dst = y as usize * row_bytes;
            stitched[dst..dst + rows as usize * row_bytes].copy_from_slice(b.as_slice());
            y += rows;
        }
        let m = lens_metrics_snapshot();
        lens_metrics_disable();
        assert_eq!(m.produce_calls, 0, "裁行档本身不触发生产");
        assert_eq!(m.core_evaluations, 0, "裁行不重新求值核心");
        assert_eq!(m.band_from_frame, u64::from(H.div_ceil(band)));
        assert_eq!(stitched, frame.as_slice(), "band={band} 拼接应逐点一致");
    }
}

/// C33 T10 · 改 halo 见证：近侧岛深度（halo 依赖的组成）变化必须改变散景输出；
/// 不是恒等，也不能靠 CPU/Metal 同错补签。
#[test]
fn halo_dependency_change_changes_output() {
    let plan = plan();
    let input = input();
    let base = produce_lens_shared_frame(&plan, &input, None).unwrap();

    // 改 lens 的内容身份（模拟 halo/深度依赖变化）后重建 plan 与生产者。
    let mut changed = lens_ops();
    changed.content_identity = "c33-producer-halo-changed".into();
    let mut raster = Vec::with_capacity((W * H * 3) as usize);
    for y in 0..H {
        for x in 0..W {
            let d = if (200..212).contains(&x) && (100..112).contains(&y) {
                0.2 // 近侧岛深度从 0.95 改为 0.2
            } else if y < H / 2 {
                0.7
            } else {
                0.1
            };
            raster.extend_from_slice(&encode_depth(d).to_le_bytes());
            raster.push(128);
        }
    }
    changed.raster = Arc::from(raster);
    let snap = snapshot();
    let plan2 = RenderPlan::compile_with_lens_blur(
        &snap,
        RenderTarget::Full,
        &[],
        None,
        None,
        None,
        None,
        None,
        &[],
        None,
        Some(&changed),
    )
    .unwrap();
    let altered = produce_lens_shared_frame(&plan2, &input, None).unwrap();

    let diff = base
        .as_slice()
        .iter()
        .zip(altered.as_slice())
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(diff > 0.0, "halo/近侧依赖变化必须改变散景输出");
}
