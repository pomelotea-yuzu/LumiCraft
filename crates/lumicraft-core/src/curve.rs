//! 点曲线算子（C06 T04，设计 §D2）。
//!
//! 四条独立的 1D 曲线：先逐分量施加 RGB 总曲线，再施加所属通道曲线；输入轴与输出轴都是
//! **归一化非线性 sRGB 码值**（[`crate::color`]）。控制点落在 0…4096 的整数刻度上，
//! 段间线性、不过冲，因此"整数刻度取样 + 表内线性插值"与逐点求值是同一个函数——
//! 查表只是加速，不是近似。
//!
//! 三条边界：
//! 1. **单位线跳过**：全中性时 [`CurveOps::from_curves`] 返回 `None`，执行侧直接走旁路；
//! 2. **不钳平扩展值**：码值越出 0…1 时只延续端点的偏移（斜率 1 的平移），负值同样，
//!    不把输入压回 [0,1]，也不在曲线上自造过冲；
//! 3. **不动 alpha**：算子只吃三个线性分量，透明度由调用方原样带走。
//!
//! 查表按"每条曲线 4097 个 `f32`"计（约 16 KiB／条，四条全开约 64 KiB）。它由文档里的
//! 控制点派生，**不入档**；同一份计划只应建一次，不要逐帧重建。

use crate::color::{srgb_decode, srgb_encode};
use crate::document::{CURVE_TICKS, CurveInterpolation, Curves, ToneCurve};

/// 一条曲线在整数刻度上的精确采样。
#[derive(Debug, Clone, PartialEq)]
pub struct CurveLut {
    values: Vec<f32>,
    first: f32,
    last: f32,
}

impl CurveLut {
    /// 从已校验的控制点建表。调用方保证曲线通过 [`ToneCurve::validate`]。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        reason = "曲线码值落在 [0,1]，f64 中间量落回 f32 的误差远小于 1 个 8-bit 码"
    )]
    pub fn build(curve: &ToneCurve) -> Self {
        match curve.interpolation {
            CurveInterpolation::Linear => Self::build_linear(curve),
            CurveInterpolation::Smooth => Self::build_smooth(curve),
        }
    }

    fn from_values(values: Vec<f32>) -> Self {
        let first = values[0];
        let last = values[values.len() - 1];
        Self {
            values,
            first,
            last,
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        reason = "曲线码值落在 [0,1]，f64 中间量落回 f32 的误差远小于 1 个 8-bit 码"
    )]
    fn build_linear(curve: &ToneCurve) -> Self {
        let len = usize::from(CURVE_TICKS) + 1;
        let mut values = vec![0.0f32; len];
        for pair in curve.points.windows(2) {
            let (start, end) = (pair[0], pair[1]);
            let span = f64::from(end.x) - f64::from(start.x);
            if span <= 0.0 {
                // 校验会拒绝重复 x；真到了就跳过这段，不制造 NaN
                continue;
            }
            for x in start.x..=end.x {
                let t = (f64::from(x) - f64::from(start.x)) / span;
                let y = f64::from(start.y) + (f64::from(end.y) - f64::from(start.y)) * t;
                values[usize::from(x)] = (y / f64::from(CURVE_TICKS)) as f32;
            }
        }
        Self::from_values(values)
    }

    /// V4-08/3.4：保形分段三次（PCHIP）在整数刻度上的查表。
    /// 过每个控制点；平段与局部极值处斜率为 0；每段结果限制在相邻点值范围内。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::many_single_char_names,
        clippy::too_many_lines,
        reason = "固定刻度逐点求值，拆开反而掩盖同一公式"
    )]
    fn build_smooth(curve: &ToneCurve) -> Self {
        let len = usize::from(CURVE_TICKS) + 1;
        let mut values = vec![0.0f32; len];
        let points = &curve.points;
        let count = points.len();
        if count < 2 {
            return Self::from_values(values);
        }
        let xs: Vec<f64> = points.iter().map(|p| f64::from(p.x)).collect();
        let ys: Vec<f64> = points.iter().map(|p| f64::from(p.y)).collect();
        let mut h = vec![0.0f64; count - 1];
        let mut d = vec![0.0f64; count - 1];
        for i in 0..count - 1 {
            h[i] = xs[i + 1] - xs[i];
            d[i] = (ys[i + 1] - ys[i]) / h[i];
        }
        let mut m = vec![0.0f64; count];
        if count == 2 {
            m[0] = d[0];
            m[1] = d[0];
        } else {
            for i in 1..count - 1 {
                if d[i - 1] * d[i] <= 0.0 {
                    // 平段或局部极值：斜率归零，不制造过冲。
                    m[i] = 0.0;
                } else {
                    let w1 = 2.0 * h[i] + h[i - 1];
                    let w2 = h[i] + 2.0 * h[i - 1];
                    m[i] = (w1 + w2) / (w1 / d[i - 1] + w2 / d[i]);
                }
            }
            m[0] = pchip_endpoint(h[0], h[1], d[0], d[1]);
            m[count - 1] = pchip_endpoint(h[count - 2], h[count - 3], d[count - 2], d[count - 3]);
        }
        let mut seg = 0usize;
        for x in 0..=CURVE_TICKS {
            let xf = f64::from(x);
            while seg + 2 < count && xf > xs[seg + 1] {
                seg += 1;
            }
            let span = h[seg];
            let t = if span > 0.0 {
                (xf - xs[seg]) / span
            } else {
                0.0
            };
            let t2 = t * t;
            let t3 = t2 * t;
            let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
            let h10 = t3 - 2.0 * t2 + t;
            let h01 = -2.0 * t3 + 3.0 * t2;
            let h11 = t3 - t2;
            let raw =
                h00 * ys[seg] + h10 * span * m[seg] + h01 * ys[seg + 1] + h11 * span * m[seg + 1];
            // 保形约束的数值兜底：段内保持在相邻点值范围内。
            let low = ys[seg].min(ys[seg + 1]);
            let high = ys[seg].max(ys[seg + 1]);
            let y = raw.clamp(low, high);
            values[usize::from(x)] = (y / f64::from(CURVE_TICKS)) as f32;
        }
        Self::from_values(values)
    }

    /// 整数刻度上的精确采样值（长度 `CURVE_TICKS + 1`），供 GPU 后端上传查表。
    #[must_use]
    pub fn values(&self) -> &[f32] {
        &self.values
    }

    /// 曲线上的一点（码值进、码值出）。
    ///
    /// 0…1 内查表并线性插值；越界只延续端点偏移（`y0 + x`、`y1 + x − 1`），不钳平输入。
    #[must_use]
    pub fn eval(&self, code: f32) -> f32 {
        if code <= 0.0 {
            return self.first + code;
        }
        if code >= 1.0 {
            return self.last + code - 1.0;
        }
        let scaled = code * f32::from(CURVE_TICKS);
        let index = scaled.floor();
        let fraction = scaled - index;
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "code < 1 ⇒ index < 4096，非负且落在表内"
        )]
        let index = (index as usize).min(self.values.len() - 2);
        let low = self.values[index];
        let high = self.values[index + 1];
        low + (high - low) * fraction
    }
}

/// PCHIP 端点斜率：三点公式并做保形限幅（与下一点异号时不超过 3 倍首段斜率）。
fn pchip_endpoint(h0: f64, h1: f64, d0: f64, d1: f64) -> f64 {
    if d0 == 0.0 {
        return 0.0;
    }
    let mut m = ((2.0 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
    if m == 0.0 || (m > 0.0) != (d0 > 0.0) {
        return 0.0;
    }
    if (d0 > 0.0) != (d1 > 0.0) && m.abs() > 3.0 * d0.abs() {
        m = 3.0 * d0;
    }
    m
}

/// 四条曲线的运行时实现。全中性时不存在实例（[`Self::from_curves`] 返回 `None`）。
#[derive(Debug, Clone, PartialEq)]
pub struct CurveOps {
    rgb: Option<CurveLut>,
    red: Option<CurveLut>,
    green: Option<CurveLut>,
    blue: Option<CurveLut>,
}

impl CurveOps {
    /// 从文档切片建算子；四条全中性（含显式单位线）时返回 `None`，调用方据此旁路。
    #[must_use]
    pub fn from_curves(curves: &Curves) -> Option<Self> {
        let build = |curve: &Option<ToneCurve>| {
            curve
                .as_ref()
                .filter(|curve| !curve.is_identity())
                .map(CurveLut::build)
        };
        let ops = Self {
            rgb: build(&curves.rgb),
            red: build(&curves.red),
            green: build(&curves.green),
            blue: build(&curves.blue),
        };
        ops.is_active().then_some(ops)
    }

    fn is_active(&self) -> bool {
        self.rgb.is_some() || self.red.is_some() || self.green.is_some() || self.blue.is_some()
    }

    /// 四条曲线的运行时查表（顺序：RGB、红、绿、蓝），供 GPU 后端镜像同一条链。
    #[must_use]
    pub fn luts(&self) -> [Option<&CurveLut>; 4] {
        [
            self.rgb.as_ref(),
            self.red.as_ref(),
            self.green.as_ref(),
            self.blue.as_ref(),
        ]
    }

    /// 施加到线性 RGB：编码 → 总曲线 → 通道曲线 → 解码。
    ///
    /// 没有任何曲线作用的通道**原样返回**（不来回编码），否则只会白白引入一次舍入。
    pub fn apply(&self, rgb: &mut [f32; 3]) {
        for (index, channel) in [&self.red, &self.green, &self.blue].into_iter().enumerate() {
            if self.rgb.is_none() && channel.is_none() {
                continue;
            }
            let mut code = srgb_encode(rgb[index]);
            if let Some(lut) = &self.rgb {
                code = lut.eval(code);
            }
            if let Some(lut) = channel {
                code = lut.eval(code);
            }
            rgb[index] = srgb_decode(code);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::{CurveLut, CurveOps};
    use crate::color::{srgb_decode, srgb_encode};
    use crate::document::{CURVE_TICKS, CurveChannel, CurvePoint, Curves, ToneCurve};

    fn curve(points: &[(u16, u16)]) -> ToneCurve {
        ToneCurve {
            interpolation: crate::CurveInterpolation::default(),
            points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
        }
    }

    /// 独立参考：逐段线性求值，不经过查表。
    fn reference(points: &[(u16, u16)], code: f32) -> f32 {
        let x = f64::from(code) * f64::from(CURVE_TICKS);
        let (mut lo, mut hi) = (points[0], points[points.len() - 1]);
        for pair in points.windows(2) {
            if x >= f64::from(pair[0].0) && x <= f64::from(pair[1].0) {
                (lo, hi) = (pair[0], pair[1]);
                break;
            }
        }
        let span = f64::from(hi.0) - f64::from(lo.0);
        let t = if span == 0.0 {
            0.0
        } else {
            (x - f64::from(lo.0)) / span
        };
        let y = f64::from(lo.1) + (f64::from(hi.1) - f64::from(lo.1)) * t;
        #[allow(clippy::cast_possible_truncation)]
        {
            (y / f64::from(CURVE_TICKS)) as f32
        }
    }

    #[test]
    fn neutral_and_identity_curves_are_bypassed() {
        assert!(CurveOps::from_curves(&Curves::default()).is_none());
        let identity = Curves {
            rgb: Some(curve(&[(0, 0), (CURVE_TICKS, CURVE_TICKS)])),
            ..Curves::default()
        };
        assert!(CurveOps::from_curves(&identity).is_none(), "单位线跳过");
        let mut touched = Curves::default();
        touched.set(
            CurveChannel::Blue,
            Some(curve(&[(0, 0), (2048, 2200), (4096, 4096)])),
        );
        assert!(CurveOps::from_curves(&touched).is_some());
    }

    #[test]
    fn lut_equals_the_piecewise_linear_reference_on_the_whole_axis() {
        let points = [(0u16, 90u16), (1000, 900), (3000, 1800), (4096, 4096)];
        let lut = CurveLut::build(&curve(&points));
        for tick in (0..=CURVE_TICKS).step_by(7) {
            let code = f32::from(tick) / f32::from(CURVE_TICKS);
            let expected = reference(&points, code);
            let got = lut.eval(code);
            assert!(
                (got - expected).abs() <= 1e-6,
                "tick {tick}: {got} vs {expected}"
            );
        }
    }

    #[test]
    fn rgb_curve_lifts_midtones_and_keeps_both_endpoints() {
        let points = [(0u16, 0u16), (2048, 2600), (4096, 4096)];
        let mut curves = Curves::default();
        curves.set(CurveChannel::Rgb, Some(curve(&points)));
        let ops = CurveOps::from_curves(&curves).unwrap();
        let mut middle = [0.5, 0.5, 0.5];
        ops.apply(&mut middle);
        let expected = srgb_decode(reference(&points, srgb_encode(0.5)));
        for channel in middle {
            assert!((channel - expected).abs() <= 1e-6);
            assert!(channel > 0.5, "中点必须被抬高");
        }
        // 灰阶不偏色：三通道走同一条总曲线，输出必须逐位相同
        assert_eq!(middle[0], middle[1]);
        assert_eq!(middle[1], middle[2]);
        // 黑白端点原样：曲线端点固定在 0 与 1，编码往返也不改锚点
        let mut black = [0.0, 0.0, 0.0];
        ops.apply(&mut black);
        assert_eq!(black, [0.0, 0.0, 0.0]);
        let mut white = [1.0, 1.0, 1.0];
        ops.apply(&mut white);
        for channel in white {
            assert!((channel - 1.0).abs() <= 1e-6);
        }
    }

    #[test]
    fn channel_curve_touches_only_its_own_channel() {
        let points = [(0u16, 0u16), (2048, 3000), (4096, 4096)];
        let mut curves = Curves::default();
        curves.set(CurveChannel::Red, Some(curve(&points)));
        let ops = CurveOps::from_curves(&curves).unwrap();
        let before = [0.2, 0.2, 0.2];
        let mut after = before;
        ops.apply(&mut after);
        assert!(after[0] > before[0], "红通道被抬高");
        assert_eq!(after[1], before[1], "绿通道原样，不经编码往返");
        assert_eq!(after[2], before[2], "蓝通道原样，不经编码往返");
    }

    #[test]
    fn rgb_curve_applies_before_the_channel_curve() {
        // 一条压暗中间调、一条强抬中间调：两种顺序在 0.3 码值处差得很明显
        let rgb_points = [(0u16, 0u16), (2048, 800), (4096, 4096)];
        let red_points = [(0u16, 0u16), (2048, 3600), (4096, 4096)];
        let rgb_lut = CurveLut::build(&curve(&rgb_points));
        let red_lut = CurveLut::build(&curve(&red_points));
        let mut curves = Curves::default();
        curves.set(CurveChannel::Rgb, Some(curve(&rgb_points)));
        curves.set(CurveChannel::Red, Some(curve(&red_points)));
        let ops = CurveOps::from_curves(&curves).unwrap();

        let code = 0.3f32;
        let linear = srgb_decode(code);
        let mut pixel = [linear, linear, linear];
        ops.apply(&mut pixel);
        let expected = red_lut.eval(rgb_lut.eval(code));
        assert!(
            (srgb_encode(pixel[0]) - expected).abs() <= 1e-5,
            "总曲线必须在通道曲线之前"
        );
        // 反过来会得到明显不同的码值
        let reversed = rgb_lut.eval(red_lut.eval(code));
        assert!(
            (reversed - expected).abs() > 1e-2,
            "{reversed} vs {expected}"
        );
    }

    #[test]
    fn extended_values_keep_the_endpoint_offset_instead_of_clamping() {
        // 抬黑：0 点输出 410/4096 ≈ 0.1001
        let lifted = CurveLut::build(&curve(&[(0, 410), (CURVE_TICKS, CURVE_TICKS)]));
        let at_zero = lifted.eval(0.0);
        assert!((at_zero - 410.0 / 4096.0).abs() <= 1e-6);
        // 负数：offset 延续，零点左右连续，且不钳成 0
        let negative = -0.35f32;
        assert!((lifted.eval(negative) - (at_zero + negative)).abs() <= 1e-6);
        assert!(lifted.eval(negative) < 0.0);
        assert!((lifted.eval(-1e-6) - at_zero).abs() <= 2e-6, "零点连续");
        // 正扩展：以 2.0 线性值为例，编码后 >1，曲线只平移不压平
        let mut curves = Curves::default();
        curves.set(
            CurveChannel::Rgb,
            Some(curve(&[(0, 0), (2048, 2048), (CURVE_TICKS, CURVE_TICKS)])),
        );
        let ops = CurveOps::from_curves(&curves).unwrap();
        let mut pixel = [2.0, 2.0, 2.0];
        ops.apply(&mut pixel);
        for channel in pixel {
            assert!((channel - 2.0).abs() <= 1e-5, "扩展值不得被钳平");
            assert!(channel > 1.0);
        }
        // 负线性值走有符号扩展：输出仍是负的，不会变成 0
        let black_lift = CurveLut::build(&curve(&[(0, 410), (CURVE_TICKS, CURVE_TICKS)]));
        let code = black_lift.eval(srgb_encode(-0.2));
        assert!(srgb_decode(code) < 0.0);
    }

    #[test]
    fn monotone_control_points_give_a_monotone_no_overshoot_curve() {
        let points = [(0u16, 0u16), (800, 700), (2400, 2600), (4096, 3800)];
        let lut = CurveLut::build(&curve(&points));
        let mut previous = f32::NEG_INFINITY;
        for tick in 0..=CURVE_TICKS {
            let value = lut.eval(f32::from(tick) / f32::from(CURVE_TICKS));
            assert!(value >= previous, "tick {tick} 处回退");
            assert!((0.0..=1.0).contains(&value), "tick {tick} 过冲: {value}");
            previous = value;
        }
    }
}

#[cfg(test)]
mod smooth_tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::{CurveLut, CurveOps};
    use crate::document::{
        CURVE_TICKS, CurveChannel, CurveInterpolation, CurvePoint, Curves, ToneCurve,
    };

    fn smooth(points: &[(u16, u16)]) -> ToneCurve {
        ToneCurve {
            interpolation: CurveInterpolation::Smooth,
            points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
        }
    }

    #[test]
    fn smooth_curve_passes_through_control_points_and_stays_within_segment_bounds() {
        let points = [
            (0u16, 0u16),
            (500, 1200),
            (1400, 1200),
            (2600, 2400),
            (4096, 4096),
        ];
        let lut = CurveLut::build(&smooth(&points));
        for &(x, y) in &points {
            let code = f32::from(x) / f32::from(CURVE_TICKS);
            let expected = f32::from(y) / f32::from(CURVE_TICKS);
            assert!((lut.eval(code) - expected).abs() <= 1e-6, "过点 {x},{y}");
        }
        for pair in points.windows(2) {
            let low = f32::from(pair[0].1.min(pair[1].1)) / f32::from(CURVE_TICKS);
            let high = f32::from(pair[0].1.max(pair[1].1)) / f32::from(CURVE_TICKS);
            for x in pair[0].0..=pair[1].0 {
                let value = lut.eval(f32::from(x) / f32::from(CURVE_TICKS));
                assert!(
                    value >= low - 1e-6 && value <= high + 1e-6,
                    "段内越界 at {x}: {value}"
                );
            }
        }
        // 平段保持水平：500..1400 同为 1200。
        for x in [700u16, 900, 1100, 1300] {
            let value = lut.eval(f32::from(x) / f32::from(CURVE_TICKS));
            let flat = 1200.0 / f32::from(CURVE_TICKS);
            assert!((value - flat).abs() <= 1e-6, "平段 x={x}");
        }
        // 局部转折（极值）处斜率归零：两侧贴近极值且不冲出去。
        let peak = 1200.0 / f32::from(CURVE_TICKS);
        let before = lut.eval(1399.0 / f32::from(CURVE_TICKS));
        let after = lut.eval(1401.0 / f32::from(CURVE_TICKS));
        assert!(before <= peak + 1e-6 && after <= peak + 1e-6);
        // 平滑与折线在弧段中明显不同（非线性过渡）。
        let linear = CurveLut::build(&ToneCurve {
            interpolation: CurveInterpolation::Linear,
            points: smooth(&points).points,
        });
        let mid = lut.eval(2000.0 / f32::from(CURVE_TICKS));
        let lin_mid = linear.eval(2000.0 / f32::from(CURVE_TICKS));
        assert!((mid - lin_mid).abs() > 1e-3, "{mid} vs {lin_mid}");
    }

    #[test]
    fn smooth_extended_values_keep_endpoint_offset() {
        let lut = CurveLut::build(&smooth(&[
            (0, 410),
            (2048, 2048),
            (CURVE_TICKS, CURVE_TICKS),
        ]));
        let at_zero = lut.eval(0.0);
        assert!((at_zero - 410.0 / 4096.0).abs() <= 1e-6);
        assert!((lut.eval(-0.2) - (at_zero - 0.2)).abs() <= 1e-6);
        assert!(lut.eval(-0.2) < 0.0);
    }

    #[test]
    fn smooth_identity_is_bypassed_and_smooth_differs_in_ops() {
        let mut identity_smooth = Curves::default();
        identity_smooth.set(
            CurveChannel::Rgb,
            Some(smooth(&[(0, 0), (CURVE_TICKS, CURVE_TICKS)])),
        );
        assert!(CurveOps::from_curves(&identity_smooth).is_none());
        let mut smooth_mid = Curves::default();
        smooth_mid.set(
            CurveChannel::Rgb,
            Some(smooth(&[(0, 0), (2048, 2800), (4096, 4096)])),
        );
        let mut linear_mid = Curves::default();
        linear_mid.set(
            CurveChannel::Rgb,
            Some(ToneCurve {
                interpolation: CurveInterpolation::Linear,
                points: smooth(&[(0, 0), (2048, 2800), (4096, 4096)]).points,
            }),
        );
        let s_ops = CurveOps::from_curves(&smooth_mid).unwrap();
        let l_ops = CurveOps::from_curves(&linear_mid).unwrap();
        let mut s_px = [0.25f32, 0.25, 0.25];
        let mut l_px = s_px;
        s_ops.apply(&mut s_px);
        l_ops.apply(&mut l_px);
        assert!((s_px[0] - l_px[0]).abs() > 1e-3, "平滑与折线应在弧段有差异");
    }
}
