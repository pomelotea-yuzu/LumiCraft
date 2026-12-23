//! 八色域颜色混合算子（C06 T05，设计 §D2）。
//!
//! 语义固定为四条：
//! 1. **只混合夹住输入色相的两个相邻中心**：八个色相中心（0/30/60/120/180/240/280/320°）
//!    把环切成八段，任一色相落在其中一段里，权重用平滑曲线在两端互补，所以色域边界与
//!    红点回绕处都不跳变；
//! 2. **三轴一次应用**：色相、饱和度、明度先按同一组权重合成一个有效调整，再对像素施加
//!    一次——不是逐色域各推一遍；
//! 3. **按剩余量变动**：正向调整拿"到上端还剩多少"作幅度，负向拿"当前值"作幅度，
//!    因此 ±100 恰好走到 0 或 1，不会先冲出去再钳回来；
//! 4. **低色度衰减**：以 sRGB 代理的绝对色度（max − min）作闸门，0 到 0.10 平滑升到全效。
//!    黑白灰的色度为 0，天然不参与；接近黑白时效果连续趋零。
//!
//! 结果以**差值**加回工作值：变换在 sRGB 代理（钳到 0…1）上求，只把变换前后的线性增量
//! 叠加到原像素上。因此 0…1 之外的扩展值不会被代理覆写，也不会被钳平；alpha 不参与。

use crate::color::{srgb_decode, srgb_encode};
use crate::document::{BandAdjust, ColorMix, HueBand};

/// 色度闸门的满效点：sRGB 代理的 max − min 达到它时不再衰减。
const CHROMA_KNEE: f32 = 0.10;

/// 色度低于它就当纯灰处理（HSL 的色相与饱和度在 0 处无定义）。
const CHROMA_EPSILON: f32 = 1e-6;

/// 八个色相中心（度），顺序与 [`HueBand::ALL`] 一致。
const HUE_CENTERS: [f32; 8] = [0.0, 30.0, 60.0, 120.0, 180.0, 240.0, 280.0, 320.0];

/// 八色域混合的运行时算子。全中性时不存在实例（[`Self::from_mix`] 返回 `None`）。
#[derive(Debug, Clone, PartialEq)]
pub struct ColorMixOps {
    bands: [BandAdjust; 8],
}

impl ColorMixOps {
    /// 从文档切片建算子；八个色域全零时返回 `None`，调用方据此旁路。
    #[must_use]
    pub fn from_mix(mix: &ColorMix) -> Option<Self> {
        if mix.is_neutral() {
            return None;
        }
        let mut bands = [BandAdjust::NEUTRAL; 8];
        for (index, (_, adjust)) in mix.iter().enumerate() {
            bands[index] = adjust;
        }
        Some(Self { bands })
    }

    /// 八个色域的原始调整（按 `HueBand::ALL` 顺序），供 GPU 后端镜像同一条链。
    #[must_use]
    pub const fn bands(&self) -> [BandAdjust; 8] {
        self.bands
    }

    /// 施加到线性 RGB。
    pub fn apply(&self, rgb: &mut [f32; 3]) {
        // sRGB 代理：编码后钳到 0…1。HSL 只在正常码值范围里有定义。
        let proxy = [
            srgb_encode(rgb[0]).clamp(0.0, 1.0),
            srgb_encode(rgb[1]).clamp(0.0, 1.0),
            srgb_encode(rgb[2]).clamp(0.0, 1.0),
        ];
        let max = proxy[0].max(proxy[1]).max(proxy[2]);
        let min = proxy[0].min(proxy[1]).min(proxy[2]);
        let chroma = max - min;
        if chroma <= CHROMA_EPSILON {
            // 黑白灰：色度为 0，闸门也是 0，原样返回（不来回编码）
            return;
        }
        let gate = chroma_gate(chroma);
        let (hue, saturation, lightness) = hsl_of(&proxy, max, min, chroma);
        let (low, high, span_t) = band_pair(hue);
        let upper = smoothstep(span_t);
        let lower_weight = 1.0 - upper;

        let low_adjust = self.bands[slot(low)];
        let high_adjust = self.bands[slot(high)];
        let weight = |get: fn(&BandAdjust) -> i16| {
            let low_value = f32::from(get(&low_adjust));
            let high_value = f32::from(get(&high_adjust));
            (low_value * lower_weight + high_value * upper) * gate
        };
        // 单位：色相为度，饱和度与明度为 −1…1 的比例
        let hue_shift = weight(|adjust| adjust.hue_shift);
        let saturation_shift = weight(|adjust| adjust.saturation) / 100.0;
        let lightness_shift = weight(|adjust| adjust.lightness) / 100.0;
        if hue_shift == 0.0 && saturation_shift == 0.0 && lightness_shift == 0.0 {
            // 两段都中性，或色度闸门把幅度压到 0：不触碰像素
            return;
        }

        let shifted_hue = (hue + hue_shift).rem_euclid(360.0);
        let shifted_saturation = shift_toward_bound(saturation, saturation_shift);
        let shifted_lightness = shift_toward_bound(lightness, lightness_shift);
        let mapped = hsl_to_rgb(shifted_hue, shifted_saturation, shifted_lightness);

        // 差值回写：只叠加变换前后的线性增量，扩展值与 alpha 都不动
        for (index, channel) in rgb.iter_mut().enumerate() {
            *channel += srgb_decode(mapped[index]) - srgb_decode(proxy[index]);
        }
    }
}

/// 色度闸门：0 处为 0，`CHROMA_KNEE` 处为 1，中间用平滑曲线。
fn chroma_gate(chroma: f32) -> f32 {
    smoothstep((chroma / CHROMA_KNEE).min(1.0))
}

/// 平滑权重曲线：`t` 在 0…1 上单调，两端导数为 0，因此色域交界处没有折角。
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 按剩余量变动：正向走向上端，负向走向 0，±1 恰好抵达端点。
fn shift_toward_bound(value: f32, amount: f32) -> f32 {
    let moved = if amount >= 0.0 {
        value + (1.0 - value) * amount
    } else {
        value * (1.0 + amount)
    };
    moved.clamp(0.0, 1.0)
}

/// sRGB 代理的色相（度，0…360）与 H/S/L。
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

/// 色相角：以最大分量的位置定扇区，`rem_euclid` 收掉负值。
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

/// 夹住输入色相的两个相邻色域，以及在这段里的位置比例（0…1）。
fn band_pair(hue: f32) -> (HueBand, HueBand, f32) {
    let bands = HueBand::ALL;
    for index in 1..HUE_CENTERS.len() {
        if hue < HUE_CENTERS[index] {
            let low = HUE_CENTERS[index - 1];
            let span = HUE_CENTERS[index] - low;
            return (bands[index - 1], bands[index], (hue - low) / span);
        }
    }
    // 320° 以上：洋红接回红点，跨度 40°（360 − 320）
    (
        HueBand::Magenta,
        HueBand::Red,
        (hue - HUE_CENTERS[7]) / (360.0 - HUE_CENTERS[7]),
    )
}

/// 色域在 [`HueBand::ALL`] 里的位置，与 [`HUE_CENTERS`] 同序。
fn slot(band: HueBand) -> usize {
    HueBand::ALL
        .iter()
        .position(|candidate| *candidate == band)
        .unwrap_or(0)
}

/// HSL → sRGB 码值（0…1）。`hue` 已在 0…360，`sat` 与 `light` 在 0…1。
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
    #![allow(clippy::unwrap_used, clippy::float_cmp, clippy::cast_precision_loss)]

    use super::{ColorMixOps, HUE_CENTERS, band_pair, chroma_gate, hsl_of, hsl_to_rgb};
    use crate::color::{srgb_decode, srgb_encode};
    use crate::document::{BandAdjust, ColorMix, HueBand};

    /// 线性 RGB → 码值（测试里用来构造 sRGB 代理色）。
    fn code(rgb: [f32; 3]) -> [f32; 3] {
        [
            srgb_encode(rgb[0]),
            srgb_encode(rgb[1]),
            srgb_encode(rgb[2]),
        ]
    }

    /// 码值 → 线性 RGB。
    fn linear(rgb: [f32; 3]) -> [f32; 3] {
        [
            srgb_decode(rgb[0]),
            srgb_decode(rgb[1]),
            srgb_decode(rgb[2]),
        ]
    }

    fn single_band(band: HueBand, adjust: BandAdjust) -> ColorMixOps {
        let mut mix = ColorMix::default();
        mix.set(band, adjust);
        ColorMixOps::from_mix(&mix).expect("非中性必然建出算子")
    }

    fn adjust(hue_shift: i16, saturation: i16, lightness: i16) -> BandAdjust {
        BandAdjust {
            hue_shift,
            saturation,
            lightness,
        }
    }

    #[test]
    fn neutral_mix_is_bypassed_and_one_band_activates() {
        assert!(ColorMixOps::from_mix(&ColorMix::default()).is_none());
        let ops = single_band(HueBand::Blue, adjust(0, 10, 0));
        // 只动蓝色域时，蓝色以外（比如红色）逐位不变
        let mut red = linear([0.8, 0.1, 0.1]);
        let before = red;
        ops.apply(&mut red);
        assert_eq!(red, before, "非相邻色域不得被改动");
    }

    #[test]
    fn hue_centers_match_the_document_ring() {
        for (index, band) in HueBand::ALL.into_iter().enumerate() {
            assert_eq!(
                HUE_CENTERS[index],
                f32::from(band.center_degrees()),
                "{} 的中心与文档不一致",
                band.as_str()
            );
        }
    }

    #[test]
    fn chroma_gate_is_zero_at_gray_and_full_at_the_knee() {
        assert_eq!(chroma_gate(0.0), 0.0);
        assert_eq!(chroma_gate(0.10), 1.0);
        assert_eq!(chroma_gate(1.0), 1.0);
        // 0.05 是闸门半程，结果在 0…1 之间且随色度单调
        let half = chroma_gate(0.05);
        assert!(half > 0.4 && half < 0.6, "{half}");
        let mut previous = -1.0;
        for step in 0..=20 {
            let value = chroma_gate(step as f32 / 200.0);
            assert!(value >= previous, "闸门必须单调");
            previous = value;
        }
    }

    #[test]
    fn sky_blue_saturates_on_the_blue_band_only() {
        // 蓝天：码值约 (0.35, 0.55, 0.85)，色相约 216°，落在青→蓝段里
        let sky = linear([0.35, 0.55, 0.85]);
        let ops = single_band(HueBand::Blue, adjust(0, 100, 0));
        let mut out = sky;
        ops.apply(&mut out);
        let proxy = code(out);
        let (_, before_sat, _) = {
            let c = code(sky);
            let max = c[0].max(c[1]).max(c[2]);
            let min = c[0].min(c[1]).min(c[2]);
            hsl_of(&c, max, min, max - min)
        };
        let max = proxy[0].max(proxy[1]).max(proxy[2]);
        let min = proxy[0].min(proxy[1]).min(proxy[2]);
        let (_, after_sat, after_light) = hsl_of(&proxy, max, min, max - min);
        assert!(after_sat > before_sat, "饱和度 +100 必须提高饱和度");
        assert!((after_light - 0.6).abs() < 0.01, "明度不该被动");
        // 蓝色分量仍是最大，色相没跑掉
        assert!(proxy[2] > proxy[0] && proxy[2] > proxy[1]);
    }

    #[test]
    fn hue_shift_moves_blue_toward_purple_and_back() {
        let blue = code([0.0, 0.0, 1.0]); // 纯蓝，色相 240°，色度 1（闸门全开）
        let forward = single_band(HueBand::Blue, adjust(30, 0, 0));
        let backward = single_band(HueBand::Blue, adjust(-30, 0, 0));
        let mut up = linear(blue);
        forward.apply(&mut up);
        let mut down = linear(blue);
        backward.apply(&mut down);
        let hue_of = |rgb: [f32; 3]| {
            let c = code(rgb);
            let max = c[0].max(c[1]).max(c[2]);
            let min = c[0].min(c[1]).min(c[2]);
            hsl_of(&c, max, min, max - min).0
        };
        // 240° 处权重全在蓝色域，闸门为 1：正好 ±30°
        assert!((hue_of(up) - 270.0).abs() < 0.2, "{}", hue_of(up));
        assert!((hue_of(down) - 210.0).abs() < 0.2, "{}", hue_of(down));
    }

    #[test]
    fn lightness_axes_move_toward_white_and_black() {
        let sky = linear([0.35, 0.55, 0.85]);
        let mut lighter = sky;
        single_band(HueBand::Blue, adjust(0, 0, 100)).apply(&mut lighter);
        let mut darker = sky;
        single_band(HueBand::Blue, adjust(0, 0, -100)).apply(&mut darker);
        let luma = |rgb: [f32; 3]| 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        assert!(luma(lighter) > luma(sky), "明度 +100 必须变亮");
        assert!(luma(darker) < luma(sky), "明度 −100 必须变暗");
        // −100 是"按当前值走到 0"，不会把颜色翻到另一侧
        for channel in darker {
            assert!(channel >= 0.0);
        }
    }

    #[test]
    fn gray_and_near_extremes_are_inert() {
        let ops = single_band(HueBand::Blue, adjust(30, 100, 100));
        // 中性灰：逐位不变
        let mut gray = [0.18, 0.18, 0.18];
        let before = gray;
        ops.apply(&mut gray);
        assert_eq!(gray, before, "中性灰不参与");
        // 近黑与近白：仍有极微弱响应，但远小于满色度
        let near_black = linear([0.02, 0.015, 0.01]);
        let mut black_out = near_black;
        ops.apply(&mut black_out);
        let mut full = linear([0.35, 0.55, 0.85]);
        let full_before = full;
        ops.apply(&mut full);
        let black_delta: f32 = (0..3).map(|i| (black_out[i] - near_black[i]).abs()).sum();
        let full_delta: f32 = (0..3).map(|i| (full[i] - full_before[i]).abs()).sum();
        assert!(
            black_delta < full_delta * 0.05,
            "近黑 {black_delta} 应远小于满色度 {full_delta}"
        );
        // 近白同理：蓝通道没多少余量，饱和度拉不上来
        let near_white = linear([0.95, 0.97, 1.0]);
        let mut white_out = near_white;
        ops.apply(&mut white_out);
        let white_delta: f32 = (0..3).map(|i| (white_out[i] - near_white[i]).abs()).sum();
        assert!(
            white_delta < full_delta * 0.6,
            "近白 {white_delta} vs {full_delta}"
        );
    }

    #[test]
    fn band_weights_are_continuous_across_every_boundary_and_the_red_wrap() {
        let ops = single_band(HueBand::Blue, adjust(20, 60, -30));
        let render = |hue: f32| {
            let rgb = linear(hsl_to_rgb(hue % 360.0, 0.7, 0.5));
            let mut out = rgb;
            ops.apply(&mut out);
            out
        };
        // 每个交界（含 320°→0° 的回绕）两侧 0.001° 内必须几乎无差：
        // 真跳变会在一个色域边界上留下远大于此的台阶
        for boundary in [0.0f32, 30.0, 60.0, 120.0, 180.0, 240.0, 280.0, 320.0, 360.0] {
            let before = render(boundary - 0.001);
            let after = render(boundary + 0.001);
            let delta: f32 = (0..3).map(|i| (before[i] - after[i]).abs()).sum();
            assert!(delta < 1e-4, "{boundary}° 处有台阶：{delta}");
        }
        // 整圈粗扫：相邻 0.5° 之间也不允许出现大跨度
        let mut previous: Option<[f32; 3]> = None;
        let mut largest = 0.0f32;
        for step in 0..=720 {
            let out = render(step as f32 * 0.5);
            if let Some(last) = previous {
                let delta: f32 = (0..3).map(|i| (out[i] - last[i]).abs()).sum();
                largest = largest.max(delta);
            }
            previous = Some(out);
        }
        assert!(largest < 0.02, "环上相邻步进过大：{largest}");
    }

    #[test]
    fn adjacent_bands_share_one_weighted_adjustment() {
        // 45° 落在橙→黄段的中点：权重各一半，两边都设 +100 时有效幅度就是 100，
        // 饱和度按剩余量走到 1——而不是各推一次、叠加成两倍
        let (low, high, t) = band_pair(45.0);
        assert_eq!((low, high), (HueBand::Orange, HueBand::Yellow));
        assert!((t - 0.5).abs() < 1e-6);
        let mut mix = ColorMix::default();
        mix.set(HueBand::Orange, adjust(0, 100, 0));
        mix.set(HueBand::Yellow, adjust(0, 100, 0));
        let ops = ColorMixOps::from_mix(&mix).unwrap();
        let source = linear(hsl_to_rgb(45.0, 0.4, 0.5));
        let mut out = source;
        ops.apply(&mut out);
        let c = code(out);
        let max = c[0].max(c[1]).max(c[2]);
        let min = c[0].min(c[1]).min(c[2]);
        let (_, saturation, lightness) = hsl_of(&c, max, min, max - min);
        assert!(
            (saturation - 1.0).abs() < 1e-3,
            "有效幅度应为 100：{saturation}"
        );
        assert!((lightness - 0.5).abs() < 1e-3);

        // 只有橙色域参与时，权重是 0.5：饱和度只走到 0.7
        let single = single_band(HueBand::Orange, adjust(0, 100, 0));
        let mut half = source;
        single.apply(&mut half);
        let c = code(half);
        let max = c[0].max(c[1]).max(c[2]);
        let min = c[0].min(c[1]).min(c[2]);
        let (_, saturation, _) = hsl_of(&c, max, min, max - min);
        assert!((saturation - 0.7).abs() < 1e-3, "{saturation}");
    }

    #[test]
    fn single_band_effect_ramps_down_toward_the_neighbour_boundary() {
        // 蓝色域设置，色相从 240° 走到 280°：蓝色权重平滑降到 0
        let ops = single_band(HueBand::Blue, adjust(0, 100, 0));
        let effect = |hue: f32| {
            let source = linear(hsl_to_rgb(hue, 0.5, 0.5));
            let mut out = source;
            ops.apply(&mut out);
            (0..3).map(|i| (out[i] - source[i]).abs()).sum::<f32>()
        };
        let at_center = effect(240.0);
        let three_quarters = effect(270.0);
        let at_boundary = effect(279.9);
        assert!(at_center > three_quarters, "越靠近界越弱");
        assert!(three_quarters > at_boundary);
        assert_eq!(effect(280.0), 0.0, "到了邻域中心必须完全让位");
    }

    #[test]
    fn three_axes_are_applied_once_from_the_original_hue_and_extended_values_survive() {
        let ops = single_band(HueBand::Blue, adjust(20, 0, -20));
        // 扩展工作值：纯蓝的蓝通道超过 1，代理被钳到 1 求色相；差值回写后余量保留
        let mut extended = [0.0f32, 0.0, 1.6];
        let before = extended;
        ops.apply(&mut extended);
        assert!(extended[2] > 1.0, "扩展值不得被代理覆写或钳平");
        assert!(extended[2] < before[2], "明度下调应把蓝通道的码值压低");
        assert!(extended[0] > 0.0, "色相偏移把红分量推起来");
        // 负值分量同样保留符号：低通道不进代理，不被钳成 0
        let mut negative = [-0.05f32, 0.2, 0.6];
        single_band(HueBand::Cyan, adjust(-30, 0, 0)).apply(&mut negative);
        assert!(negative[0] < 0.0, "负值分量不得被钳平");
    }

    #[test]
    fn each_band_leaves_the_far_side_of_the_ring_alone() {
        // 逐个色域验证：只影响自己所在的两段，隔一个中心就不动
        for band in HueBand::ALL {
            let ops = single_band(band, adjust(25, 80, -40));
            let center = f32::from(band.center_degrees());
            // 隔一个色域的中心（相隔 ≥2 段）
            let far = linear(hsl_to_rgb((center + 120.0) % 360.0, 0.6, 0.45));
            let mut out = far;
            ops.apply(&mut out);
            assert_eq!(out, far, "{} 影响了 120° 外的色块", band.as_str());
        }
    }
}
