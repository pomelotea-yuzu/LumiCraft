//! V3-08 · 光色段的运行时算子：明度曲线、自定义分色、四区分级与黑白混色。
//!
//! 四条共同边界（与 `curve` / `mix` 一致）：
//! 1. **中性旁路**：无效配置不建算子，`from_*` 返回 `None`，执行侧一条判断都不多做；
//! 2. **差值回写**：变换在 sRGB 代理（钳到 0…1）上求，只把前后线性增量加回工作值，
//!    因此 0…1 之外的扩展值不被覆写、不被钳平；alpha 不参与；
//! 3. **色相环最短距离**：分色权重用环上最短角距，内圈满效、过渡区平滑衰减、圈外为零；
//! 4. **三区间平滑归一**：分级用输入亮度决定暗／中／亮权重，平衡平移分界、混合改变重叠，
//!    权重恒归一且连续，零强度完全中性。
//!
//! 明度曲线例外地不走代理：它按设计 §2 用工作图线性亮度 Y 经 sRGB 编码查表，解码后
//! 向三通道各加相同亮度差，因此保留中性灰与通道差，不引入色偏。

use crate::color::{srgb_decode, srgb_encode};
use crate::curve::CurveLut;
use crate::document::ToneCurve;
use crate::light_color::{ColorGrading, CustomSplit, MonochromeMix};

/// HSL 色度闸门满效点，与 `mix` 一致（0…1 代理的 max−min）。
const CHROMA_KNEE: f32 = 0.10;
const CHROMA_EPSILON: f32 = 1e-6;
/// 八色域中心（度），与 `HueBand::ALL` 同序、与 `mix` 一致。
const HUE_CENTERS: [f32; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 280.0, 320.0];

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 明度曲线算子。全中性（单位线／缺段）时不建实例。
#[derive(Debug, Clone, PartialEq)]
pub struct LumaCurveOps {
    lut: CurveLut,
}

impl LumaCurveOps {
    #[must_use]
    pub fn from_curve(curve: Option<&ToneCurve>) -> Option<Self> {
        curve
            .filter(|curve| !curve.is_identity())
            .map(|curve| Self {
                lut: CurveLut::build(curve),
            })
    }

    /// 明度曲线的运行时查表，供 GPU 后端镜像同一条链。
    #[must_use]
    pub const fn lut(&self) -> &CurveLut {
        &self.lut
    }

    /// 对线性 RGB 施加明度曲线：Y 编码 → 查表 → 解码 → 三通道各加同一亮度差。
    pub fn apply(&self, rgb: &mut [f32; 3]) {
        let linear_y = luma(rgb);
        let code = srgb_encode(linear_y);
        let new_linear_y = srgb_decode(self.lut.eval(code));
        let delta = new_linear_y - linear_y;
        for channel in rgb.iter_mut() {
            *channel += delta;
        }
    }
}

/// 自定义分色算子：色相环最短距离权重 × 低色度闸门，三轴一次施加。
#[derive(Debug, Clone, PartialEq)]
pub struct SplitOps {
    center: f32,
    width: f32,
    softness: f32,
    hue_shift: f32,
    saturation: f32,
    lightness: f32,
}

impl SplitOps {
    #[must_use]
    pub fn from_split(split: Option<&CustomSplit>) -> Option<Self> {
        let split = split?;
        if split.is_neutral() {
            return None;
        }
        Some(Self {
            center: f32::from(split.center_hue_deg) % 360.0,
            width: f32::from(split.width_deg),
            softness: f32::from(split.softness_deg),
            hue_shift: f32::from(split.hue_shift),
            saturation: f32::from(split.saturation) / 100.0,
            lightness: f32::from(split.lightness) / 100.0,
        })
    }

    /// 运行时参数：中心、宽度、软度、色相偏移（度）、饱和度与明度（−1…1）。
    #[must_use]
    pub const fn params(&self) -> (f32, f32, f32, f32, f32, f32) {
        (
            self.center,
            self.width,
            self.softness,
            self.hue_shift,
            self.saturation,
            self.lightness,
        )
    }

    /// 该色相处的范围权重：内圈满效，软过渡区平滑衰减，圈外为零。
    #[must_use]
    pub fn hue_weight(&self, hue: f32) -> f32 {
        let distance = hue_distance(hue, self.center);
        if distance <= self.width {
            return 1.0;
        }
        if self.softness <= 0.0 || distance >= self.width + self.softness {
            return 0.0;
        }
        1.0 - smoothstep((distance - self.width) / self.softness)
    }

    pub fn apply(&self, rgb: &mut [f32; 3]) {
        let proxy = [
            srgb_encode(rgb[0]).clamp(0.0, 1.0),
            srgb_encode(rgb[1]).clamp(0.0, 1.0),
            srgb_encode(rgb[2]).clamp(0.0, 1.0),
        ];
        let max = proxy[0].max(proxy[1]).max(proxy[2]);
        let min = proxy[0].min(proxy[1]).min(proxy[2]);
        let chroma = max - min;
        if chroma <= CHROMA_EPSILON {
            return;
        }
        let hue = hue_degrees(&proxy, chroma);
        let weight = self.hue_weight(hue) * chroma_gate(chroma);
        if weight == 0.0 {
            return;
        }
        let (_, saturation, lightness) = hsl_of(&proxy, max, min, chroma);
        let shifted_hue = (hue + self.hue_shift * weight).rem_euclid(360.0);
        let shifted_saturation = shift_toward_bound(saturation, self.saturation * weight);
        let shifted_lightness = shift_toward_bound(lightness, self.lightness * weight);
        let mapped = hsl_to_rgb(shifted_hue, shifted_saturation, shifted_lightness);
        for (index, channel) in rgb.iter_mut().enumerate() {
            *channel += srgb_decode(mapped[index]) - srgb_decode(proxy[index]);
        }
    }
}

/// 四区分级算子。三区间权重归一且连续；黑白开启时由调用方暂停分级。
#[derive(Debug, Clone, PartialEq)]
pub struct GradingOps {
    bands: [Band; 4],
    /// 平衡平移分界：千分之一，正值整体偏向亮区。
    balance: f32,
    /// 重叠宽度：0…1，越大区间交叠越宽。
    mix: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Band {
    hue_shift: f32,
    saturation: f32,
    lightness: f32,
}

impl GradingOps {
    #[must_use]
    pub fn from_grading(grading: Option<&ColorGrading>) -> Option<Self> {
        let grading = grading?;
        if grading.is_neutral() {
            return None;
        }
        let band = |b: crate::light_color::GradeBand| Band {
            hue_shift: f32::from(b.hue_shift),
            saturation: f32::from(b.saturation) / 100.0,
            lightness: f32::from(b.lightness) / 100.0,
        };
        Some(Self {
            bands: [
                band(grading.total),
                band(grading.shadows),
                band(grading.midtones),
                band(grading.highlights),
            ],
            balance: f32::from(grading.balance_milli) / 1000.0,
            mix: f32::from(grading.mix_milli) / 1000.0,
        })
    }

    /// 运行时参数：四区（总体、阴影、中间调、高光）的色相偏移与归一后的饱和度／明度，平衡与混合。
    #[must_use]
    pub fn params(&self) -> ([[f32; 3]; 4], f32, f32) {
        let mut bands = [[0.0f32; 3]; 4];
        for (slot, band) in bands.iter_mut().zip(self.bands.iter()) {
            *slot = [band.hue_shift, band.saturation, band.lightness];
        }
        (bands, self.balance, self.mix)
    }

    /// 输入亮度 `y` 处四区的权重：总体恒 1，暗／中／亮平滑交叠且和为 1。
    #[must_use]
    pub fn zone_weights(&self, y: f32) -> [f32; 4] {
        // 分界中心随平衡平移；过渡半宽由混合控制，恒为正。
        let shift = self.balance * 0.5;
        let half = 0.10 + 0.30 * self.mix;
        let low_center = 0.25 + shift;
        let high_center = 0.75 + shift;
        let shadow = 1.0 - smoothstep((y - (low_center - half)) / (2.0 * half));
        let highlight = smoothstep((y - (high_center - half)) / (2.0 * half));
        let midtone = (1.0 - shadow - highlight).max(0.0);
        [1.0, shadow, midtone, highlight]
    }

    pub fn apply(&self, rgb: &mut [f32; 3]) {
        let proxy = [
            srgb_encode(rgb[0]).clamp(0.0, 1.0),
            srgb_encode(rgb[1]).clamp(0.0, 1.0),
            srgb_encode(rgb[2]).clamp(0.0, 1.0),
        ];
        let max = proxy[0].max(proxy[1]).max(proxy[2]);
        let min = proxy[0].min(proxy[1]).min(proxy[2]);
        let chroma = max - min;
        let (hue, saturation, lightness) = hsl_of(&proxy, max, min, chroma);
        let y = luma(rgb);
        let weights = self.zone_weights(y);

        // 色相偏移是相对旋转量：按权重线性叠加一个小角度差，再环绕到 0…360。
        // 这样避免"对每个区间的绝对色相角求加权平均"在 0/360 处的跳变。
        let mut hue_delta = 0.0f32;
        let mut saturation_delta = 0.0f32;
        let mut lightness_delta = 0.0f32;
        for (index, band) in self.bands.iter().enumerate() {
            let weight = weights[index];
            if weight == 0.0 {
                continue;
            }
            hue_delta += band.hue_shift * weight;
            saturation_delta += band.saturation * weight;
            lightness_delta += band.lightness * weight;
        }
        let shifted_hue = (hue + hue_delta).rem_euclid(360.0);
        let shifted_saturation = shift_toward_bound(saturation, saturation_delta.clamp(-1.0, 1.0));
        let shifted_lightness = shift_toward_bound(lightness, lightness_delta.clamp(-1.0, 1.0));
        let mapped = hsl_to_rgb(shifted_hue, shifted_saturation, shifted_lightness);
        let gate = chroma_gate(chroma);
        for (index, channel) in rgb.iter_mut().enumerate() {
            *channel += (srgb_decode(mapped[index]) - srgb_decode(proxy[index])) * gate;
        }
    }
}

/// 黑白混色算子：从入口彩色取亮度与色相，按八色域权重调灰度，三通道取同一灰度。
#[derive(Debug, Clone, PartialEq)]
pub struct MonoOps {
    weights: [f32; 8],
}

impl MonoOps {
    #[must_use]
    pub fn from_mono(mono: Option<&MonochromeMix>) -> Option<Self> {
        let mono = mono?;
        if !mono.enabled {
            return None;
        }
        Some(Self {
            weights: mono.weights.map(|w| f32::from(w) / 100.0),
        })
    }

    /// 八个色域的灰度权重（已除以 100），供 GPU 后端镜像同一条链。
    #[must_use]
    pub const fn weights(&self) -> [f32; 8] {
        self.weights
    }

    /// 八色域权重按色相环插值，与 `mix` 的两相邻中心混合一致。
    #[must_use]
    pub fn weight_at_hue(&self, hue: f32) -> f32 {
        let (low, high, t) = band_pair(hue);
        self.weights[low] * (1.0 - t) + self.weights[high] * t
    }

    pub fn apply(&self, rgb: &mut [f32; 3]) {
        let proxy = [
            srgb_encode(rgb[0]).clamp(0.0, 1.0),
            srgb_encode(rgb[1]).clamp(0.0, 1.0),
            srgb_encode(rgb[2]).clamp(0.0, 1.0),
        ];
        let max = proxy[0].max(proxy[1]).max(proxy[2]);
        let min = proxy[0].min(proxy[1]).min(proxy[2]);
        let chroma = max - min;
        let gray_code = luma(&proxy);
        if chroma <= CHROMA_EPSILON {
            // 灰像素直接取亮度灰度。
            let gray = srgb_decode(gray_code);
            for channel in rgb.iter_mut() {
                *channel = gray;
            }
            return;
        }
        let hue = hue_degrees(&proxy, chroma);
        let weight = self.weight_at_hue(hue) * chroma_gate(chroma);
        // 正权重把灰度推向白端，负权重推向黑端，按到端点的余量计算，±1 恰好到达端点。
        let gray_code = if weight >= 0.0 {
            gray_code + (1.0 - gray_code) * weight
        } else {
            gray_code * (1.0 + weight)
        };
        let gray = srgb_decode(gray_code.clamp(0.0, 1.0));
        for channel in rgb.iter_mut() {
            *channel = gray;
        }
    }
}

// ---- 共享的 HSL / 色相环工具（与 mix 同口径，独立实现避免跨模块耦合） ----

fn luma(rgb: &[f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn chroma_gate(chroma: f32) -> f32 {
    smoothstep((chroma / CHROMA_KNEE).min(1.0))
}

fn hue_degrees(proxy: &[f32; 3], chroma: f32) -> f32 {
    let [r, g, b] = *proxy;
    let sector = if r >= g && r >= b {
        (g - b) / chroma
    } else if g >= b {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    (sector.rem_euclid(6.0) * 60.0).min(360.0 - f32::EPSILON)
}

fn hsl_of(proxy: &[f32; 3], max: f32, min: f32, chroma: f32) -> (f32, f32, f32) {
    let hue = hue_degrees(proxy, chroma);
    let lightness = f32::midpoint(max, min);
    let denominator = 1.0 - (2.0 * lightness - 1.0).abs();
    let saturation = if denominator <= CHROMA_EPSILON {
        0.0
    } else {
        (chroma / denominator).clamp(0.0, 1.0)
    };
    (hue, saturation, lightness)
}

fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).rem_euclid(360.0);
    d.min(360.0 - d)
}

fn band_pair(hue: f32) -> (usize, usize, f32) {
    for index in 1..HUE_CENTERS.len() {
        if hue < HUE_CENTERS[index] {
            let low = HUE_CENTERS[index - 1];
            let span = HUE_CENTERS[index] - low;
            return (index - 1, index, (hue - low) / span);
        }
    }
    (7, 0, (hue - HUE_CENTERS[7]) / (360.0 - HUE_CENTERS[7]))
}

fn shift_toward_bound(value: f32, amount: f32) -> f32 {
    let moved = if amount >= 0.0 {
        value + (1.0 - value) * amount
    } else {
        value * (1.0 + amount)
    };
    moved.clamp(0.0, 1.0)
}

fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue / 60.0;
    let second = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = if sector < 1.0 {
        (chroma, second, 0.0)
    } else if sector < 2.0 {
        (second, chroma, 0.0)
    } else if sector < 3.0 {
        (0.0, chroma, second)
    } else if sector < 4.0 {
        (0.0, second, chroma)
    } else if sector < 5.0 {
        (second, 0.0, chroma)
    } else {
        (chroma, 0.0, second)
    };
    let base = lightness - chroma / 2.0;
    [r + base, g + base, b + base]
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::*;
    use crate::document::CurvePoint;

    fn curve(points: &[(u16, u16)]) -> ToneCurve {
        ToneCurve {
            interpolation: crate::CurveInterpolation::default(),
            points: points.iter().map(|&(x, y)| CurvePoint { x, y }).collect(),
        }
    }

    #[test]
    fn luma_curve_lifts_neutral_gray_without_color_cast() {
        let ops =
            LumaCurveOps::from_curve(Some(&curve(&[(0, 0), (2048, 2600), (4096, 4096)]))).unwrap();
        let mut gray = [0.2, 0.2, 0.2];
        ops.apply(&mut gray);
        assert!(gray[0] > 0.2, "中间调被抬高");
        assert_eq!(gray[0], gray[1]);
        assert_eq!(gray[1], gray[2], "灰阶曲线不偏色");
    }

    #[test]
    fn luma_curve_preserves_neutral_and_channel_differences() {
        assert!(LumaCurveOps::from_curve(None).is_none());
        assert!(LumaCurveOps::from_curve(Some(&curve(&[(0, 0), (4096, 4096)]))).is_none());
        let ops =
            LumaCurveOps::from_curve(Some(&curve(&[(0, 0), (2048, 2600), (4096, 4096)]))).unwrap();
        let before = [0.3f32, 0.4, 0.5];
        let mut after = before;
        ops.apply(&mut after);
        // 三通道加同一个增量，通道差保持不变。
        let delta = after[0] - before[0];
        assert!((after[1] - before[1] - delta).abs() < 1e-5);
        assert!((after[2] - before[2] - delta).abs() < 1e-5);
    }

    #[test]
    fn split_weight_is_full_inside_soft_outside_and_zero_far() {
        let split = CustomSplit {
            center_hue_deg: 240,
            width_deg: 20,
            softness_deg: 20,
            hue_shift: 10,
            ..CustomSplit::default()
        };
        let ops = SplitOps::from_split(Some(&split)).unwrap();
        assert_eq!(ops.hue_weight(240.0), 1.0);
        assert_eq!(ops.hue_weight(260.0), 1.0, "内圈边界仍满效");
        let mid = ops.hue_weight(270.0);
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        assert_eq!(ops.hue_weight(280.0), 0.0, "过渡区外为零");
        // 环回绕：0° 到 360° 是最近的。
        assert_eq!(ops.hue_weight(359.0), 0.0);
    }

    #[test]
    fn split_changes_only_target_hue_and_neutral_is_bypassed() {
        let mut split = CustomSplit {
            center_hue_deg: 240,
            width_deg: 30,
            softness_deg: 20,
            hue_shift: 30,
            ..CustomSplit::default()
        };
        let ops = SplitOps::from_split(Some(&split)).unwrap();
        // 纯蓝色相旋转 30° 应把红分量推起来。
        let blue = [0.0f32, 0.0, 1.0];
        let mut out = blue;
        ops.apply(&mut out);
        assert!(out[0] > 0.0, "蓝色色相被旋转");
        // 红色不在范围内，逐位不变。
        let red = [1.0f32, 0.0, 0.0];
        let mut red_out = red;
        ops.apply(&mut red_out);
        assert_eq!(red_out, red);
        split.saturation = 0;
        split.hue_shift = 0;
        split.lightness = 0;
        assert!(SplitOps::from_split(Some(&split)).is_none());
    }

    #[test]
    fn grading_weights_are_normalized_and_monotone_with_balance() {
        let mut grading = ColorGrading::default();
        grading.shadows.lightness = 20;
        let ops = GradingOps::from_grading(Some(&grading)).unwrap();
        for y in [0.0, 0.2, 0.5, 0.8, 1.0] {
            let w = ops.zone_weights(y);
            assert!((w[1] + w[2] + w[3] - 1.0).abs() < 1e-5, "y={y}: {w:?}");
        }
        let dark = ops.zone_weights(0.1)[1];
        let bright = ops.zone_weights(0.9)[1];
        assert!(dark > bright, "暗部阴影权重更高");
        // 平衡平移分界：正平衡把分界推向亮部，同一中灰落入更强的阴影范围。
        let mut balanced = grading;
        balanced.balance_milli = 500;
        let ops_b = GradingOps::from_grading(Some(&balanced)).unwrap();
        assert!(ops_b.zone_weights(0.5)[1] > ops.zone_weights(0.5)[1]);
    }

    #[test]
    fn grading_neutral_is_bypassed() {
        assert!(GradingOps::from_grading(None).is_none());
        assert!(GradingOps::from_grading(Some(&ColorGrading::default())).is_none());
    }

    #[test]
    fn mono_makes_rgb_equal_and_gray_is_inert() {
        let mono = MonochromeMix {
            enabled: true,
            weights: [20; 8],
        };
        let ops = MonoOps::from_mono(Some(&mono)).unwrap();
        let mut colored = [0.6f32, 0.3, 0.1];
        ops.apply(&mut colored);
        assert_eq!(colored[0], colored[1]);
        assert_eq!(colored[1], colored[2], "黑白后三通道同一灰度");
        assert!(MonoOps::from_mono(Some(&MonochromeMix::default())).is_none());
    }

    #[test]
    fn mono_weight_interpolates_between_adjacent_hue_centers() {
        let mono = MonochromeMix {
            enabled: true,
            weights: [100, 0, 0, 0, 0, 0, 0, 0],
        };
        let ops = MonoOps::from_mono(Some(&mono)).unwrap();
        assert!((ops.weight_at_hue(0.0) - 1.0).abs() < 1e-5);
        assert!((ops.weight_at_hue(30.0)).abs() < 1e-5);
        let mid = ops.weight_at_hue(15.0);
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
    }

    #[test]
    fn extended_values_survive_split_and_grading() {
        let split = CustomSplit {
            center_hue_deg: 240,
            width_deg: 30,
            hue_shift: 10,
            ..CustomSplit::default()
        };
        let mut extended = [0.0f32, 0.0, 1.6];
        SplitOps::from_split(Some(&split))
            .unwrap()
            .apply(&mut extended);
        assert!(extended[2] > 1.0, "扩展值不被代理覆写");
        let mut grading = ColorGrading::default();
        grading.highlights.lightness = 20;
        GradingOps::from_grading(Some(&grading))
            .unwrap()
            .apply(&mut extended);
        assert!(extended.iter().all(|v| v.is_finite()));
    }
}
