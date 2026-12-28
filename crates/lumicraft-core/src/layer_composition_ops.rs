//! V3-22 · 图层合成的纯数学：混合、写回、剪贴、source-over 与修复供体累计。
//!
//! 分工：本模块只做「给定颜色／覆盖／模式怎样算一个像素」，不读树、不读文件、不分配缓冲。
//! 树求值与执行接入在下游；这里给出设计 §5 的精确语义，供预览与导出共用。
//!
//! 核心边界（设计 §5、审阅 R2）：
//! - 正片叠底／滤色只在钳到 0…1 的副本上算，再把「相对正常的差值」加回上方扩展值，
//!   保留上方超出普通范围的余量，不钳平扩展颜色。
//! - 效果层把「有效覆盖」与「未加权处理色」分开：修复先按笔序累计供体色与覆盖，
//!   再用 `s = P/w` 参与混合，绝不把已混过底色的结果再做正片叠底。
//! - 层蒙版与不透明度各用一次，都是写回系数，不改 alpha。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    clippy::many_single_char_names,
    reason = "覆盖与百分比换算用整数定点表达，转换在安全域内"
)]

use crate::layer_composition::LayerBlendMode;

/// 逐通道混合结果 `F`：正常返回上方扩展色；正片叠底／滤色在钳位副本上算，
/// 再把相对正常的差值加回上方扩展值，保留超白／超黑余量。
///
/// `b` 下方颜色，`s` 上方颜色（均可超出 0…1 的扩展线性值）。
#[must_use]
pub fn blend_channel(b: f32, s: f32, mode: LayerBlendMode) -> f32 {
    if mode == LayerBlendMode::Normal || !s.is_finite() || !b.is_finite() {
        return s;
    }
    let capped_b = b.clamp(0.0, 1.0);
    let capped_s = s.clamp(0.0, 1.0);
    let mapped = match mode {
        LayerBlendMode::Multiply => capped_b * capped_s,
        LayerBlendMode::Screen => 1.0 - (1.0 - capped_b) * (1.0 - capped_s),
        LayerBlendMode::Normal => return s,
    };
    // 相对正常的差值加回上方扩展值：正常模式的"模式结果"就是 capped_s。
    s + mapped - capped_s
}

/// 效果层写回：`b + w·m·o·(F(b,s) − b)`，不改变 alpha。
///
/// - `w` 有效覆盖（修复按笔序累计，调整恒为 1）；
/// - `m` 层蒙版权重；`o` 不透明度；都在 0…1。
///
/// 空层、关闭项或全中性调整（调用方保证 `w == 0`）直接保留输入。
#[must_use]
pub fn effect_writeback(
    b: f32,
    s: f32,
    coverage: f32,
    mask: f32,
    opacity: f32,
    mode: LayerBlendMode,
) -> f32 {
    let factor = coverage.clamp(0.0, 1.0) * mask.clamp(0.0, 1.0) * opacity.clamp(0.0, 1.0);
    if factor <= 0.0 || !b.is_finite() || !s.is_finite() {
        return b;
    }
    let mapped = blend_channel(b, s, mode);
    b + factor * (mapped - b)
}

/// 一次 source-over 合成（预乘域累加，输出非预乘）。
///
/// `below` 为下方累计的**非预乘** RGB 与 alpha，`above` 为上方有效 alpha 下取样后的
/// 非预乘颜色与有效 alpha（含蒙版与不透明度）。正常模式即线性 source-over；
/// 其他模式把上方颜色按 `F` 替换后再叠加。
///
/// 返回 `(非预乘 RGB, 输出 alpha)`；零 alpha 返回透明黑。
#[must_use]
pub fn source_over_rgba(
    below: [f32; 3],
    below_alpha: f32,
    above: [f32; 3],
    above_alpha: f32,
    mode: LayerBlendMode,
) -> ([f32; 3], f32) {
    let a = above_alpha.clamp(0.0, 1.0);
    let d = below_alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return (below, d);
    }
    let out_alpha = a + d * (1.0 - a);
    if out_alpha <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    // 上方颜色按模式求得 F；正常模式 F 即上方原色。
    let above_mapped = [
        blend_channel(below[0], above[0], mode),
        blend_channel(below[1], above[1], mode),
        blend_channel(below[2], above[2], mode),
    ];
    // 预乘累加：p = (1−a)·d·b + a·(1−d)·s + a·d·F，再除以 out_alpha 还原非预乘。
    let mut rgb = [0.0; 3];
    for channel in 0..3 {
        let premul = (1.0 - a) * d * below[channel]
            + a * (1.0 - d) * above[channel]
            + a * d * above_mapped[channel];
        rgb[channel] = premul / out_alpha;
    }
    (rgb, out_alpha)
}

/// 剪贴写回：在底层自身颜色上按剪贴层有效 alpha 插值到 `F`，保持底层轮廓与 alpha。
/// 组合对外只按底层自身的模式和有效 alpha 叠一次，连续剪贴不会越剪越薄。
#[must_use]
pub fn clip_writeback(bottom: f32, clip_color: f32, clip_alpha: f32, mode: LayerBlendMode) -> f32 {
    let w = clip_alpha.clamp(0.0, 1.0);
    if w <= 0.0 {
        return bottom;
    }
    let mapped = blend_channel(bottom, clip_color, mode);
    bottom + w * (mapped - bottom)
}

/// 修复层按笔序累计供体色与有效覆盖。
///
/// 每笔给出尚未混入底色的供体色 `c` 与笔触权重 `t`（含目标、人物边界、保护与强度，
/// 无有效供体时为零）。累计 `P ← t·c + (1−t)·P`、`w ← t + (1−t)·w`。
/// 返回 `(P, w)`；`w == 0` 时调用方保留输入，否则用 `s = P/w` 参与混合。
#[must_use]
pub fn repair_accumulate(current: (f32, f32), donor: f32, weight: f32) -> (f32, f32) {
    let t = weight.clamp(0.0, 1.0);
    let (p, w) = current;
    (t * donor + (1.0 - t) * p, t + (1.0 - t) * w)
}

/// 修复累计的未加权处理色：`w == 0` 返回 `None`，否则 `Some(P/w)`。
#[must_use]
pub fn repair_processed_color(accumulated: (f32, f32)) -> Option<f32> {
    let (p, w) = accumulated;
    if w <= 0.0 || !p.is_finite() || !w.is_finite() {
        None
    } else {
        Some(p / w)
    }
}

/// 有限支撑高斯柔化：按有效 alpha 与范围归一，透明/排除色不渗入。
///
/// `samples` 为非预乘线性 RGBA（长度 = w×h×4），`coverage` 逐像素有效覆盖 0…1
/// （长度为像素数；空表示全 1）。`radius` 是像素半径，0 时原样返回。
/// 先在预乘域按覆盖加权卷积，再按有效覆盖还原，零覆盖输出透明黑。
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "可分离高斯的水平/垂直两遍与核预计算集中展开"
)]
pub fn soften_rgba(samples: &[f32], w: u32, h: u32, coverage: &[f32], radius: u32) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    if samples.len() != pixels * 4 || radius == 0 {
        return samples.to_vec();
    }
    let sigma = radius as f32 * 0.5;
    let reach = (radius as i32).max(1);
    let denom = 2.0 * sigma * sigma;
    // 高斯可分离：一次预计算 1D 核，水平/垂直各 O(w·h·r)，避免 O(w·h·r²) 的重复 exp。
    let offsets: Vec<i32> = (-reach..=reach).collect();
    let weights: Vec<f32> = offsets
        .iter()
        .map(|d: &i32| (-((*d * *d) as f32) / denom).exp())
        .collect();
    let (wi, hi) = (w as i32, h as i32);
    // 水平中间量：rgb 预乘分子(3) + alpha 分子(1) + 覆盖权重和(1)。
    let mut horiz = vec![0.0f32; pixels * 5];
    for y in 0..hi {
        let row = y as usize * w as usize;
        for x in 0..wi {
            let mut acc = [0.0f32; 5];
            for (d, weight) in offsets.iter().zip(&weights) {
                let px = x + *d;
                if px < 0 || px >= wi {
                    continue;
                }
                let at = row + px as usize;
                let cov = if coverage.is_empty() {
                    1.0
                } else {
                    coverage[at].clamp(0.0, 1.0)
                };
                if cov <= 0.0 {
                    continue;
                }
                let src = at * 4;
                let a = samples[src + 3].clamp(0.0, 1.0) * cov * weight;
                acc[0] += samples[src] * a;
                acc[1] += samples[src + 1] * a;
                acc[2] += samples[src + 2] * a;
                acc[3] += a;
                acc[4] += cov * weight;
            }
            let dst = (row + x as usize) * 5;
            horiz[dst..dst + 5].copy_from_slice(&acc);
        }
    }
    let mut out = vec![0.0f32; pixels * 4];
    for y in 0..hi {
        for x in 0..wi {
            let mut acc = [0.0f32; 5];
            for (d, weight) in offsets.iter().zip(&weights) {
                let py = y + *d;
                if py < 0 || py >= hi {
                    continue;
                }
                let at = (py as usize * w as usize + x as usize) * 5;
                for c in 0..5 {
                    acc[c] += horiz[at + c] * weight;
                }
            }
            let dst = (y as usize * w as usize + x as usize) * 4;
            if acc[4] <= 0.0 || acc[3] <= 0.0 {
                continue; // 零有效样本保留透明黑，由调用方决定
            }
            out[dst] = acc[0] / acc[3];
            out[dst + 1] = acc[1] / acc[3];
            out[dst + 2] = acc[2] / acc[3];
            out[dst + 3] = (acc[3] / acc[4]).min(1.0);
        }
    }
    out
}

/// 去边色：只在半透明窄边（0<alpha<1）向内色渐变，全覆盖内区不动。
///
/// 对每个边缘像素，在半径内找高覆盖（>= `inner_threshold`）的内侧样本，取距离加权平均
/// 作为内色；按 `(1−alpha)·distance_falloff·strength` 把边缘色拉向内色。无可靠内样本保留原色。
/// `strength` 0…1；默认半径 3 像素。
#[must_use]
pub fn defringe_rgba(samples: &[f32], w: u32, h: u32, strength: f32, radius: u32) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    if samples.len() != pixels * 4 || strength <= 0.0 || radius == 0 {
        return samples.to_vec();
    }
    let strength = strength.clamp(0.0, 1.0);
    let threshold = 0.75_f32;
    let mut out = samples.to_vec();
    for y in 0..h {
        for x in 0..w {
            let i = (y as usize * w as usize + x as usize) * 4;
            let a = samples[i + 3].clamp(0.0, 1.0);
            if a <= 0.0 || a >= threshold {
                continue; // 全透明无意义、全覆盖内区不动
            }
            let mut sum = [0.0f32; 3];
            let mut weight = 0.0f32;
            for dy in -(radius as i32)..=radius as i32 {
                for dx in -(radius as i32)..=radius as i32 {
                    let px = x as i32 + dx;
                    let py = y as i32 + dy;
                    if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                        continue;
                    }
                    let j = (py as usize * w as usize + px as usize) * 4;
                    if samples[j + 3] < threshold {
                        continue;
                    }
                    let dist = (dx * dx + dy * dy) as f32;
                    let falloff = 1.0 / (1.0 + dist);
                    for c in 0..3 {
                        sum[c] += samples[j + c] * falloff;
                    }
                    weight += falloff;
                }
            }
            if weight <= 0.0 {
                continue; // 无可靠内样本，保留原色
            }
            let factor = (1.0 - a) * strength;
            for c in 0..3 {
                let inner = sum[c] / weight;
                out[i + c] = samples[i + c] + factor * (inner - samples[i + c]);
            }
        }
    }
    out
}

const PARALLEL_MIN_PIXELS: usize = 256 * 1024;
const MAX_WORKERS: usize = 8;

fn row_workers(pixels: usize) -> usize {
    if pixels < PARALLEL_MIN_PIXELS {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_WORKERS)
}

/// 按整行分块并行为每行调用 `f`：每行独立写入，结果与顺序执行逐位一致。
fn for_each_row_mut<T: Send>(out: &mut [T], width: usize, f: impl Fn(usize, &mut [T]) + Sync) {
    if width == 0 {
        return;
    }
    let rows = out.len() / width;
    if rows == 0 {
        return;
    }
    let workers = row_workers(out.len()).min(rows);
    if workers <= 1 {
        for (y, row) in out.chunks_exact_mut(width).enumerate() {
            f(y, row);
        }
        return;
    }
    let rows_per = rows.div_ceil(workers);
    std::thread::scope(|scope| {
        for (chunk_index, chunk) in out.chunks_mut(rows_per * width).enumerate() {
            let start = chunk_index * rows_per;
            let f = &f;
            scope.spawn(move || {
                for (offset, row) in chunk.chunks_exact_mut(width).enumerate() {
                    f(start + offset, row);
                }
            });
        }
    });
}

/// 从有效 alpha 生成外描边层（不含对象本身）：最大邻域扩张减去原覆盖，保留软过渡。
#[must_use]
pub fn stroke_only(object: &[f32], w: u32, h: u32, stroke: &crate::StrokeParams) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    let alpha = stroke_alpha(object, w, h, stroke);
    let mut out = vec![0.0; pixels * 4];
    for i in 0..pixels {
        if alpha[i] <= 0.0 {
            continue;
        }
        out[i * 4] = stroke.color[0];
        out[i * 4 + 1] = stroke.color[1];
        out[i * 4 + 2] = stroke.color[2];
        out[i * 4 + 3] = alpha[i];
    }
    out
}

/// 外描边标量 alpha 场：与原内容外轮廓同义，避免物化整屏 RGBA 描边缓冲。
pub(crate) fn stroke_alpha(
    object: &[f32],
    w: u32,
    h: u32,
    stroke: &crate::StrokeParams,
) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    if !stroke.enabled
        || stroke.width_permille == 0
        || stroke.opacity_percent == 0
        || object.len() != pixels * 4
    {
        return vec![0.0; pixels];
    }
    let radius = (w.min(h) as f32 * f32::from(stroke.width_permille) / 1000.0)
        .ceil()
        .clamp(0.0, 64.0) as usize;
    let (wi, hi) = (w as usize, h as usize);
    let reach = isize::try_from(radius).unwrap_or(isize::MAX);
    let mut horizontal = vec![0.0_f32; pixels];
    for_each_row_mut(&mut horizontal, wi, |y, row| {
        let base = y * wi;
        for (x, slot) in row.iter_mut().enumerate() {
            let mut best = 0.0_f32;
            for dx in -reach..=reach {
                let xx = x.saturating_add_signed(dx).min(wi - 1);
                best = best.max(object[(base + xx) * 4 + 3].clamp(0.0, 1.0));
            }
            *slot = best;
        }
    });
    let opacity = f32::from(stroke.opacity_percent) / 100.0;
    let mut outer = vec![0.0_f32; pixels];
    for_each_row_mut(&mut outer, wi, |y, row| {
        let base = y * wi;
        for (x, slot) in row.iter_mut().enumerate() {
            let mut best = 0.0_f32;
            for dy in -reach..=reach {
                let yy = y.saturating_add_signed(dy).min(hi - 1);
                best = best.max(horizontal[yy * wi + x]);
            }
            let original = object[(base + x) * 4 + 3].clamp(0.0, 1.0);
            let value = (best - original).clamp(0.0, 1.0) * opacity;
            if value > 0.0 {
                *slot = value;
            }
        }
    });
    outer
}

/// 把标量外描边 alpha 就地叠到当前层之上（描边颜色固定、位于对象与投影之上）。
pub(crate) fn apply_stroke_over(
    target: &mut [f32],
    alpha: &[f32],
    w: u32,
    stroke: &crate::StrokeParams,
) {
    let width = w as usize * 4;
    let row_pixels = w as usize;
    let color = [stroke.color[0], stroke.color[1], stroke.color[2]];
    for_each_row_mut(target, width, |y, row| {
        let alpha_row = &alpha[y * row_pixels..(y + 1) * row_pixels];
        for (x, pair) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let above_alpha = alpha_row[x].clamp(0.0, 1.0);
            if above_alpha <= 0.0 {
                continue;
            }
            let (rgb, a) = source_over_rgba(
                [pair[0], pair[1], pair[2]],
                pair[3].clamp(0.0, 1.0),
                color,
                above_alpha,
                crate::LayerBlendMode::Normal,
            );
            pair[0] = rgb[0];
            pair[1] = rgb[1];
            pair[2] = rgb[2];
            pair[3] = a;
        }
    });
}

/// 只生成投影层（不含对象本身），从原内容有效覆盖派生。
#[must_use]
pub fn shadow_only(object: &[f32], w: u32, h: u32, shadow: &crate::ShadowParams) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    if !shadow.enabled || shadow.density_percent == 0 || object.len() != pixels * 4 {
        return vec![0.0; object.len()];
    }
    let blurred = shadow_blurred_alpha(object, w, h, shadow);
    let mut out = vec![0.0f32; pixels * 4];
    paint_shadow(&mut out, &blurred, w, h, shadow);
    out
}

/// 投影的标量 alpha 模糊：与 `soften_rgba` 同一高斯可分离口径，但只分配 alpha 分子/分母，
/// 避免为投影构造第二份全屏 RGBA 轮廓与中间量。
fn shadow_blurred_alpha(object: &[f32], w: u32, h: u32, shadow: &crate::ShadowParams) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    let radius = (w.min(h) as f32 * f32::from(shadow.blur_permille) / 1000.0).ceil() as u32;
    if radius == 0 {
        return (0..pixels)
            .map(|i| object[i * 4 + 3].clamp(0.0, 1.0))
            .collect();
    }
    let sigma = radius as f32 * 0.5;
    let reach = radius.max(1) as i32;
    let denom = 2.0 * sigma * sigma;
    let offsets: Vec<i32> = (-reach..=reach).collect();
    let weights: Vec<f32> = offsets
        .iter()
        .map(|d| (-((*d * *d) as f32) / denom).exp())
        .collect();
    let row_pixels = w as usize;
    let (wi, hi) = (w as i32, h as i32);
    let mut horiz_num = vec![0.0f32; pixels];
    let mut horiz_weight = vec![0.0f32; row_pixels];
    for (x, row_weight) in horiz_weight.iter_mut().enumerate() {
        let mut den = 0.0f32;
        for (d, weight) in offsets.iter().zip(&weights) {
            let px = x as i32 + *d;
            if px >= 0 && px < wi {
                den += weight;
            }
        }
        *row_weight = den;
    }
    for_each_row_mut(&mut horiz_num, row_pixels, |y, row| {
        let base = y * row_pixels;
        for (x, slot) in row.iter_mut().enumerate() {
            let mut num = 0.0f32;
            for (d, weight) in offsets.iter().zip(&weights) {
                let px = x as i32 + *d;
                if px < 0 || px >= wi {
                    continue;
                }
                let alpha = object[(base + px as usize) * 4 + 3].clamp(0.0, 1.0);
                num += alpha * weight;
            }
            *slot = num;
        }
    });
    let mut out = vec![0.0f32; pixels];
    for_each_row_mut(&mut out, row_pixels, |y, row| {
        for (x, slot) in row.iter_mut().enumerate() {
            let mut num = 0.0f32;
            let mut den_weight = 0.0f32;
            for (d, weight) in offsets.iter().zip(&weights) {
                let py = y as i32 + *d;
                if py < 0 || py >= hi {
                    continue;
                }
                let at = py as usize * row_pixels + x;
                num += horiz_num[at] * weight;
                den_weight += weight;
            }
            let den = den_weight * horiz_weight[x];
            if den > 0.0 && num > 0.0 {
                *slot = (num / den).min(1.0);
            }
        }
    });
    out
}

fn paint_shadow(target: &mut [f32], blurred: &[f32], w: u32, h: u32, shadow: &crate::ShadowParams) {
    let density = f32::from(shadow.density_percent) / 100.0;
    let ox = shadow.offset_x_permille as f32 / 1000.0 * w as f32;
    let oy = shadow.offset_y_permille as f32 / 1000.0 * h as f32;
    for y in 0..h {
        for x in 0..w {
            let si = (x as f32 - ox).round() as i32;
            let sj = (y as f32 - oy).round() as i32;
            if si < 0 || sj < 0 || si >= w as i32 || sj >= h as i32 {
                continue;
            }
            let src = sj as usize * w as usize + si as usize;
            let a = blurred[src].clamp(0.0, 1.0) * density;
            if a <= 0.0 {
                continue;
            }
            let dst = (y as usize * w as usize + x as usize) * 4;
            target[dst] = shadow.color[0];
            target[dst + 1] = shadow.color[1];
            target[dst + 2] = shadow.color[2];
            target[dst + 3] = a;
        }
    }
}

/// 把投影就地叠到对象下方（`object` 在上、投影在下），不物化第二份全屏 RGBA 投影缓冲。
pub(crate) fn apply_shadow_under(object: &mut [f32], w: u32, h: u32, shadow: &crate::ShadowParams) {
    let pixels = w as usize * h as usize;
    if !shadow.enabled || shadow.density_percent == 0 || object.len() != pixels * 4 || pixels == 0 {
        return;
    }
    let blurred = shadow_blurred_alpha(object, w, h, shadow);
    let density = f32::from(shadow.density_percent) / 100.0;
    let ox = shadow.offset_x_permille as f32 / 1000.0 * w as f32;
    let oy = shadow.offset_y_permille as f32 / 1000.0 * h as f32;
    let color = [shadow.color[0], shadow.color[1], shadow.color[2]];
    let row_pixels = w as usize;
    let (wi, hi) = (w as i32, h as i32);
    for_each_row_mut(object, row_pixels * 4, |y, row| {
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let si = (x as f32 - ox).round() as i32;
            let sj = (y as f32 - oy).round() as i32;
            if si < 0 || sj < 0 || si >= wi || sj >= hi {
                continue;
            }
            let blurred_at = sj as usize * row_pixels + si as usize;
            let a = blurred[blurred_at].clamp(0.0, 1.0) * density;
            if a <= 0.0 {
                continue;
            }
            let (rgb, alpha) = source_over_rgba(
                color,
                a,
                [pixel[0], pixel[1], pixel[2]],
                pixel[3].clamp(0.0, 1.0),
                crate::LayerBlendMode::Normal,
            );
            pixel[0] = rgb[0];
            pixel[1] = rgb[1];
            pixel[2] = rgb[2];
            pixel[3] = alpha;
        }
    });
}

/// 两层非预乘 RGBA 的 Normal source-over：`above` 在上、`below` 在下。
#[must_use]
pub fn over_rgba_layers(below: &[f32], above: &[f32], w: u32, h: u32) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    if below.len() != pixels * 4 || above.len() != pixels * 4 {
        return above.to_vec();
    }
    let mut out = vec![0.0; above.len()];
    for i in 0..pixels {
        let (rgb, a) = source_over_rgba(
            [below[i * 4], below[i * 4 + 1], below[i * 4 + 2]],
            below[i * 4 + 3],
            [above[i * 4], above[i * 4 + 1], above[i * 4 + 2]],
            above[i * 4 + 3].clamp(0.0, 1.0),
            crate::LayerBlendMode::Normal,
        );
        out[i * 4] = rgb[0];
        out[i * 4 + 1] = rgb[1];
        out[i * 4 + 2] = rgb[2];
        out[i * 4 + 3] = a;
    }
    out
}

/// 投影：用对象有效 alpha 生成轮廓，按偏移平移与柔化，着指定颜色与浓度，
/// 然后把投影叠在对象下方（先投影后对象），返回组合后的非预乘 RGBA。
///
/// `object` 为对象在 O 网格的非预乘 RGBA；`shadow` 描述偏移/柔化/颜色/浓度。
/// 投影只在对象 alpha > 0 处取样，颜色固定为 `shadow.color`，不取对象颜色；
/// 关闭或零浓度时原样返回。用于换底的主体投影，随轮廓/移动/显隐更新。
#[must_use]
pub fn shadow_layer(object: &[f32], w: u32, h: u32, shadow: &crate::ShadowParams) -> Vec<f32> {
    let pixels = w as usize * h as usize;
    if !shadow.enabled || shadow.density_percent == 0 || object.len() != pixels * 4 {
        return object.to_vec();
    }
    // 1) 轮廓 = 对象有效 alpha，作为灰度 RGBA 供柔化。
    let mut out = object.to_vec();
    apply_shadow_under(&mut out, w, h, shadow);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const EPS: f32 = 1e-6;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < EPS
    }

    #[test]
    fn blend_normal_keeps_extended_values() {
        assert!(close(blend_channel(0.5, 0.8, LayerBlendMode::Normal), 0.8));
        // 正常模式保留超白，不钳位。
        assert!(close(blend_channel(0.5, 1.4, LayerBlendMode::Normal), 1.4));
    }

    #[test]
    fn blend_multiply_and_screen_keep_headroom() {
        // 钳位副本上算，再把差值加回上方扩展值：上方 1.4 的正片叠底仍带超白余量。
        // B=0.5, S=1 → capped，mapped=0.5，F = 1.4 + 0.5 - 1 = 0.9。
        let multiply = blend_channel(0.5, 1.4, LayerBlendMode::Multiply);
        assert!(close(multiply, 0.9), "multiply={multiply}");
        // 上方 -0.2 的滤色仍带超黑余量：B=0.5,S=0 → mapped=0.5，F=-0.2+0.5-0=0.3。
        let screen = blend_channel(0.5, -0.2, LayerBlendMode::Screen);
        assert!(close(screen, 0.3), "screen={screen}");
    }

    #[test]
    fn design_5_half_coverage_example() {
        // 设计 §5 算例：线性灰底 0.5，处理色 0.8，半覆盖，其余权重全开。
        let base = 0.5;
        let processed = 0.8;
        let multiply = effect_writeback(base, processed, 0.5, 1.0, 1.0, LayerBlendMode::Multiply);
        let screen = effect_writeback(base, processed, 0.5, 1.0, 1.0, LayerBlendMode::Screen);
        assert!(close(multiply, 0.45), "multiply={multiply}");
        assert!(close(screen, 0.70), "screen={screen}");

        // 层蒙版再减半：0.5 × 0.5 = 0.25 有效系数。
        let multiply_m = effect_writeback(base, processed, 0.5, 0.5, 1.0, LayerBlendMode::Multiply);
        let screen_m = effect_writeback(base, processed, 0.5, 0.5, 1.0, LayerBlendMode::Screen);
        assert!(close(multiply_m, 0.475), "multiply_m={multiply_m}");
        assert!(close(screen_m, 0.60), "screen_m={screen_m}");

        // 全保护（覆盖 0）：两种模式都保持底色。
        let multiply_p = effect_writeback(base, processed, 0.0, 1.0, 1.0, LayerBlendMode::Multiply);
        let screen_p = effect_writeback(base, processed, 0.0, 1.0, 1.0, LayerBlendMode::Screen);
        assert!(close(multiply_p, 0.5));
        assert!(close(screen_p, 0.5));
    }

    #[test]
    fn repair_uses_unmixed_donor_and_coverage() {
        // 第一笔供体 0.9、权重 0.5；第二笔供体 0.2、权重 0.5。
        let acc = repair_accumulate((0.0, 0.0), 0.9, 0.5);
        let acc = repair_accumulate(acc, 0.2, 0.5);
        // P₁ = 0.5*0.9 = 0.45；P₂ = 0.5*0.2 + 0.5*0.45 = 0.325；w = 0.5 + 0.5*0.5 = 0.75。
        assert!(close(acc.1, 0.75), "w={}", acc.1);
        let processed = repair_processed_color(acc).unwrap();
        assert!(close(processed, 0.325 / 0.75), "processed={processed}");
        // 处理色直接进正片叠底，不先混底色。
        let out = effect_writeback(0.5, processed, acc.1, 1.0, 1.0, LayerBlendMode::Multiply);
        let expected = 0.5 + 0.75 * (blend_channel(0.5, processed, LayerBlendMode::Multiply) - 0.5);
        assert!(close(out, expected));
    }

    #[test]
    fn repair_zero_coverage_keeps_input() {
        let acc = repair_accumulate((0.0, 0.0), 0.9, 0.0);
        assert!(repair_processed_color(acc).is_none());
    }

    #[test]
    fn source_over_preserves_alpha_and_normal_is_linear() {
        // 下方不透明 0.2，上方半透明 0.8 正常叠放 → a=0.5，out=1，颜色均值。
        let (rgb, alpha) = source_over_rgba(
            [0.2, 0.2, 0.2],
            1.0,
            [0.8, 0.8, 0.8],
            0.5,
            LayerBlendMode::Normal,
        );
        assert!(close(alpha, 1.0));
        assert!(close(rgb[0], 0.5), "rgb={rgb:?}");
    }

    #[test]
    fn source_over_transparent_below_is_above() {
        let (rgb, alpha) =
            source_over_rgba([0.0; 3], 0.0, [0.6, 0.7, 0.8], 0.4, LayerBlendMode::Normal);
        assert!(close(alpha, 0.4));
        assert!(close(rgb[0], 0.6) && close(rgb[1], 0.7) && close(rgb[2], 0.8));
    }

    #[test]
    fn soften_zero_radius_is_identity() {
        let samples = vec![0.1, 0.2, 0.3, 1.0];
        assert_eq!(soften_rgba(&samples, 1, 1, &[], 0), samples);
    }

    #[test]
    fn soften_does_not_bleed_transparent_color() {
        // 左半亮色不透明，右半透明黑（但 RGB 写成亮色陷阱）：柔化后右边不应渗亮。
        let samples = vec![
            1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0,
        ];
        let out = soften_rgba(&samples, 2, 1, &[], 1);
        assert!(out[3] > out[7], "透明侧 alpha 不应高于不透明侧");
        assert!(out[4].is_finite() && out[7].is_finite());
    }

    #[test]
    fn defringe_only_touches_semi_transparent_edge() {
        // 中间半透明红边，左侧全覆盖蓝色内区；去边色后边缘向蓝色靠，全覆盖内区不动。
        let samples = vec![
            0.0, 0.0, 1.0, 1.0, // 全覆盖蓝
            1.0, 0.0, 0.0, 0.5, // 半透明红边
        ];
        let out = defringe_rgba(&samples, 2, 1, 1.0, 2);
        assert_eq!(out[..4], samples[..4], "全覆盖内区不动");
        assert!(out[4] < samples[4], "红边向蓝内色靠拢");
        assert_eq!(out[7], samples[7], "alpha 不变");
    }

    #[test]
    fn shadow_sits_below_and_follows_alpha() {
        use crate::ShadowParams;
        // 2x1：左半不透明对象，右半透明；投影向右偏移 500‰(1px)、零柔化、黑色。
        let object = vec![1.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        let shadow = ShadowParams {
            enabled: true,
            offset_x_permille: 500,
            offset_y_permille: 0,
            blur_permille: 0,
            color: [0.0, 0.0, 0.0],
            density_percent: 100,
        };
        let out = shadow_layer(&object, 2, 1, &shadow);
        // 左像素仍是对象（白）；右像素被投影覆盖（黑、不透明）。
        assert!(out[0] > 0.9 && out[3] > 0.9, "左=对象 {:?}", &out[..4]);
        assert!(out[4] < 0.1 && out[7] > 0.5, "右=投影 {:?}", &out[4..8]);
        // 关闭投影原样返回。
        let off = ShadowParams {
            enabled: false,
            ..shadow
        };
        assert_eq!(shadow_layer(&object, 2, 1, &off), object);
    }

    #[test]
    fn clip_keeps_bottom_contour() {
        // 底层半透明 0.4，上方满覆盖纹理，正片叠底后底色变化但 alpha 不参与。
        let out = clip_writeback(0.5, 0.8, 1.0, LayerBlendMode::Multiply);
        assert!(close(out, 0.4), "clip={out}");
    }
}
