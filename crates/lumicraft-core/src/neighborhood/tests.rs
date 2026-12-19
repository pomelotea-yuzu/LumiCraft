#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    clippy::float_cmp
)]

use super::*;

/// alpha 含 0、1/65535、0.5、1；右下角整块全透明。
fn pattern_image(width: u32, height: u32) -> WorkingImage {
    let mut image = WorkingImage::zeros(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            let transparent = x >= width - 10 && y >= height - 10;
            let alpha = if transparent {
                0.0
            } else {
                match (x + y) % 5 {
                    0 => 1.0 / 65535.0,
                    1 => 0.5,
                    2 => 0.0,
                    _ => 1.0,
                }
            };
            let red = 0.05 + 0.9 * f64::from(x) / f64::from(width - 1);
            let green = 0.1 + 0.8 * f64::from(y) / f64::from(height - 1);
            let blue = 0.5 * red + 0.25 * green;
            image.set_pixel(x, y, [red as f32, green as f32, blue as f32, alpha]);
        }
    }
    image.normalize_fully_transparent();
    image
}

/// 独立双精度参考：逐像素直接截窗求和。
fn direct_box_mean(image: &WorkingImage) -> (Vec<f64>, u32) {
    let (w, h) = (image.width(), image.height());
    let radius = 3u32;
    let r = i64::from(radius);
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..i64::from(h) {
        for x in 0..i64::from(w) {
            let (mut value, mut weight) = (0f64, 0f64);
            for sy in (y - r).max(0)..=(y + r).min(i64::from(h) - 1) {
                for sx in (x - r).max(0)..=(x + r).min(i64::from(w) - 1) {
                    let px = image.pixel(sx as u32, sy as u32).unwrap();
                    let alpha = f64::from(px[3]);
                    value += f64::from(min_channel(px)) * alpha;
                    weight += alpha;
                }
            }
            out.push(if weight > 0.0 { value / weight } else { 0.0 });
        }
    }
    (out, radius)
}

#[test]
fn block_cores_tile_the_source_and_halo_clips_at_edges() {
    let bounds = (800u32, 400u32);
    let cores = block_cores(bounds);
    assert_eq!(cores.len(), 16, "4×4 块；末行末列不满");
    let mut seen = vec![0u8; (bounds.0 * bounds.1) as usize];
    let mut area = 0u64;
    for core in &cores {
        area += u64::from(core.width) * u64::from(core.height);
        for y in core.y..core.y + core.height {
            for x in core.x..core.x + core.width {
                let index = (y * bounds.0 + x) as usize;
                assert_eq!(seen[index], 0, "块核心重叠在 ({x},{y})");
                seen[index] = 1;
            }
        }
    }
    assert_eq!(
        area,
        u64::from(bounds.0) * u64::from(bounds.1),
        "核心必须铺满源"
    );
    let first = padded_region(cores[0], HALO_MAX, bounds);
    assert_eq!((first.x, first.y), (0, 0));
    assert_eq!(
        (first.width, first.height),
        (BLOCK_WIDTH + HALO_MAX, BLOCK_HEIGHT + HALO_MAX),
        "左上块只缺左、上两侧 halo"
    );
    let middle = padded_region(cores[5], HALO_MAX, bounds);
    assert_eq!(
        (middle.x, middle.y),
        (BLOCK_WIDTH - HALO_MAX, BLOCK_HEIGHT - HALO_MAX)
    );
    assert_eq!(
        (middle.width, middle.height),
        (BLOCK_WIDTH + 2 * HALO_MAX, BLOCK_HEIGHT + 2 * HALO_MAX),
        "内部块四侧 halo 齐全"
    );
    let corner = padded_region(cores[15], HALO_MAX, bounds);
    assert_eq!(corner.x + corner.width, bounds.0);
    assert_eq!(corner.y + corner.height, bounds.1);
}

#[test]
fn box_mean_matches_direct_summation_across_block_boundaries_and_source_edges() {
    let (w, h) = (300u32, 140u32);
    let image = pattern_image(w, h);
    let (reference, radius) = direct_box_mean(&image);
    let mut stitched = vec![f32::NAN; (w * h) as usize];
    for core in block_cores((w, h)) {
        let input = padded_region(core, radius, (w, h));
        let got = box_mean_core(&image, input, core, radius, min_channel).unwrap();
        for row in 0..core.height {
            for col in 0..core.width {
                stitched[((core.y + row) * w + core.x + col) as usize] =
                    got[(row * core.width + col) as usize];
            }
        }
    }
    for (index, expected) in reference.iter().enumerate() {
        let got = f64::from(stitched[index]);
        // 工作值按 B06 的浮点误差判定（标量面落回 f32）
        assert!(
            (got - expected).abs() <= 3e-6 * expected.abs().max(1.0),
            "像素 {index} 块拼接 {got} vs 直接求和 {expected}"
        );
    }
    // 跨 256 边界（x=255/256）与源四角的窗口都被覆盖；全透明角零权重输出 0
    let corner = stitched[((h - 1) * w + (w - 1)) as usize];
    assert_eq!(corner, 0.0, "零权重和必须输出 0");
}

#[test]
fn stage_input_regions_shrink_by_each_active_radius() {
    let bounds = (800u32, 400u32);
    let core = PixelRegion {
        x: 256,
        y: 128,
        width: 256,
        height: 128,
    };
    let radii = [
        DENOISE_RADIUS,
        DEHAZE_RADIUS,
        CLARITY_RADIUS,
        TEXTURE_RADIUS,
        SHARPEN_RADIUS,
    ];
    let input0 = stage_input_region(core, &radii, 0, bounds);
    assert_eq!(
        (input0.width, input0.height),
        (BLOCK_WIDTH + 2 * HALO_MAX, BLOCK_HEIGHT + 2 * HALO_MAX)
    );
    let input1 = stage_input_region(core, &radii, 1, bounds);
    let rest = DEHAZE_RADIUS + CLARITY_RADIUS + TEXTURE_RADIUS + SHARPEN_RADIUS;
    assert_eq!(
        (input1.width, input1.height),
        (BLOCK_WIDTH + 2 * rest, BLOCK_HEIGHT + 2 * rest)
    );
    let input2 = stage_input_region(core, &radii, 2, bounds);
    let rest = CLARITY_RADIUS + TEXTURE_RADIUS + SHARPEN_RADIUS;
    assert_eq!(
        (input2.width, input2.height),
        (BLOCK_WIDTH + 2 * rest, BLOCK_HEIGHT + 2 * rest)
    );
    // 收缩只去掉外向 halo，核心始终完整
    for region in [input0, input1, input2] {
        assert!(region.x <= core.x && region.y <= core.y);
        assert!(region.x + region.width >= core.x + core.width);
        assert!(region.y + region.height >= core.y + core.height);
    }
}

#[test]
fn three_texture_scratch_total_stays_within_8_mib() {
    let radii = [
        DENOISE_RADIUS,
        DEHAZE_RADIUS,
        CLARITY_RADIUS,
        TEXTURE_RADIUS,
        SHARPEN_RADIUS,
    ];
    let block = block_scratch_bytes(&radii);
    // 单阶段标量面：去雾在核心+14 上求 V；清晰度两块在核心+2 上并行
    let dehaze_w = u64::from(BLOCK_WIDTH + 2 * (CLARITY_RADIUS + TEXTURE_RADIUS));
    let dehaze_h = u64::from(BLOCK_HEIGHT + 2 * (CLARITY_RADIUS + TEXTURE_RADIUS));
    let fine_w = u64::from(BLOCK_WIDTH + 2 * TEXTURE_RADIUS);
    let fine_h = u64::from(BLOCK_HEIGHT + 2 * TEXTURE_RADIUS);
    let scalar_peak = (dehaze_w * dehaze_h * 4).max(fine_w * fine_h * 4 * 2);
    let block_peak = block + scalar_peak;
    // Full 生产行带上限 4 MiB（服务按宽高 checked 分带），带内 sRGB8 与编码行缓冲另计
    let band_cap = 4 * 1024 * 1024u64;
    let srgb_band = 29 * 9000 * 4;
    let row_scratch = IDAT_SCRATCH;
    let total = block_peak + band_cap + srgb_band + row_scratch;
    assert!(block_peak <= 4 * 1024 * 1024, "源块峰值 {block_peak}");
    assert!(total <= 8 * 1024 * 1024, "调色 scratch 总量 {total}");
    println!(
        "texture scratch: block={block_peak} B, band={band_cap} B, srgb={srgb_band} B, total={total} B"
    );
}

/// IDAT 块与 PNG 行滤波的暂存上界。
const IDAT_SCRATCH: u64 = 64 * 1024 + 9000 * 4;

#[test]
fn block_scratch_is_absent_without_stages_and_bounded_when_all_on() {
    assert_eq!(
        block_scratch_bytes(&[]),
        0,
        "无质感路径不得预留邻域 scratch"
    );
    let all = [
        DENOISE_RADIUS,
        DEHAZE_RADIUS,
        CLARITY_RADIUS,
        TEXTURE_RADIUS,
        SHARPEN_RADIUS,
    ];
    assert_eq!(all.iter().sum::<u32>(), HALO_MAX);
    let peak = block_scratch_bytes(&all);
    assert!(peak <= 4 * 1024 * 1024, "源块峰值 {peak} 超 4 MiB");
    // 两块 354×226 RGBAf32（含复用的列累计面）
    assert_eq!(peak, 2_571_456);
    println!("source block peak (halo {HALO_MAX}): {peak} B");
}

fn cosine_image(width: u32, height: u32, period: f64) -> WorkingImage {
    let mut image = WorkingImage::zeros(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            let value = 0.35 + 0.08 * (std::f64::consts::TAU * f64::from(x) / period).cos();
            #[allow(clippy::cast_possible_truncation)]
            image.set_pixel(x, y, [value as f32, value as f32, value as f32, 1.0]);
        }
    }
    image
}

fn flat_image(width: u32, height: u32, value: f32) -> WorkingImage {
    let mut image = WorkingImage::zeros(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            image.set_pixel(x, y, [value, value, value, 1.0]);
        }
    }
    image
}

/// 噪声强度：平坦区相邻像素差的均方根。
fn noise_rms(pixels: &[[f32; 4]], width: u32, x0: u32, x1: u32, y0: u32, y1: u32) -> f64 {
    let mut sum = 0f64;
    let mut count = 0f64;
    for y in y0..y1 {
        for x in x0..x1 {
            let here = f64::from(pixels[(y * width + x) as usize][0]);
            let next = f64::from(pixels[(y * width + x + 1) as usize][0]);
            sum += (here - next) * (here - next);
            count += 1.0;
        }
    }
    (sum / count).sqrt()
}

/// 竖直边缘的峰谷差（锐化后应更大，且不出现亮暗双边）。
fn edge_overshoot(pixels: &[[f32; 4]], width: u32, edge: u32, y: u32) -> (f64, f64) {
    let left = f64::from(pixels[(y * width + edge - 2) as usize][0]);
    let dark = f64::from(pixels[(y * width + edge) as usize][0]);
    let bright = f64::from(pixels[(y * width + edge + 1) as usize][0]);
    let right = f64::from(pixels[(y * width + edge + 3) as usize][0]);
    (dark - left, bright - right)
}

#[test]
fn denoise_reduces_flat_area_noise_but_keeps_edges() {
    // 平坦区加确定性噪声，左侧放一道竖直边缘
    let (width, height) = (64u32, 32u32);
    let mut image = WorkingImage::zeros(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            let base = if x < 30 { 0.30 } else { 0.70 };
            let noise = ((x * 7 + y * 13) % 5) as f32 * 0.02 - 0.04;
            let value = base + noise;
            image.set_pixel(x, y, [value, value, value, 1.0]);
        }
    }
    let before = input_pixels(&image);
    let after = process_whole(
        &image,
        NeighborhoodOps {
            denoise: 0.8,
            ..Default::default()
        },
    );
    let flat_before = noise_rms(&before, width, 2, 28, 2, 30);
    let flat_after = noise_rms(&after, width, 2, 28, 2, 30);
    assert!(
        flat_after < flat_before,
        "平坦区噪点应减弱：{flat_before} → {flat_after}"
    );
    // 边缘仍要分明：降噪不得糊掉大反差
    let edge_before = f64::from(before[(10 * width + 30) as usize][0])
        - f64::from(before[(10 * width + 29) as usize][0]);
    let edge_after = f64::from(after[(10 * width + 30) as usize][0])
        - f64::from(after[(10 * width + 29) as usize][0]);
    assert!(edge_after > edge_before * 0.8, "边缘不得被抹平");
}

#[test]
fn sharpen_raises_detail_without_bright_dark_halos() {
    let (width, height) = (64u32, 32u32);
    let image = cosine_image(width, height, 8.0);
    let before = input_pixels(&image);
    let after = process_whole(
        &image,
        NeighborhoodOps {
            sharpen: 0.8,
            ..Default::default()
        },
    );
    // 细节增强：相邻像素差的均方根变大
    let detail_before = noise_rms(&before, width, 8, 56, 4, 28);
    let detail_after = noise_rms(&after, width, 8, 56, 4, 28);
    assert!(
        detail_after > detail_before,
        "锐化应提高细节对比：{detail_before} → {detail_after}"
    );
    // 不得出现亮暗双边：过冲与欠冲同号
    let (over, under) = edge_overshoot(&after, width, 16, 10);
    assert!(
        over.signum() == under.signum() || over.abs() < 1e-6 || under.abs() < 1e-6,
        "锐化不得同时产生亮边与暗边：{over} / {under}"
    );
    // 颜色不被改动：只调亮度，色度保持
    assert!(
        (after[10 * width as usize + 16][0] - after[10 * width as usize + 16][1]).abs() < 1e-6,
        "锐化只改亮度，不得引入色偏"
    );
}

#[test]
fn zero_quality_axes_leave_the_pixels_untouched() {
    let image = cosine_image(48, 24, 8.0);
    let before = input_pixels(&image);
    let after = process_whole(&image, NeighborhoodOps::default());
    assert_eq!(before, after, "两轴为零时不得改动任何像素");
}

#[test]
fn denoise_and_sharpen_are_independent() {
    let image = cosine_image(48, 24, 8.0);
    let before = input_pixels(&image);
    let only_denoise = process_whole(
        &image,
        NeighborhoodOps {
            denoise: 0.6,
            ..Default::default()
        },
    );
    let only_sharpen = process_whole(
        &image,
        NeighborhoodOps {
            sharpen: 0.6,
            ..Default::default()
        },
    );
    assert_ne!(before, only_denoise, "降噪单独生效");
    assert_ne!(before, only_sharpen, "锐化单独生效");
    assert_ne!(only_denoise, only_sharpen, "两轴响应方向不同");
    // 复位其中一轴只去掉该轴
    let denoise_only = NeighborhoodOps {
        denoise: 0.6,
        ..Default::default()
    };
    assert!(!denoise_only.is_identity());
    let reset = NeighborhoodOps {
        denoise: 0.0,
        sharpen: 0.0,
        ..Default::default()
    };
    assert!(reset.is_identity(), "两轴复位后回到中性");
}

fn process_whole(image: &WorkingImage, ops: NeighborhoodOps) -> Vec<[f32; 4]> {
    let core = PixelRegion {
        x: 0,
        y: 0,
        width: image.width(),
        height: image.height(),
    };
    process_core(
        image,
        core,
        &SourceStages {
            ops,
            repair: None,
            sampled: None,
            cancel: None,

            skin: None,
            makeup: None,
            portrait: None,
            features: None,
        },
        |_, _, _| {},
    )
    .unwrap()
}

/// D3 的 scratch 上界：随修补点数与目标临时量增长，且有界。
#[test]
fn the_source_scratch_bound_is_checked_and_bounded() {
    let ops = NeighborhoodOps {
        denoise: 1.0,
        sharpen: 1.0,
        ..Default::default()
    };
    let none = source_stage_scratch_bytes(ops, 0, 0).unwrap();
    let one = source_stage_scratch_bytes(ops, 1, 0).unwrap();
    let many = source_stage_scratch_bytes(ops, crate::repair::MAX_REPAIR_SPOTS, 0).unwrap();
    assert!(one > none, "有修补点才记决策表");
    assert!(many > one, "点越多表越大");
    assert!(
        many <= 4 * 1024 * 1024,
        "全开半径下源阶段 scratch 上界 {many} 过大"
    );
    // 目标侧的临时量由调用方给，按原样计入。
    assert_eq!(
        source_stage_scratch_bytes(ops, 1, 4096).unwrap(),
        one + 4096
    );
    // 决策表每条的记账字节不得小于实际类型大小（类型变大时要跟上）。
    assert!(
        DECISION_ENTRY_BYTES
            >= (core::mem::size_of::<crate::repair::RepairSpot>()
                + core::mem::size_of::<Option<crate::repair::RepairDecision>>())
                as u64,
        "决策表的记账字节必须覆盖实际类型"
    );
}

/// 最大配置（五个邻域阶段全开 ＋ 32 个修补点）的工作集上界。
#[test]
fn the_worst_case_source_working_set_stays_bounded() {
    let ops = NeighborhoodOps {
        dehaze: 1.0,
        clarity: 1.0,
        texture: 1.0,
        denoise: 1.0,
        sharpen: 1.0,
    };
    assert_eq!(ops.total_halo(), HALO_MAX);
    let scratch = source_stage_scratch_bytes(ops, crate::repair::MAX_REPAIR_SPOTS, 0).unwrap();
    // 两块 354×226 RGBAf32 ＋ 核心输出 ＋ 列累计 ＋ 决策表与评分暂存。
    assert!(
        scratch <= 4 * 1024 * 1024,
        "最大配置源阶段 scratch {scratch} 超出 4 MiB"
    );
    println!("worst-case source scratch (halo {HALO_MAX}, 32 spots): {scratch} B");
}

/// 中止检查：块之间与修补候选之间都能停手。
#[test]
fn a_cancelled_source_stage_stops_before_producing_pixels() {
    let image = cosine_image(48, 24, 8.0);
    let core = PixelRegion {
        x: 0,
        y: 0,
        width: 48,
        height: 24,
    };
    let cancel = || true;
    let stages = SourceStages {
        ops: NeighborhoodOps {
            denoise: 0.5,
            ..Default::default()
        },
        repair: None,
        sampled: None,
        cancel: Some(&cancel),

        skin: None,
        makeup: None,
        portrait: None,
        features: None,
    };
    let error = process_core(&image, core, &stages, |_, _, _| {}).unwrap_err();
    assert!(matches!(error, ExecError::Cancelled), "块之间必须可中止");

    // 候选之间同样可中止：被叫停时该点按"无供体"旁路。
    let spot = crate::repair::RepairSpot {
        id: 1,
        center: crate::document::GradientEnd { x: 8.5, y: 6.5 },
        radius: 6,
    };
    let resolver = crate::repair::RepairResolver::new(&image, &[spot]).with_cancel(&cancel);
    assert!(resolver.is_cancelled());
    assert_eq!(
        resolver.decision(&spot, &|_, _, _| {}),
        None,
        "停手时不得评分"
    );
}

/// 决策表在一次执行内复用：同一份配置下反复查询拿到同一份供体。
#[test]
fn the_decision_table_is_shared_across_blocks_and_bands() {
    let image = cosine_image(48, 24, 8.0);
    let spot = crate::repair::RepairSpot {
        id: 7,
        center: crate::document::GradientEnd { x: 8.5, y: 6.5 },
        radius: 6,
    };
    let resolver = crate::repair::RepairResolver::new(&image, &[spot]);
    let first = resolver.decision(&spot, &|_, _, _| {});
    let second = resolver.decision(&spot, &|_, _, _| {});
    assert_eq!(first, second, "同一执行内决策必须一致");
}

fn input_pixels(image: &WorkingImage) -> Vec<[f32; 4]> {
    let mut pixels = Vec::with_capacity(area(PixelRegion {
        x: 0,
        y: 0,
        width: image.width(),
        height: image.height(),
    }));
    for y in 0..image.height() {
        for x in 0..image.width() {
            pixels.push(image.pixel(x, y).unwrap());
        }
    }
    pixels
}

fn peak_to_valley(pixels: &[[f32; 4]], x0: u32, x1: u32) -> f64 {
    let mut min = f64::INFINITY;
    let mut max = f64::NEG_INFINITY;
    for x in x0..x1 {
        let value = f64::from(luma(pixels[x as usize]));
        min = min.min(value);
        max = max.max(value);
    }
    max - min
}

fn scale_delta(image: &WorkingImage, ops: NeighborhoodOps, x0: u32, x1: u32) -> f64 {
    let base = peak_to_valley(&input_pixels(image), x0, x1);
    let out = process_whole(image, ops);
    peak_to_valley(&out, x0, x1) - base
}

#[test]
fn identity_ops_reproduce_the_source_without_stages() {
    let image = pattern_image(40, 20);
    let out = process_whole(&image, NeighborhoodOps::default());
    for y in 0..20u32 {
        for x in 0..40u32 {
            assert_eq!(
                out[(y * 40 + x) as usize],
                image.pixel(x, y).unwrap(),
                "({x},{y}) 默认不得改动像素"
            );
        }
    }
    assert_eq!(NeighborhoodOps::default().radii(), Vec::<u32>::new());
    assert_eq!(NeighborhoodOps::default().total_halo(), 0);
}

fn flat_window_stays_flat(ops_list: [NeighborhoodOps; 2]) {
    let flat = flat_image(400, 8, 0.4);
    for ops in ops_list {
        let out = process_whole(&flat, ops);
        for px in &out {
            assert!(
                (f64::from(px[0]) - 0.4).abs() <= 1e-6,
                "平坦窗被改动: {px:?}"
            );
        }
    }
}

#[test]
fn texture_separates_fine_scale_and_flat_windows() {
    let (width, height) = (400u32, 8u32);
    let (x0, x1) = (120u32, 152u32);
    let fine_image = cosine_image(width, height, 4.0);
    let coarse_image = cosine_image(width, height, 32.0);
    let texture_plus = scale_delta(
        &fine_image,
        NeighborhoodOps {
            texture: 0.5,
            ..NeighborhoodOps::default()
        },
        x0,
        x1,
    );
    let texture_minus = scale_delta(
        &fine_image,
        NeighborhoodOps {
            texture: -0.5,
            ..NeighborhoodOps::default()
        },
        x0,
        x1,
    );
    assert!(
        texture_plus * texture_minus < 0.0,
        "4 px 纹理 ±.5 必须反向: {texture_plus} {texture_minus}"
    );
    let texture_coarse = scale_delta(
        &coarse_image,
        NeighborhoodOps {
            texture: 0.5,
            ..NeighborhoodOps::default()
        },
        x0,
        x1,
    );
    assert!(
        texture_plus.abs() >= 2.0 * texture_coarse.abs(),
        "纹理 4px {} vs 32px {}",
        texture_plus.abs(),
        texture_coarse.abs()
    );
    flat_window_stays_flat([
        NeighborhoodOps {
            texture: 0.5,
            ..NeighborhoodOps::default()
        },
        NeighborhoodOps {
            texture: -0.5,
            ..NeighborhoodOps::default()
        },
    ]);
}

#[test]
fn clarity_separates_coarse_scale_and_flat_windows() {
    let (width, height) = (400u32, 8u32);
    let (x0, x1) = (120u32, 152u32);
    let fine_image = cosine_image(width, height, 4.0);
    let coarse_image = cosine_image(width, height, 32.0);
    let clarity_plus = scale_delta(
        &coarse_image,
        NeighborhoodOps {
            clarity: 0.5,
            ..NeighborhoodOps::default()
        },
        x0,
        x1,
    );
    let clarity_minus = scale_delta(
        &coarse_image,
        NeighborhoodOps {
            clarity: -0.5,
            ..NeighborhoodOps::default()
        },
        x0,
        x1,
    );
    assert!(
        clarity_plus * clarity_minus < 0.0,
        "32 px 清晰度 ±.5 必须反向: {clarity_plus} {clarity_minus}"
    );
    let clarity_fine = scale_delta(
        &fine_image,
        NeighborhoodOps {
            clarity: 0.5,
            ..NeighborhoodOps::default()
        },
        x0,
        x1,
    );
    assert!(
        clarity_plus.abs() >= 2.0 * clarity_fine.abs(),
        "清晰度 32px {} vs 4px {}",
        clarity_plus.abs(),
        clarity_fine.abs()
    );
    flat_window_stays_flat([
        NeighborhoodOps {
            clarity: 0.5,
            ..NeighborhoodOps::default()
        },
        NeighborhoodOps {
            clarity: -0.5,
            ..NeighborhoodOps::default()
        },
    ]);
}

#[test]
fn dehaze_moves_haze_and_protects_black() {
    let haze = flat_image(64, 64, 0.55);
    for amount in [0.5f32, -0.5] {
        let out = process_whole(
            &haze,
            NeighborhoodOps {
                dehaze: amount,
                ..NeighborhoodOps::default()
            },
        );
        let delta = f64::from(luma(out[0])) - 0.55;
        if amount > 0.0 {
            assert!(delta <= -0.02, "正向去雾应压暗雾幕: {delta}");
        } else {
            assert!(delta >= 0.02, "负向去雾应提亮雾幕: {delta}");
        }
    }
    let black = flat_image(32, 32, 0.01);
    for amount in [0.5f32, -0.5] {
        let out = process_whole(
            &black,
            NeighborhoodOps {
                dehaze: amount,
                ..NeighborhoodOps::default()
            },
        );
        for px in &out {
            assert!(
                (f64::from(luma(*px)) - 0.01).abs() <= 1e-6,
                "黑保护窗被改动: {px:?}"
            );
        }
    }
}

/// 独立双精度参考：纹理单项，直接截窗求 Y 的半径 2 均值。
fn texture_reference(image: &WorkingImage, amount: f32) -> Vec<[f64; 4]> {
    let (w, h) = (image.width(), image.height());
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..i64::from(h) {
        for x in 0..i64::from(w) {
            let center = image.pixel(x as u32, y as u32).unwrap();
            let (mut value, mut weight) = (0f64, 0f64);
            for sy in (y - 2).max(0)..=(y + 2).min(i64::from(h) - 1) {
                for sx in (x - 2).max(0)..=(x + 2).min(i64::from(w) - 1) {
                    let px = image.pixel(sx as u32, sy as u32).unwrap();
                    let alpha = f64::from(px[3]);
                    value += f64::from(luma(px)) * alpha;
                    weight += alpha;
                }
            }
            let fine = if weight > 0.0 { value / weight } else { 0.0 };
            let delta = 0.45 * f64::from(amount) * (f64::from(luma(center)) - fine);
            let alpha = f64::from(center[3]);
            let rgb = [
                f64::from(center[0]) + delta,
                f64::from(center[1]) + delta,
                f64::from(center[2]) + delta,
            ];
            out.push(if alpha == 0.0 {
                [0.0; 4]
            } else {
                [rgb[0], rgb[1], rgb[2], alpha]
            });
        }
    }
    out
}

#[test]
fn neighborhood_edges_match_independent_truncated_sums_with_alpha() {
    let (w, h) = (300u32, 40u32);
    let image = pattern_image(w, h);
    let ops = NeighborhoodOps {
        texture: 0.5,
        ..NeighborhoodOps::default()
    };
    let reference = texture_reference(&image, 0.5);
    // 逐块处理并拼接：块交界（x=255/256）与源四边都必须与直接截窗求和一致
    let mut stitched = vec![[f32::NAN; 4]; (w * h) as usize];
    for core in block_cores((w, h)) {
        let got = process_core(
            &image,
            core,
            &SourceStages {
                ops,
                repair: None,
                sampled: None,
                cancel: None,

                skin: None,
                makeup: None,
                portrait: None,
                features: None,
            },
            |_, _, _| {},
        )
        .unwrap();
        for row in 0..core.height {
            for col in 0..core.width {
                stitched[((core.y + row) * w + core.x + col) as usize] =
                    got[(row * core.width + col) as usize];
            }
        }
    }
    for (index, expected) in reference.iter().enumerate() {
        for channel in 0..4 {
            let got = f64::from(stitched[index][channel]);
            assert!(
                (got - expected[channel]).abs() <= 3e-6 * expected[channel].abs().max(1.0),
                "像素 {index} ch{channel} 块拼接 {got} vs 直接求和 {}",
                expected[channel]
            );
        }
        let source = image.pixel(index as u32 % w, index as u32 / w).unwrap();
        assert_eq!(stitched[index][3], source[3]);
        if source[3] == 0.0 {
            assert_eq!(stitched[index], [0.0; 4], "A=0 不得染上颜色");
        }
    }
}

#[test]
fn neighborhood_axes_are_distinct_and_individually_removable() {
    let image = cosine_image(64, 32, 8.0);
    let base = process_whole(&image, NeighborhoodOps::default());
    let dehaze = process_whole(
        &image,
        NeighborhoodOps {
            dehaze: 0.4,
            ..NeighborhoodOps::default()
        },
    );
    let clarity = process_whole(
        &image,
        NeighborhoodOps {
            clarity: 0.4,
            ..NeighborhoodOps::default()
        },
    );
    let texture = process_whole(
        &image,
        NeighborhoodOps {
            texture: 0.4,
            ..NeighborhoodOps::default()
        },
    );
    let combo = process_whole(
        &image,
        NeighborhoodOps {
            dehaze: 0.4,
            clarity: 0.4,
            texture: 0.4,

            denoise: 0.0,
            sharpen: 0.0,
        },
    );
    let same = |a: &[[f32; 4]], b: &[[f32; 4]]| a.iter().zip(b).all(|(p, q)| p == q);
    assert!(!same(&base, &dehaze));
    assert!(!same(&base, &clarity));
    assert!(!same(&base, &texture));
    assert!(!same(&dehaze, &clarity));
    assert!(!same(&dehaze, &texture));
    assert!(!same(&clarity, &texture));
    // 组合撤去任一轴都与组合不同：三项都在贡献
    for (axis, removed) in [
        (
            "dehaze",
            NeighborhoodOps {
                dehaze: 0.0,
                clarity: 0.4,
                texture: 0.4,

                denoise: 0.0,
                sharpen: 0.0,
            },
        ),
        (
            "clarity",
            NeighborhoodOps {
                dehaze: 0.4,
                denoise: 0.0,
                sharpen: 0.0,
                clarity: 0.0,
                texture: 0.4,
            },
        ),
        (
            "texture",
            NeighborhoodOps {
                dehaze: 0.4,
                denoise: 0.0,
                sharpen: 0.0,
                clarity: 0.4,
                texture: 0.0,
            },
        ),
    ] {
        let out = process_whole(&image, removed);
        assert!(!same(&combo, &out), "撤去 {axis} 应与三项组合不同");
    }
}

/// 2px 棋盘 pattern（模拟传感器/demosaic 残留）的奇偶像差。
fn checker_amplitude(pixels: &[[f32; 4]], w: u32) -> f64 {
    let mut even = 0f64;
    let mut odd = 0f64;
    let (mut ne, mut no) = (0usize, 0usize);
    for (index, px) in pixels.iter().enumerate() {
        let x = index % w as usize;
        let y = index / w as usize;
        if (x + y).is_multiple_of(2) {
            even += f64::from(px[0]);
            ne += 1;
        } else {
            odd += f64::from(px[0]);
            no += 1;
        }
    }
    even / ne as f64 - odd / no as f64
}

#[test]
fn clarity_checker_pattern_response() {
    // 平滑背景 + 2px 棋盘小图案（模拟传感器残留）：清晰度是中尺度对比，
    // 不应放大这类最细尺度的 pattern（UI01 真机发现的网格伪影）。
    let (width, height) = (256u32, 128u32);
    for amplitude in [0.005f32, 0.01, 0.02] {
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let base = 0.5;
                let pattern = if (x + y).is_multiple_of(2) {
                    amplitude
                } else {
                    -amplitude
                };
                let v = base + pattern;
                image.set_pixel(x, y, [v, v, v, 1.0]);
            }
        }
        let input_amp = checker_amplitude(&input_pixels(&image), width);
        let out = process_whole(
            &image,
            NeighborhoodOps {
                clarity: 0.4,
                ..Default::default()
            },
        );
        let out_amp = checker_amplitude(&out, width);
        println!(
            "checker {amplitude}: in={input_amp:.5} out={out_amp:.5} ratio={:.2}",
            out_amp / input_amp
        );
    }
}

#[test]
fn clarity_noise_band_response() {
    // 平滑背景 + 确定性伪随机细噪声：测 clarity 输出的细尺度能量变化
    let (width, height) = (256u32, 128u32);
    let mut seed = 0x9E37_79B9u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 1000) as f64 / 1000.0 - 0.5
    };
    let mut image = WorkingImage::zeros(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            let v = 0.5 + 0.008 * next();
            image.set_pixel(x, y, [v as f32, v as f32, v as f32, 1.0]);
        }
    }
    let out = process_whole(
        &image,
        NeighborhoodOps {
            clarity: 0.4,
            ..Default::default()
        },
    );
    // 细尺度能量：像素与其右邻的差的均方
    let fine_energy = |pixels: &[[f32; 4]]| -> f64 {
        let mut acc = 0f64;
        let mut n = 0usize;
        for index in 0..pixels.len() {
            let x = index % width as usize;
            if x + 1 >= width as usize {
                continue;
            }
            let d = f64::from(pixels[index][0] - pixels[index + 1][0]);
            acc += d * d;
            n += 1;
        }
        (acc / n as f64).sqrt()
    };
    let in_e = fine_energy(&input_pixels(&image));
    let out_e = fine_energy(&out);
    println!(
        "noise: fine-energy in={in_e:.6} out={out_e:.6} ratio={:.3}",
        out_e / in_e
    );
}
