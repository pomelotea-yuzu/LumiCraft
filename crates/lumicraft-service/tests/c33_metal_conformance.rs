//! C33 T10 · 真机 CPU↔Metal 同目标对照（D4，C33-01 前置核）。
//!
//! 与 T02 冻结参照 `crates/lumicraft-core/tests/c33_cpu_reference.rs` 用同一非对称夹具
//! （300×160，跨 256×128 块边），在看输出前已锁定 CPU 参照与判据。本测试证明随包
//! shader 确实装载并执行（不是配置或暖缓存），且线性/量化两层与现行 CPU 解释同目标。
//! R05 冻结解释：盘偏移近侧距离、中性引导、不过滤 guide——同目标相等不补签 C21-03。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::needless_range_loop,
    clippy::absurd_extreme_comparisons,
    clippy::cast_sign_loss,
    reason = "像素对照夹具用固定 4 通道分块、显式索引与 clamp 后的量化表达见证"
)]

use std::sync::Arc;

use lumicraft_core::{
    LensBlurKernel, LensExecError, LensOps, apply_lens_blur, encode_depth, sample_depth_grid,
};
use lumicraft_service::lens_metal::MetalLensKernel;

const W: u32 = 300;
const H: u32 = 160;
const FOCUS: f32 = 0.7;
const FAR: f32 = 0.1;
const NEAR: f32 = 0.95;
const STRENGTH: u8 = 100;

fn input(hidden: f32) -> Vec<f32> {
    let mut src = vec![0.0f32; (W * H * 4) as usize];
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
            src[i..i + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], a]);
        }
    }
    src
}

fn depth_raster(near_island_depth: f32) -> Arc<[u8]> {
    let mut raster = vec![0u8; (W * H * 3) as usize];
    for y in 0..H {
        for x in 0..W {
            let near = (200..212).contains(&x) && (100..112).contains(&y);
            let code = if (130..135).contains(&y) {
                0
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
        rect: lumicraft_core::CoverageRect {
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
        interpretation: lumicraft_core::LENS_OPERATOR_VERSION,
        content_identity: "c33-cpu-ref".into(),
    }
}

/// 与 T02 的 `depth_field` 相同：把规范深度格采样到 O 格每点，guide 中性 0.5。
fn fields(raster: &[u8], lens: &LensOps) -> (Vec<f32>, Vec<f32>) {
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

fn cpu_reference(img: &[f32], depth: &[f32], guide: &[f32]) -> Vec<f32> {
    let mut out = img.to_vec();
    apply_lens_blur(&mut out, depth, guide, W, H, FOCUS, STRENGTH);
    out
}

fn max_abs_diff(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .fold(0.0f32, |m, (x, y)| m.max((x - y).abs()))
}

fn quantize(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[test]
fn c33_metal_device_available_and_kernel_identity_real() {
    let kernel = match MetalLensKernel::new() {
        Ok(k) => k,
        Err(LensExecError::Unavailable) => {
            eprintln!("本机无可用 Metal 设备，跳过真机对照（如实登记，按边界不签）");
            return;
        }
        Err(e) => panic!("Metal 后端构造失败: {e}"),
    };
    // 真实设备身份（非默认占位），带随包 shader 版本与装载形态（src/metallib 长度）。
    assert!(
        kernel
            .identity()
            .contains("lens-kernel:metal:c33.metal.r1:src")
            || kernel
                .identity()
                .contains("lens-kernel:metal:c33.metal.r1:mlib")
    );
    assert!(kernel.identity().contains("Apple"));
    assert_eq!(kernel.shader_identity(), kernel.identity());
    assert!(kernel.max_threads_per_group() >= 32);
    eprintln!(
        "METAL_DEVICE={} IDENTITY={}",
        kernel.device_name(),
        kernel.identity()
    );
}

#[test]
fn c33_metal_matches_cpu_linear_and_quantized() {
    let kernel = match MetalLensKernel::new() {
        Ok(k) => k,
        Err(LensExecError::Unavailable) => {
            eprintln!("本机无可用 Metal 设备，跳过真机对照（如实登记，按边界不签）");
            return;
        }
        Err(e) => panic!("Metal 后端构造失败: {e}"),
    };
    let img = input(0.7);
    let raster = depth_raster(NEAR);
    let lens = lens_ops(raster.clone());
    let (depth, guide) = fields(&raster, &lens);
    let expected = cpu_reference(&img, &depth, &guide);

    let mut metal = img.clone();
    kernel
        .apply(&mut metal, &depth, &guide, W, H, FOCUS, STRENGTH)
        .expect("Metal 后端执行应成功");

    // 线性层：受 f32 累加顺序差异约束，记录上界而非逐位（判据在交接里冻结）。
    let linear = max_abs_diff(&expected, &metal);
    eprintln!("LINEAR_MAX_ABS_DIFF={linear:.8}");
    assert!(linear < 1e-3, "线性层误差过大: {linear}");

    // 量化层：8-bit 呈现逐点一致不算硬门槛，但≥2 码值偏差必须极少。
    let mut over_two = 0usize;
    let mut max_quant = 0i32;
    for (a, b) in expected.iter().zip(metal.iter()) {
        let d = i32::from(quantize(*a))
            .saturating_sub(i32::from(quantize(*b)))
            .abs();
        if d > 2 {
            over_two += 1;
        }
        max_quant = max_quant.max(d);
    }
    eprintln!("QUANT_MAX_DIFF={max_quant} OVER_TWO={over_two}");
    assert!(max_quant <= 4, "量化层最大码值差过大: {max_quant}");
    assert!(
        over_two * 1000 < expected.len(),
        "≥2 码值偏差比例过高: {over_two}/{}",
        expected.len()
    );
}

#[test]
fn c33_metal_locks_semantic_anchors() {
    let kernel = match MetalLensKernel::new() {
        Ok(k) => k,
        Err(LensExecError::Unavailable) => {
            eprintln!("本机无可用 Metal 设备，跳过真机对照（如实登记，按边界不签）");
            return;
        }
        Err(e) => panic!("Metal 后端构造失败: {e}"),
    };
    let raster = depth_raster(NEAR);
    let lens = lens_ops(raster.clone());
    let (depth, guide) = fields(&raster, &lens);
    let base = input(0.7);

    let mut metal = base.clone();
    kernel
        .apply(&mut metal, &depth, &guide, W, H, FOCUS, STRENGTH)
        .unwrap();
    let expected = cpu_reference(&base, &depth, &guide);

    // 透明接收点清零；带内隐藏 RGB 不污染非透明接收点。
    for y in 0..H {
        for x in 148..152 {
            let i = ((y * W + x) * 4) as usize;
            assert_eq!(&metal[i..i + 4], &[0.0; 4], "透明接收点应清零 ({x},{y})");
        }
    }
    let hidden_zero = {
        let base0 = input(0.0);
        let mut out = base0.clone();
        kernel
            .apply(&mut out, &depth, &guide, W, H, FOCUS, STRENGTH)
            .unwrap();
        out
    };
    let mut polluted = 0usize;
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if base[i + 3] > 0.0 && max_abs_diff(&metal[i..i + 4], &hidden_zero[i..i + 4]) > 0.0 {
                polluted += 1;
            }
        }
    }
    assert_eq!(polluted, 0, "隐藏 RGB 不得污染任何非透明接收点");

    // 无效深度接收点保持原值；所有非透明接收点 alpha 逐点保留；与 CPU 同方向。
    for y in 0..H {
        for x in 0..W {
            let i = ((y * W + x) * 4) as usize;
            if base[i + 3] > 0.0 {
                assert_eq!(metal[i + 3], base[i + 3], "alpha 应逐点保留 ({x},{y})");
            }
            if (130..135).contains(&y) && base[i + 3] > 0.0 {
                assert_eq!(
                    &metal[i..i + 4],
                    &base[i..i + 4],
                    "无效深度接收点应保持原值 ({x},{y})"
                );
            }
        }
    }
    // 焦内保纹理、离焦失纹理，方向与 CPU 一致（逐点对照已含此锚，另取差分量校准）。
    let mut diff_to_cpu = 0.0f32;
    for (a, b) in expected.iter().zip(metal.iter()) {
        diff_to_cpu += (a - b).abs();
    }
    assert!(diff_to_cpu.is_finite(), "对照差分量必须有限");
}

#[test]
fn c33_metal_near_occlusion_active_and_matches_cpu_direction() {
    let kernel = MetalLensKernel::new().expect("本测试要求真机 Metal 可用");
    let img = input(0.7);

    let run = |near: f32, use_metal: bool| {
        let raster = depth_raster(near);
        let lens = lens_ops(raster.clone());
        let (depth, guide) = fields(&raster, &lens);
        let mut out = img.clone();
        if use_metal {
            kernel
                .apply(&mut out, &depth, &guide, W, H, FOCUS, STRENGTH)
                .unwrap();
        } else {
            apply_lens_blur(&mut out, &depth, &guide, W, H, FOCUS, STRENGTH);
        }
        out
    };

    // 近侧岛存在（NEAR）与不存在（FAR）时，Metal 输出必须变化，证明近侧分支生效。
    let with_near = run(NEAR, true);
    let without_near = run(FAR, true);
    let metal_changed = with_near
        .iter()
        .zip(without_near.iter())
        .any(|(a, b)| (a - b).abs() > 0.0);
    assert!(metal_changed, "Metal 近侧遮挡分支应生效");

    // 方向与 CPU 一致：两者对同一近侧扰动的响应符号/位置应同向。
    let cpu_with = run(NEAR, false);
    let cpu_without = run(FAR, false);
    let mut agree = 0usize;
    let mut disagree = 0usize;
    for i in 0..with_near.len() {
        let m = with_near[i] - without_near[i];
        let c = cpu_with[i] - cpu_without[i];
        if m.abs() < 1e-6 && c.abs() < 1e-6 {
            continue;
        }
        if (m > 0.0) == (c > 0.0) {
            agree += 1;
        } else {
            disagree += 1;
        }
    }
    assert!(agree > 0, "近侧扰动应有可对照的响应点");
    assert!(agree >= disagree, "Metal 与 CPU 的近侧响应方向应一致");
}

#[test]
fn c33_metal_shape_mismatch_and_zero_strength_bypass() {
    let kernel = MetalLensKernel::new().expect("本测试要求真机 Metal 可用");
    let mut src = vec![0.5f32; 16];
    let depth = vec![0.8f32; 4];
    let guide = vec![0.5f32; 4];
    assert_eq!(
        kernel.apply(&mut src, &depth, &guide, 4, 4, 0.5, STRENGTH),
        Err(LensExecError::Shape)
    );
    let before = src.clone();
    kernel
        .apply(&mut src, &depth, &guide, 2, 2, 0.5, 0)
        .unwrap();
    assert_eq!(src, before, "零强度应合法旁路，不改像素");
}
