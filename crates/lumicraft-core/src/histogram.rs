//! V3-08 · 直方图与黑白端点统计（设计 §3）。
//!
//! 从送显前的浮点工作图上有界采样，流式累计亮度与 RGB 的 256 箱。口径固定：
//! - 排箱用 sRGB 编码后的码值 `[0,1) → 0..255`；码值 `<0` 与 `>=1` 分别计入
//!   `below` / `above` 端外计数，不折叠进首末箱（审阅 R3）；
//! - 每像素按 alpha 加权；`alpha <= 0` 完全跳过（构图空白、透明边缘不进统计）；
//! - 采样步长有界：大图按固定上限跳采，统计是「成片取景 · 近似」，放大到 100%
//!   由前端切换为「当前视口」，这里只负责给定工作图的统计。
//!
//! 这是纯函数模块：不持有帧、不记历史，切图／对照时不复用旧结果由调用方按票据保证。

use serde::{Deserialize, Serialize};

use crate::color::srgb_encode;
use crate::work::WorkingImage;

/// 每通道箱数。
pub const BINS: usize = 256;
/// 默认最多采样的像素数：超过则按步长跳采，控制辅助计算成本。
pub const DEFAULT_SAMPLE_LIMIT: u64 = 120_000;

/// 单个通道的统计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelStats {
    /// 256 个箱，按 alpha 加权的计数（f64，避免溢出与精度丢失）。
    #[serde(with = "bins_serde")]
    pub bins: [f64; BINS],
    /// 编码码值 < 0 的端外加权计数。
    pub below: f64,
    /// 编码码值 >= 1 的端外加权计数。
    pub above: f64,
}

impl Default for ChannelStats {
    fn default() -> Self {
        Self {
            bins: [0.0; BINS],
            below: 0.0,
            above: 0.0,
        }
    }
}

impl ChannelStats {
    fn add(&mut self, code: f32, weight: f64) {
        if code < 0.0 {
            self.below += weight;
        } else if code >= 1.0 {
            self.above += weight;
        } else {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "code ∈ [0,1)，乘 256 后落在 0..255"
            )]
            let index = (code * 256.0_f32) as usize;
            self.bins[index.min(BINS - 1)] += weight;
        }
    }

    /// 有效样本总权重（箱内 + 端外）。
    #[must_use]
    pub fn total(&self) -> f64 {
        self.bins.iter().sum::<f64>() + self.below + self.above
    }
}

/// serde 对定长数组只在小长度上实现，这里显式按序列读写 256 箱。
mod bins_serde {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        bins: &[f64; super::BINS],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(bins.iter())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[f64; super::BINS], D::Error> {
        let values = Vec::<f64>::deserialize(deserializer)?;
        let mut bins = [0.0f64; super::BINS];
        if values.len() != super::BINS {
            return Err(serde::de::Error::custom("histogram bin count"));
        }
        bins.copy_from_slice(&values);
        Ok(bins)
    }
}

/// 一帧的直方图统计。
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct HistogramStats {
    /// 加权样本总权重（全通道相同，取 alpha 之和）。
    pub sample_weight: f64,
    /// 亮度 Y（工作图线性亮度的 sRGB 编码）统计。
    pub luma: ChannelStats,
    /// 红通道统计。
    pub red: ChannelStats,
    /// 绿通道统计。
    pub green: ChannelStats,
    /// 蓝通道统计。
    pub blue: ChannelStats,
    /// 亮度到达参考白（Y 线性值 >= 1）的加权计数。
    pub clipped_white: f64,
    /// 亮度到达参考黑（Y 线性值 <= 0）的加权计数。
    pub clipped_black: f64,
    /// 实际采样到的像素数。
    pub sampled: u64,
}

impl HistogramStats {
    #[must_use]
    pub const fn has_samples(&self) -> bool {
        self.sample_weight > 0.0
    }
}

/// 按像素上限推导跳采步长（至少 1）。
#[must_use]
fn stride_for(width: u32, height: u32, limit: u64) -> u64 {
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    (pixels / limit.max(1) + 1).max(1)
}

/// 从工作图累计直方图。返回统计；完全透明或空图时 `has_samples()` 为 false。
#[must_use]
pub fn accumulate(image: &WorkingImage) -> HistogramStats {
    accumulate_with_limit(image, DEFAULT_SAMPLE_LIMIT)
}

/// 带显式采样上限的累计，供测试与不同预算场景使用。
#[must_use]
pub fn accumulate_with_limit(image: &WorkingImage, limit: u64) -> HistogramStats {
    let mut stats = HistogramStats::default();
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return stats;
    }
    let stride = stride_for(width, height, limit);
    let mut index = 0u64;
    for y in 0..height {
        for x in 0..width {
            if !index.is_multiple_of(stride) {
                index += 1;
                continue;
            }
            index += 1;
            let Some(px) = image.pixel(x, y) else {
                continue;
            };
            let alpha = px[3];
            if alpha <= 0.0 || alpha.is_nan() || !alpha.is_finite() {
                continue;
            }
            let weight = f64::from(alpha);
            stats.sample_weight += weight;
            stats.sampled += 1;

            let linear_y = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
            stats.luma.add(srgb_encode(linear_y), weight);
            stats.red.add(srgb_encode(px[0]), weight);
            stats.green.add(srgb_encode(px[1]), weight);
            stats.blue.add(srgb_encode(px[2]), weight);
            // 黑白端点：按线性亮度到达参考端，独立记录（审阅 R3）。
            if linear_y >= 1.0 {
                stats.clipped_white += weight;
            } else if linear_y <= 0.0 {
                stats.clipped_black += weight;
            }
        }
    }
    stats
}

/// 从按固定步长压缩的像素样本累计直方图；与 `accumulate_with_limit` 同口径、同累加顺序。
///
/// `samples` 每 4 个 f32（r,g,b,a）依次对应原图线性索引 `k*stride` 处的像素；样本不足时
/// 跳过对应项，行为与逐像素采样一致。供 GPU 侧按需采样后回传小结果使用。
#[must_use]
pub fn accumulate_compacted(
    width: u32,
    height: u32,
    limit: u64,
    samples: &[f32],
) -> HistogramStats {
    let mut stats = HistogramStats::default();
    if width == 0 || height == 0 {
        return stats;
    }
    let stride = stride_for(width, height, limit);
    let mut index = 0u64;
    let mut slot = 0usize;
    for _y in 0..height {
        for _x in 0..width {
            if !index.is_multiple_of(stride) {
                index += 1;
                continue;
            }
            index += 1;
            let base = slot * 4;
            slot += 1;
            let Some(px) = samples.get(base..base + 4) else {
                continue;
            };
            let alpha = px[3];
            if alpha <= 0.0 || alpha.is_nan() || !alpha.is_finite() {
                continue;
            }
            let weight = f64::from(alpha);
            stats.sample_weight += weight;
            stats.sampled += 1;
            let linear_y = 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2];
            stats.luma.add(srgb_encode(linear_y), weight);
            stats.red.add(srgb_encode(px[0]), weight);
            stats.green.add(srgb_encode(px[1]), weight);
            stats.blue.add(srgb_encode(px[2]), weight);
            if linear_y >= 1.0 {
                stats.clipped_white += weight;
            } else if linear_y <= 0.0 {
                stats.clipped_black += weight;
            }
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::float_cmp,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        clippy::cast_possible_wrap
    )]

    use super::*;

    fn image_with(pixels: &[[f32; 4]], width: u32, height: u32) -> WorkingImage {
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for (i, px) in pixels.iter().enumerate() {
            assert!(image.set_pixel(
                (i % width as usize) as u32,
                (i / width as usize) as u32,
                *px
            ));
        }
        image
    }

    #[test]
    fn fully_transparent_has_no_samples() {
        let transparent = image_with(&[[0.5, 0.5, 0.5, 0.0], [0.2, 0.2, 0.2, -0.1]], 2, 1);
        let stats = accumulate(&transparent);
        assert!(!stats.has_samples());
        assert_eq!(stats.sampled, 0);
    }

    #[test]
    fn mid_gray_lands_in_the_middle_bin() {
        // 线性 0.18 → sRGB 编码约 0.4614 → bin 118。
        let image = image_with(&[[0.18, 0.18, 0.18, 1.0]], 1, 1);
        let stats = accumulate(&image);
        assert!(stats.has_samples());
        let luma_bin = (0.4614f32 * BINS as f32) as usize;
        assert!(stats.luma.bins[luma_bin] > 0.0, "中灰落在 {luma_bin} 箱");
        assert_eq!(stats.luma.bins.iter().sum::<f64>(), 1.0);
    }

    #[test]
    fn out_of_range_values_are_counted_separately() {
        let image = image_with(
            &[
                [-0.5, 0.2, 0.2, 1.0], // 红 < 0
                [1.8, 0.2, 0.2, 1.0],  // 红 >= 1（编码后 > 1）
            ],
            2,
            1,
        );
        let stats = accumulate(&image);
        assert_eq!(stats.red.below, 1.0);
        assert_eq!(stats.red.above, 1.0);
        assert_eq!(stats.red.bins.iter().sum::<f64>(), 0.0);
    }

    #[test]
    fn alpha_weights_the_samples() {
        let image = image_with(&[[0.5, 0.5, 0.5, 0.25], [0.5, 0.5, 0.5, 0.75]], 2, 1);
        let stats = accumulate(&image);
        assert!((stats.sample_weight - 1.0).abs() < 1e-6);
        assert!((stats.luma.total() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn endpoints_track_linear_white_and_black() {
        let image = image_with(
            &[
                [1.2, 1.2, 1.2, 1.0], // 超白
                [0.0, 0.0, 0.0, 1.0], // 纯黑
                [0.18, 0.18, 0.18, 1.0],
            ],
            3,
            1,
        );
        let stats = accumulate(&image);
        assert_eq!(stats.clipped_white, 1.0);
        assert_eq!(stats.clipped_black, 1.0);
    }

    #[test]
    fn bounded_stride_caps_sample_count() {
        let pixels: Vec<[f32; 4]> = (0..100).map(|_| [0.5, 0.5, 0.5, 1.0]).collect();
        let image = image_with(&pixels, 10, 10);
        let stats = accumulate_with_limit(&image, 20);
        assert!(stats.sampled <= 25, "sampled={}", stats.sampled);
    }
}
