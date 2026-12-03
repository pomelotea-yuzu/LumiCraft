//! 邻域步骤的源块几何与滑动窗原语（设计 §4）。
//!
//! 邻域在方向校正后的**未裁剪源网格**上执行：块核心以 `(0,0)` 对齐、`256×128`，
//! 输入含各活跃步骤半径之和的 halo（全开 46），逐阶段只向中心核心交付。
//! 窗口用 `f64` 列累计维护乘 alpha 的分子与分母，不逐像素扫描方窗；
//! 源边按实际存在的样本截窗，全透明样本不提供颜色，零权重和输出 0。

use crate::exec::ExecError;
use crate::grid::PixelRegion;
use crate::work::{SAMPLES_PER_PIXEL, WorkingImage};

/// 源块核心宽度。
pub const BLOCK_WIDTH: u32 = 256;
/// 源块核心高度。
pub const BLOCK_HEIGHT: u32 = 128;
/// 去雾 32 + 清晰度 12 + 纹理 2：全开时块输入的单边 halo。
pub const HALO_MAX: u32 = 46;
/// 去雾的窗口半径。
pub const DEHAZE_RADIUS: u32 = 32;
/// 清晰度的最大窗口半径（`B_2` 与 `B_12` 并行，取较大者进 halo）。
pub const CLARITY_RADIUS: u32 = 12;
/// 纹理的窗口半径。
pub const TEXTURE_RADIUS: u32 = 2;

/// 源块核心网格：与源原点对齐的块，裁到源边界；末行／列可能不满。
#[must_use]
pub fn block_cores(bounds: (u32, u32)) -> Vec<PixelRegion> {
    let mut cores = Vec::new();
    let mut y = 0;
    while y < bounds.1 {
        let height = BLOCK_HEIGHT.min(bounds.1 - y);
        let mut x = 0;
        while x < bounds.0 {
            let width = BLOCK_WIDTH.min(bounds.0 - x);
            cores.push(PixelRegion {
                x,
                y,
                width,
                height,
            });
            x += width;
        }
        y += height;
    }
    cores
}

/// 核心区的邻域输入区：四周加 `halo` 后裁到源边界（源边自然截窗）。
#[must_use]
pub fn padded_region(core: PixelRegion, halo: u32, bounds: (u32, u32)) -> PixelRegion {
    let x0 = core.x.saturating_sub(halo);
    let y0 = core.y.saturating_sub(halo);
    let x1 = core
        .x
        .saturating_add(core.width)
        .saturating_add(halo)
        .min(bounds.0);
    let y1 = core
        .y
        .saturating_add(core.height)
        .saturating_add(halo)
        .min(bounds.1);
    PixelRegion {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}

/// 第 `index` 个邻域阶段的输入有效区：核心加**余下步骤**半径之和，再裁到源边。
///
/// 阶段按 `radii` 顺序执行，每完成一步就缩小一次有效区；到最后一个阶段时只剩
/// 核心加自己的半径，因此 halo 总量恰为各半径之和。
#[must_use]
pub fn stage_input_region(
    core: PixelRegion,
    radii: &[u32],
    index: usize,
    bounds: (u32, u32),
) -> PixelRegion {
    let remaining: u32 = radii[index.min(radii.len())..].iter().sum();
    padded_region(core, remaining, bounds)
}

/// 单块源块管线的 scratch 峰值（字节）：无邻域阶段时不分配（返回 0）。
///
/// 全开时是两块最大 halo 的 `RGBAf32`（`348×220×16` 各 1,224,960 B，
/// 复用为输入／输出）加上清晰度两个半径并行的 f64 列累计。
#[must_use]
pub fn block_scratch_bytes(radii: &[u32]) -> u64 {
    if radii.is_empty() {
        return 0;
    }
    let halo: u64 = radii.iter().map(|r| u64::from(*r)).sum();
    let padded_w = u64::from(BLOCK_WIDTH) + 2 * halo;
    let padded_h = u64::from(BLOCK_HEIGHT) + 2 * halo;
    let pixels = padded_w * padded_h;
    pixels * 16 * 2 + padded_w * 16 * 2
}

/// 对源坐标矩形 `input` 求半径 `radius` 的 **alpha 加权方窗平均**，只写 `core` 区。
///
/// `input` 应是 [`padded_region`] 的结果：窗口不越过 `input`，源边因此按实际
/// 存在的样本截窗。`select` 从像素取被平滑的标量（如 `Y` 或最小通道）。
///
/// # Errors
///
/// 坐标或尺寸换算溢出。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_arithmetic,
    reason = "窗口坐标已由调用方裁进源边界；中间量用 f64，落回 f32 的值域由工作图约定限制"
)]
pub fn box_mean_core(
    image: &WorkingImage,
    input: PixelRegion,
    core: PixelRegion,
    radius: u32,
    select: impl Fn([f32; 4]) -> f32,
) -> Result<Vec<f32>, ExecError> {
    let input_left = i64::from(input.x);
    let input_top = i64::from(input.y);
    let input_right = input_left + i64::from(input.width);
    let input_bottom = input_top + i64::from(input.height);
    let core_left = i64::from(core.x);
    let core_top = i64::from(core.y);
    let core_w = usize::try_from(core.width).map_err(|_| ExecError::Overflow)?;
    let core_h = usize::try_from(core.height).map_err(|_| ExecError::Overflow)?;
    let input_w = usize::try_from(input.width).map_err(|_| ExecError::Overflow)?;
    let r = i64::from(radius);

    let mut out = vec![0f32; core_w * core_h];
    let mut col_value = vec![0f64; input_w];
    let mut col_weight = vec![0f64; input_w];

    // 当前核心行在源行坐标上的纵窗
    let first_lo = (core_top - r).max(input_top);
    let first_hi = (core_top + r).min(input_bottom - 1);
    for sy in first_lo..=first_hi {
        accumulate_row(
            image,
            input,
            sy as usize,
            1.0,
            &select,
            &mut col_value,
            &mut col_weight,
        );
    }

    for oy in 0..core_h {
        let abs_y = core_top + i64::try_from(oy).map_err(|_| ExecError::Overflow)?;
        // 该核心行的横窗初值
        let mut sum_value = 0f64;
        let mut sum_weight = 0f64;
        let lo = (core_left - r).max(input_left);
        let hi = (core_left + r).min(input_right - 1);
        for sx in lo..=hi {
            let index = (sx - input_left) as usize;
            sum_value += col_value[index];
            sum_weight += col_weight[index];
        }
        for ox in 0..core_w {
            out[oy * core_w + ox] = if sum_weight > 0.0 {
                (sum_value / sum_weight) as f32
            } else {
                0.0
            };
            // 横窗滑到下一列：加右沿、减左沿
            let ox_i64 = i64::try_from(ox).map_err(|_| ExecError::Overflow)?;
            let add = core_left + ox_i64 + r + 1;
            let remove = core_left + ox_i64 - r;
            if add < input_right {
                let index = (add - input_left) as usize;
                sum_value += col_value[index];
                sum_weight += col_weight[index];
            }
            if remove >= input_left {
                let index = (remove - input_left) as usize;
                sum_value -= col_value[index];
                sum_weight -= col_weight[index];
            }
        }
        // 纵窗滑到下一核心行：加下沿、减上沿
        let next = abs_y + 1;
        let add_row = next + r;
        let remove_row = next - r - 1;
        if add_row < input_bottom {
            accumulate_row(
                image,
                input,
                add_row as usize,
                1.0,
                &select,
                &mut col_value,
                &mut col_weight,
            );
        }
        if remove_row >= input_top {
            accumulate_row(
                image,
                input,
                remove_row as usize,
                -1.0,
                &select,
                &mut col_value,
                &mut col_weight,
            );
        }
    }
    Ok(out)
}

/// 把源行 `sy` 的乘 alpha 标量与 alpha 本身加进（或移出）列累计。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::float_arithmetic,
    reason = "列累计的中间量用 f64；行的加入与移除使用同一算法，减法可逐位抵消"
)]
fn accumulate_row(
    image: &WorkingImage,
    input: PixelRegion,
    sy: usize,
    sign: f64,
    select: &impl Fn([f32; 4]) -> f32,
    col_value: &mut [f64],
    col_weight: &mut [f64],
) {
    let base = sy * image.stride() + input.x as usize * SAMPLES_PER_PIXEL;
    for (col, (value, weight)) in col_value.iter_mut().zip(col_weight.iter_mut()).enumerate() {
        let i = base + col * SAMPLES_PER_PIXEL;
        let s = &image.as_slice()[i..i + SAMPLES_PER_PIXEL];
        let alpha = f64::from(s[3]);
        *value += sign * f64::from(select([s[0], s[1], s[2], s[3]])) * alpha;
        *weight += sign * alpha;
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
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

    fn min_channel(px: [f32; 4]) -> f32 {
        px[0].min(px[1]).min(px[2])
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
        let radii = [DEHAZE_RADIUS, CLARITY_RADIUS, TEXTURE_RADIUS];
        let input0 = stage_input_region(core, &radii, 0, bounds);
        assert_eq!(
            (input0.width, input0.height),
            (BLOCK_WIDTH + 2 * HALO_MAX, BLOCK_HEIGHT + 2 * HALO_MAX)
        );
        let input1 = stage_input_region(core, &radii, 1, bounds);
        let rest = CLARITY_RADIUS + TEXTURE_RADIUS;
        assert_eq!(
            (input1.width, input1.height),
            (BLOCK_WIDTH + 2 * rest, BLOCK_HEIGHT + 2 * rest)
        );
        let input2 = stage_input_region(core, &radii, 2, bounds);
        assert_eq!(
            (input2.width, input2.height),
            (
                BLOCK_WIDTH + 2 * TEXTURE_RADIUS,
                BLOCK_HEIGHT + 2 * TEXTURE_RADIUS
            )
        );
        // 收缩只去掉外向 halo，核心始终完整
        for region in [input0, input1, input2] {
            assert!(region.x <= core.x && region.y <= core.y);
            assert!(region.x + region.width >= core.x + core.width);
            assert!(region.y + region.height >= core.y + core.height);
        }
    }

    #[test]
    fn block_scratch_is_absent_without_stages_and_bounded_when_all_on() {
        assert_eq!(
            block_scratch_bytes(&[]),
            0,
            "无质感路径不得预留邻域 scratch"
        );
        let all = [DEHAZE_RADIUS, CLARITY_RADIUS, TEXTURE_RADIUS];
        assert_eq!(all.iter().sum::<u32>(), HALO_MAX);
        let peak = block_scratch_bytes(&all);
        assert!(peak <= 4 * 1024 * 1024, "源块峰值 {peak} 超 4 MiB");
        // 两块 348×220 RGBAf32 加清晰度并行两列累计
        assert_eq!(peak, 2_449_920 + 11_136);
        println!("source block peak (halo {HALO_MAX}): {peak} B");
    }
}
