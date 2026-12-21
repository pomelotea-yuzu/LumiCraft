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
    fn clip_keeps_bottom_contour() {
        // 底层半透明 0.4，上方满覆盖纹理，正片叠底后底色变化但 alpha 不参与。
        let out = clip_writeback(0.5, 0.8, 1.0, LayerBlendMode::Multiply);
        assert!(close(out, 0.4), "clip={out}");
    }
}
