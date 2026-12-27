//! C33 T02 · 冻结 CPU 整图参照（D1／D4，C33-01 的前置像素参照）。
//!
//! 这是在接入任何 Metal 分派之前锁定的 CPU 参照：直接调用叶算子
//! `sample_depth_grid` + `apply_lens_blur`，**不经过**待测的正式分派、
//! 窗口、块缓存或 `RenderPlan` 快路。它固化当前已交付的散景解释，
//! 供后续 CPU↔Metal 同目标比较；它不是 C21-03 语义合同已通过的证明。
//!
//! 冻结的锚：
//! - 焦内保纹理、离焦失纹理、近侧遮挡贡献可见；
//! - 全透明接收点清零、其下隐藏 RGB 不污染邻点；
//! - 无效深度接收点保持原值；接收点 alpha 逐点保留（含半像素台阶）；
//! - 非对称跨块夹具在 x=256／y=128 块边上与整图参考逐位一致；
//! - 当前正式 CPU 路径（`compile_with_lens_blur` + `execute_plan`）与叶算子参照逐位一致，
//!   这是替换内核前必须留下的 pre-Metal 基线身份。
//!
//! D1／D2 的语义差异与共享放置缺口见 `implementation/02-cpu-reference-and-gaps.md`；
//! 本文件不替那些停点作通过声明。

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::chunks_exact_to_as_chunks,
    clippy::needless_range_loop,
    reason = "像素参照夹具用固定 4 通道分块、字节换算与显式索引表达见证"
)]

use std::sync::Arc;

use lumicraft_core::*;

/// 非对称夹具：同时越过 256×128 的 x／y 块边，长宽不等。
const W: u32 = 300;
const H: u32 = 160;
const FOCUS: f32 = 0.7;
const FAR: f32 = 0.1;
const NEAR: f32 = 0.95;
const STRENGTH: u8 = 100;

fn snapshot_neutral() -> ImagingSnapshot {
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
        source: SourceIdentity::new("c33-cpu-ref"),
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

/// 构造输入：周期 4 的竖纹 + 透明锚列（列下藏色）+ 一块近处高亮岛。
/// `hidden` 只改透明列下方的 RGB，用于验证隐藏 RGB 不污染邻点。
fn input(hidden: f32) -> WorkingImage {
    let mut samples = vec![0.0f32; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            let stripe = if x % 4 < 2 { 0.9 } else { 0.1 };
            let near_island = (200..212).contains(&x) && (100..112).contains(&y);
            let transparent_column = (148..152).contains(&x);
            let (rgb, a) = if transparent_column {
                ([hidden, hidden, hidden], 0.0)
            } else if near_island {
                ([0.95, 0.95, 0.95], 1.0)
            } else {
                ([stripe, stripe, stripe], 1.0)
            };
            samples[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
        }
    }
    WorkingImage::from_samples(W, H, (W * 4) as usize, samples).unwrap()
}

/// 规范深度栅格：上半焦内、下半离焦、近处岛为近深度、
/// y=130..135 为无效深度带；每格附中性引导 128（0.5）。
fn depth_raster(near_island_depth: f32) -> Arc<[u8]> {
    let mut raster = vec![0u8; (W * H * 3) as usize];
    for y in 0..H {
        for x in 0..W {
            let near = (200..212).contains(&x) && (100..112).contains(&y);
            let code = if (130..135).contains(&y) {
                0 // 无效深度
            } else if near {
                encode_depth(near_island_depth)
            } else if y < H / 2 {
                encode_depth(FOCUS)
            } else {
                encode_depth(FAR)
            };
            let i = ((y * W + x) * 3) as usize;
            raster[i..i + 2].copy_from_slice(&code.to_le_bytes());
            raster[i + 2] = 128;
        }
    }
    Arc::from(raster.into_boxed_slice())
}

fn lens_ops(raster: Arc<[u8]>) -> LensOps {
    LensOps {
        raster,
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
        focus_depth: FOCUS,
        strength_percent: STRENGTH,
        interpretation: LENS_OPERATOR_VERSION,
        content_identity: "c33-cpu-ref".into(),
    }
}

/// 与正式 `lens_grid_coord` 相同的 O→格映射，直接调叶算子取深度场。
fn depth_field(raster: &[u8], lens: &LensOps) -> (Vec<f32>, Vec<f32>) {
    let mut depth = vec![-1.0f32; (W * H) as usize];
    let guide = vec![0.5f32; (W * H) as usize];
    for y in 0..H as usize {
        for x in 0..W as usize {
            let gx = (x as f32 + 0.5) / W as f32 * W as f32;
            let gy = (y as f32 + 0.5) / H as f32 * H as f32;
            if let Some(d) = sample_depth_grid(raster, lens.rect, gx, gy, 0.5) {
                depth[y * W as usize + x] = d;
            }
        }
    }
    (depth, guide)
}

/// 叶算子整图参照：不经 RenderPlan／分派／窗口／缓存。
fn leaf_reference(img: &WorkingImage, raster: &[u8], lens: &LensOps) -> Vec<f32> {
    let (depth, guide) = depth_field(raster, lens);
    let mut out = img.as_slice().to_vec();
    apply_lens_blur(
        &mut out,
        &depth,
        &guide,
        W,
        H,
        lens.focus_depth,
        lens.strength_percent,
    );
    out
}

fn production(img: &WorkingImage, lens: &LensOps) -> Vec<f32> {
    let snap = snapshot_neutral();
    let plan = RenderPlan::compile_with_lens_blur(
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
        Some(lens),
    )
    .unwrap();
    execute_plan(&plan, img, u64::MAX)
        .unwrap()
        .as_slice()
        .to_vec()
}

fn texture(samples: &[f32], top: bool) -> f32 {
    let mut sum = 0.0f32;
    let mut n = 0u32;
    let y0 = if top { 0 } else { H / 2 };
    let y1 = if top { H / 2 } else { H };
    for y in y0..y1 {
        for x in 0..W - 1 {
            let a = ((y * W + x) * 4) as usize;
            let b = ((y * W + x + 1) * 4) as usize;
            sum += (samples[a] - samples[b]).abs();
            n += 1;
        }
    }
    sum / n as f32
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
}

#[test]
fn c33_cpu_frozen_reference_matches_current_production_path() {
    let img = input(0.7);
    let raster = depth_raster(NEAR);
    let lens = lens_ops(raster.clone());
    let reference = leaf_reference(&img, &raster, &lens);
    let current = production(&img, &lens);
    assert_eq!(
        reference.len(),
        current.len(),
        "叶算子参照与正式路径样本数应一致"
    );
    assert_eq!(
        max_abs_diff(&reference, &current),
        0.0,
        "替换内核前，正式 CPU 路径必须与冻结的叶算子参照逐位一致"
    );
}

#[test]
fn c33_cpu_frozen_reference_locks_kernel_anchors() {
    let img = input(0.7);
    let raster = depth_raster(NEAR);
    let lens = lens_ops(raster.clone());
    let out = leaf_reference(&img, &raster, &lens);
    let base = img.as_slice();

    // 焦内保纹理，离焦失纹理。
    assert!(
        texture(&out, true) > texture(base, true) * 0.9,
        "焦内应保纹理"
    );
    assert!(
        texture(&out, false) < texture(base, false) * 0.6,
        "离焦应模糊"
    );

    // 全透明接收点清零；带内隐藏 RGB 不污染相邻接收点。
    for y in 0..H {
        for x in 148..152 {
            let i = ((y * W + x) * 4) as usize;
            assert_eq!(&out[i..i + 4], &[0.0; 4], "透明接收点应清零 ({x},{y})");
        }
    }
    let hidden_zero = leaf_reference(&input(0.0), &raster, &lens);
    let mut polluted = 0usize;
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if base[i + 3] > 0.0 && max_abs_diff(&out[i..i + 4], &hidden_zero[i..i + 4]) > 0.0 {
                polluted += 1;
            }
        }
    }
    assert_eq!(polluted, 0, "透明列下的隐藏 RGB 不得污染任何非透明接收点");

    // 无效深度接收点保持原值；所有接收点 alpha 逐点保留。
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if base[i + 3] > 0.0 {
                assert_eq!(out[i + 3], base[i + 3], "接收点 alpha 应逐点保留 ({x},{y})");
            }
            if (130..135).contains(&y) && base[i + 3] > 0.0 {
                // D1 顺序：先清零全透明接收点，再让「非透明」无效深度点保持原值。
                assert_eq!(
                    &out[i..i + 4],
                    &base[i..i + 4],
                    "非透明无效深度接收点应保持原值 ({x},{y})"
                );
            }
        }
    }
}

#[test]
fn c33_cpu_frozen_reference_near_side_occlusion_is_active() {
    let img = input(0.7);
    let out = leaf_reference(&img, &depth_raster(NEAR), &lens_ops(depth_raster(NEAR)));
    let without_near = leaf_reference(&img, &depth_raster(FAR), &lens_ops(depth_raster(FAR)));
    let mut changed = 0usize;
    for i in 0..out.len() {
        if (out[i] - without_near[i]).abs() > 0.0 {
            changed += 1;
        }
    }
    assert!(
        changed > 0,
        "近侧岛参与时应改变输出；否则近侧遮挡分支形同虚设"
    );
}
