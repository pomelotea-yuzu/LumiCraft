//! 传递函数：线性 sRGB ↔ 归一化非线性码值（C06 T04）。
//!
//! 正常范围沿用 C03 的 sRGB 约定：与 `lumicraft_io::icc::{srgb_eotf, srgb_inverse}`
//! 同一条分段公式、同一组常数（0.040 45 / 12.92 / 1.055 / 0.055 / 2.4），io 侧有逐点
//! 对照测试守着，两边不许各写一份近似。
//!
//! 差别只在**负值**：工作图允许 0…1 之外的值，曲线不能在编码这一步把它们压平。
//! 这里用保持零点的有符号扩展（`f(−x) = −f(x)`）接管负值，正区间的扩展值原样通过，
//! 因此 `srgb_decode(srgb_encode(x)) = x` 在整个实数轴上成立（浮点范围内）。

/// 线性值 → 归一化非线性码值（sRGB 编码）。
///
/// 负值按 `-encode(-v)` 处理，零点保持为零；大于 1 的线性值照常编码出大于 1 的码值。
#[must_use]
pub fn srgb_encode(linear: f32) -> f32 {
    if linear < 0.0 {
        return -srgb_encode(-linear);
    }
    if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    }
}

/// 归一化非线性码值 → 线性值（sRGB 解码），负码值同样按有符号扩展处理。
#[must_use]
pub fn srgb_decode(code: f32) -> f32 {
    if code < 0.0 {
        return -srgb_decode(-code);
    }
    if code <= 0.040_45 {
        code / 12.92
    } else {
        ((code + 0.055) / 1.055).powf(2.4)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::{srgb_decode, srgb_encode};

    const CLOSE: f32 = 1e-6;

    #[test]
    fn anchors_and_the_piecewise_knee_are_standard_srgb() {
        assert_eq!(srgb_encode(0.0), 0.0);
        assert_eq!(srgb_decode(0.0), 0.0);
        // 端点只保证到 1e-6：1.055 − 0.055 在 f32 里不是精确的 1
        assert!((srgb_encode(1.0) - 1.0).abs() < CLOSE);
        assert!((srgb_decode(1.0) - 1.0).abs() < CLOSE);
        // 分段拐点两侧同值：12.92 × 0.003 130 8 = 0.040 45
        assert!((srgb_encode(0.003_130_8) - 0.040_45).abs() < 1e-7);
        assert!((srgb_decode(0.040_45) - 0.003_130_8).abs() < 1e-7);
        // 中灰：18% 线性 ≈ 0.4614 码值（sRGB 的常用锚点）
        assert!((srgb_encode(0.18) - 0.4614).abs() < 5e-4);
    }

    #[test]
    fn round_trip_holds_for_normal_and_extended_values() {
        for value in [
            -2.0, -0.5, -0.01, 0.0, 1e-4, 0.003, 0.18, 0.5, 1.0, 1.2, 4.0,
        ] {
            let back = srgb_decode(srgb_encode(value));
            assert!(
                (back - value).abs() <= CLOSE * value.abs().max(1.0),
                "{value} → {back}"
            );
        }
    }

    #[test]
    fn negatives_are_a_sign_preserving_extension_that_keeps_zero() {
        for magnitude in [0.001, 0.02, 0.2, 1.5] {
            assert_eq!(srgb_encode(-magnitude), -srgb_encode(magnitude));
            assert_eq!(srgb_decode(-magnitude), -srgb_decode(magnitude));
        }
        // 零点不分正负：-0.0 也落在 0 上
        assert_eq!(srgb_encode(-0.0), 0.0);
        assert_eq!(srgb_decode(-0.0), 0.0);
    }

    #[test]
    fn transfer_is_monotone_across_the_extended_range() {
        let mut previous = f32::NEG_INFINITY;
        for step in -50i16..=200 {
            let value = f32::from(step) / 100.0;
            let code = srgb_encode(value);
            assert!(code > previous, "{value} 处不单调：{previous} → {code}");
            previous = code;
        }
    }
}
