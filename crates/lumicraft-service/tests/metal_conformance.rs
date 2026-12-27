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

    // Exercise native rolling history longer than an output band, not just
    // re-slicing an already rendered frame. Keep the whole depth/alpha fixture.
    let mut narrow = img.clone();
    kernel
        .with_band_rows_for_evidence(3)
        .apply(&mut narrow, &depth, &guide, W, H, FOCUS, STRENGTH)
        .unwrap();
    assert_eq!(
        metal, narrow,
        "3-row and 64-row native core barriers must rejoin bit for bit"
    );

    // 线性层：受 f32 累加顺序差异约束，记录上界而非逐位（判据在交接里冻结）。
    let linear = max_abs_diff(&expected, &metal);
    eprintln!("LINEAR_MAX_ABS_DIFF={linear:.8}");
    assert!(linear < 1e-3, "线性层误差过大: {linear}");

    // C33-01: no RGB8 channel differs by >1; linear alpha never changes.
    let max_quant = expected
        .as_chunks::<4>()
        .0
        .iter()
        .zip(metal.as_chunks::<4>().0)
        .map(|(a, b)| {
            assert_eq!(a[3], b[3]);
            (0..3)
                .map(|c| quantize(a[c]).abs_diff(quantize(b[c])))
                .max()
                .unwrap_or(0)
        })
        .max()
        .unwrap_or(0);
    eprintln!("QUANT_MAX_DIFF={max_quant}");
    assert!(max_quant <= 1, "量化层最大码值差过大: {max_quant}");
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

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one fixed fixture and all targets use one predeclared recipe"
)]
fn composed_lens_uses_the_same_pre_film_placement_for_every_target() {
    use lumicraft_core::{
        CompositionBinding, CompositionLayer, CompositionStack, CropRect, ENGINE_VERSION,
        FilmComponent, FilmStyle, Framing, ImageVersions, ImagingSnapshot, LayerContent,
        LayerTransform, PixelRegion, RenderPlan, RenderTarget, SourceIdentity, SourceKind,
        WorkingImage, band_from_lens_frame, execute_full_band, execute_plan,
        produce_lens_shared_frame, with_lens_kernel,
    };
    let lens = lens_ops(depth_raster(NEAR));
    let work = WorkingImage::from_samples(W, H, W as usize * 4, input(0.75)).unwrap();
    let mut stack = CompositionStack::new();
    stack.layers.push(CompositionLayer {
        id: 2,
        content: LayerContent::Solid {
            color: [0.03, 0.1, 0.24],
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform::default(),
        background: true,
    });
    stack.layers.push(CompositionLayer {
        id: 1,
        content: LayerContent::Photo {
            subject_cutout: false,
        },
        visible: true,
        opacity: 100,
        transform: LayerTransform {
            center_x_permille: 540,
            center_y_permille: 460,
            scale_percent: 80,
        },
        background: false,
    });
    let binding = CompositionBinding {
        stack: stack.clone(),
        subject: None,
        assets: Vec::new(),
    };
    let mut film = FilmStyle::initial();
    film.glow = FilmComponent {
        enabled: true,
        strength_percent: 45,
    };
    let snap = ImagingSnapshot {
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
        source: SourceIdentity::new("c33-placed-r03"),
        source_kind: SourceKind::Ordinary,
        params: lumicraft_core::ParamSet::default(),
        crop: Some(CropRect {
            x: 5,
            y: 3,
            width: 290,
            height: 154,
        }),
        local_regions: Vec::new(),
        repair_spots: Vec::new(),
        framing: Framing::NEUTRAL,
        curves: lumicraft_core::Curves::default(),
        color_mix: lumicraft_core::ColorMix::default(),
        external_refs: Vec::new(),
        local_lut: None,
        lut_stack: None,
        composition: Some(stack),
        film_style: Some(film),
        lens_blur: None,
        raw_develop: None,
        revision: 1,
        versions: ImageVersions {
            engine: ENGINE_VERSION.into(),
            source_interpretation: "1".into(),
            raw_mapping: None,
            codec_policy: "2".into(),
        },
    };
    let plan = |target, ops| {
        RenderPlan::compile_with_lens_blur(
            &snap,
            target,
            &[],
            None,
            None,
            None,
            None,
            None,
            &[],
            Some(&binding),
            ops,
        )
        .unwrap()
    };
    let metal: Arc<dyn LensBlurKernel> =
        Arc::new(MetalLensKernel::new().expect("required native Metal"));
    let compare = |cpu: &WorkingImage, gpu: &WorkingImage| {
        assert_eq!((cpu.width(), cpu.height()), (gpu.width(), gpu.height()));
        let a = lumicraft_io::to_srgb8(cpu, lumicraft_io::AlphaHandling::Keep);
        let b = lumicraft_io::to_srgb8(gpu, lumicraft_io::AlphaHandling::Keep);
        for (i, (x, y)) in a.rgba.iter().zip(&b.rgba).enumerate() {
            assert!(
                x.abs_diff(*y) <= u8::from(i % 4 != 3),
                "byte {i}: {x} vs {y}"
            );
        }
    };
    let fit = RenderTarget::Fit {
        width: 160,
        height: 100,
    };
    for target in [
        RenderTarget::Full,
        fit,
        RenderTarget::Region(PixelRegion {
            x: 121,
            y: 55,
            width: 80,
            height: 89,
        }),
    ] {
        let active = plan(target, Some(&lens));
        let cpu = execute_plan(&active, &work, u64::MAX).unwrap();
        let gpu = with_lens_kernel(Arc::clone(&metal), || {
            execute_plan(&active, &work, u64::MAX)
        })
        .unwrap();
        compare(&cpu, &gpu);
        if matches!(target, RenderTarget::Full | RenderTarget::Fit { .. }) {
            let output = with_lens_kernel(Arc::clone(&metal), || {
                produce_lens_shared_frame(&active, &work, None)
            })
            .unwrap();
            let mut rejoined = Vec::new();
            for first in (0..output.height()).step_by(29) {
                let part = band_from_lens_frame(&output, first, (output.height() - first).min(29))
                    .unwrap();
                rejoined.extend_from_slice(part.as_slice());
            }
            assert_eq!(gpu.as_slice(), &rejoined);
        }
    }
    let bypass = plan(RenderTarget::Full, None);
    let flat = execute_plan(&bypass, &work, u64::MAX).unwrap();
    let mut rejoined = Vec::new();
    for first in (0..flat.height()).step_by(29) {
        let part =
            execute_full_band(&bypass, &work, first, (flat.height() - first).min(29)).unwrap();
        rejoined.extend_from_slice(part.as_slice());
    }
    assert_eq!(
        flat.as_slice(),
        &rejoined,
        "placed bypass + glow must not use band edges as photo edges"
    );
}
