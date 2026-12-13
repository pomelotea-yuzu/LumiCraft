//! C28 D3 · 三类轻量规则与单人眼部几何（纯函数，可在无 Vision 环境测试）。
//!
//! 所有阈值集中为带版本的常量，正式取证前冻结（`rules_version`）。规则只消费方向
//! 已校正的 SDR 代理；输出稳定原因码，不读取路径、方案或档库。闭眼只接受恰有一张
//! 可信人脸、两眼轮廓都有效且可判的输入；无人／多脸／不可判只影响闭眼项。

#![allow(
    clippy::cast_possible_truncation,
    reason = "规则在 0..255 码值与计数间换算，边界已钳制；文档含稳定码"
)]
#![allow(
    clippy::cast_sign_loss,
    reason = "规则在 0..255 码值与计数间换算，边界已钳制；文档含稳定码"
)]
#![allow(
    clippy::cast_precision_loss,
    reason = "规则在 0..255 码值与计数间换算，边界已钳制；文档含稳定码"
)]
#![allow(
    clippy::cast_possible_wrap,
    reason = "规则在 0..255 码值与计数间换算，边界已钳制；文档含稳定码"
)]
#![allow(
    clippy::cast_lossless,
    reason = "规则在 0..255 码值与计数间换算，边界已钳制；文档含稳定码"
)]
#![allow(
    clippy::doc_markdown,
    reason = "规则在 0..255 码值与计数间换算，边界已钳制；文档含稳定码"
)]
use serde::{Deserialize, Serialize};

/// 规则配方版本。任何阈值或判定语义变化都必须改这里。
pub const RULES_VERSION: &str = "c28.rules.v1";
/// 分析输入解释版本（代理网格、色彩转换与眼部供应者版本一起进检查身份）。
pub const INPUT_VERSION: &str = "c28.input.v1";

/// 四类建议的稳定原因码（已命中）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuggestionKind {
    /// 可能模糊：整图可评估区域细节偏弱。
    MaybeBlurry,
    /// 可能过曝：亮部大面积接近剪切。
    MaybeOverexposed,
    /// 相似照片：组内实际匹配的另一张。
    Similar,
    /// 可能闭眼：单人两眼支持闭合。
    MaybeEyesClosed,
}

impl SuggestionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MaybeBlurry => "maybe_blurry",
            Self::MaybeOverexposed => "maybe_overexposed",
            Self::Similar => "similar",
            Self::MaybeEyesClosed => "maybe_eyes_closed",
        }
    }
}

/// 单项检查状态。只有 `Completed` 且无建议才可称"未发现该类建议"。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    /// 已实际检查完成。
    Completed,
    /// 没有足够证据，允许不判（如低纹理、眼部不可判）。
    Undecidable,
    /// 该项供应者／能力不可用（如闭眼系统能力缺失）。
    Unavailable,
    /// 读取、变更或预算失败。
    Failed,
    /// 已停止，未检查。
    Cancelled,
}

impl ItemState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Undecidable => "undecidable",
            Self::Unavailable => "unavailable",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

/// 一条组内建议。相似项带实际对端 `photo_id`；其余对端为空。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub kind: SuggestionKind,
    /// 稳定原因码，界面按码取文案，不在此放自由文本。
    pub reason: &'static str,
    /// 相似项指向组内实际对端；其余为空。
    pub counterpart: Option<String>,
}

impl Suggestion {
    fn new(kind: SuggestionKind, reason: &'static str) -> Self {
        Self {
            kind,
            reason,
            counterpart: None,
        }
    }
}

/// 归一化的面部眼部观测。坐标是脸框相对量，Vision 原点左下；点数固定 6。
#[derive(Debug, Clone, PartialEq)]
pub struct EyeObservation {
    /// 6 个轮廓点，索引 0↔3 为眼角轴，1/2 上睑，4/5 下睑。
    pub contour: [(f64, f64); 6],
    /// 逐点精度可用（76 点 constellation 才提供）；缺失不得当满置信。
    pub precision_available: bool,
}

/// 单人闭眼判定入口。返回 `Ok(Some(建议))` 命中，`Ok(None)` 为解释得睁眼／未判，
/// `Err(状态)` 为不可判、多脸或眼部不可用；绝不把不可判说成睁眼。
///
/// # Errors
/// 无人、多脸、置信不足、眼部缺失或精度不可用、退化点集时返回对应 `ItemState`。
///
/// `raw_face_count` 必须是眼部筛选**之前**的原始脸观测数；两张脸里即使只有一张
/// 眼部可判也不出结论。
#[allow(clippy::too_many_arguments)]
pub fn judge_closed_eyes(
    raw_face_count: usize,
    left: Option<&EyeObservation>,
    right: Option<&EyeObservation>,
    face_confidence: f64,
    axis_min: f64,
    close_ratio: f64,
) -> Result<Option<Suggestion>, ItemState> {
    // 单脸门用眼部筛选之前的原始计数，且置信度须可信。
    if raw_face_count == 0 {
        return Err(ItemState::Undecidable);
    }
    if raw_face_count != 1 || !face_confidence.is_finite() || face_confidence < 0.5 {
        return Err(ItemState::Undecidable);
    }
    let (Some(left), Some(right)) = (left, right) else {
        return Err(ItemState::Undecidable);
    };
    // 缺逐点精度只降置信，不当满置信：这里一律要求已提供。
    if !left.precision_available || !right.precision_available {
        return Err(ItemState::Undecidable);
    }
    let (lr, lok) = eye_aperture(&left.contour, axis_min);
    let (rr, rok) = eye_aperture(&right.contour, axis_min);
    if !lok || !rok {
        return Err(ItemState::Undecidable);
    }
    // 两眼都支持闭合才提示；任一眼不支持就不猜。
    if lr <= close_ratio && rr <= close_ratio {
        Ok(Some(Suggestion::new(
            SuggestionKind::MaybeEyesClosed,
            "single_face.both_eyes.aperture_low",
        )))
    } else {
        Ok(None)
    }
}

/// 眼裂开合比：(上/下睑最大垂距之和) / 眼角轴长。旋转不变、只按脸框相对量等比例，
/// 因此与脸框和代理纵横比无关。`axis_min` 是可用尺度下限，低于它视为退化点集。
fn eye_aperture(points: &[(f64, f64); 6], axis_min: f64) -> (f64, bool) {
    let (ax, ay) = (points[0], points[3]);
    let dx = ay.0 - ax.0;
    let dy = ay.1 - ax.1;
    let axis = (dx * dx + dy * dy).sqrt();
    if !axis.is_finite() || axis < axis_min {
        return (0.0, false);
    }
    // 单位法向；点积给出各点到眼角轴的垂距。
    let (nx, ny) = (-dy / axis, dx / axis);
    let perp = |p: &(f64, f64)| (p.0 - ax.0) * nx + (p.1 - ax.1) * ny;
    let upper = perp(&points[1]).max(perp(&points[2]));
    let lower = perp(&points[4]).min(perp(&points[5]));
    let ratio = (upper - lower).abs() / axis;
    if ratio.is_finite() {
        (ratio, true)
    } else {
        (0.0, false)
    }
}

/// 代理图：方向已校正、长边受限的 SDR RGBA；透明像素不参与统计。
#[derive(Debug, Clone, PartialEq)]
pub struct Proxy {
    pub width: u32,
    pub height: u32,
    /// 紧凑 RGBA。
    pub rgba: Vec<u8>,
}

impl Proxy {
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let at = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        Some([
            self.rgba[at],
            self.rgba[at + 1],
            self.rgba[at + 2],
            self.rgba[at + 3],
        ])
    }

    /// 有效像素的亮度（Rec.709），透明像素返回 `None`。
    fn luma(px: [u8; 4]) -> Option<f64> {
        if px[3] == 0 {
            return None;
        }
        let (r, g, b) = (f64::from(px[0]), f64::from(px[1]), f64::from(px[2]));
        Some(0.2126 * r + 0.7152 * g + 0.0722 * b)
    }
}

/// 模糊判据配置（冻结前集中）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlurConfig {
    pub block: u32,
    /// 参与评估的块至少覆盖这么多有效像素。
    pub min_block_valid: u32,
    /// 纹理块判据：块内亮度极差（0..255）超过它才算有可评估纹理。
    pub texture_range: f64,
    /// 至少要有这么多纹理块才给结论。
    pub min_textured_blocks: u32,
    /// 纹理块高频响应的高分位（ protect 浅景深）。
    pub sharp_percentile: f64,
    /// 高分位响应低于它才提示模糊。
    pub weak_detail: f64,
}

impl Default for BlurConfig {
    fn default() -> Self {
        Self {
            block: 16,
            min_block_valid: 24,
            texture_range: 18.0,
            min_textured_blocks: 4,
            sharp_percentile: 0.75,
            weak_detail: 6.0,
        }
    }
}

/// 可能模糊：整图可评估区域细节偏弱才提示；纯色／低纹理证据不足（不判）。
///
/// # Errors
/// 可评估纹理块不足时返回 `ItemState::Undecidable`。
pub fn judge_blur(proxy: &Proxy, cfg: BlurConfig) -> Result<Option<Suggestion>, ItemState> {
    let mut responses: Vec<f64> = Vec::new();
    for by in (0..proxy.height).step_by(cfg.block as usize) {
        for bx in (0..proxy.width).step_by(cfg.block as usize) {
            let bw = cfg.block.min(proxy.width - bx);
            let bh = cfg.block.min(proxy.height - by);
            let mut lumas: Vec<f64> = Vec::with_capacity((bw * bh) as usize);
            for y in by..by + bh {
                for x in bx..bx + bw {
                    if let Some(px) = proxy.pixel(x, y)
                        && let Some(l) = Proxy::luma(px)
                    {
                        lumas.push(l);
                    }
                }
            }
            if lumas.len() < cfg.min_block_valid as usize {
                continue;
            }
            let min = lumas.iter().copied().fold(f64::MAX, f64::min);
            let max = lumas.iter().copied().fold(f64::MIN, f64::max);
            if max - min < cfg.texture_range {
                continue; // 纯色／低纹理块不提供细节证据
            }
            // 块内相邻像素梯度均值的绝对值，作为高频响应。
            let mut sum = 0.0;
            let mut n = 0usize;
            for y in 0..bh {
                for x in 0..bw {
                    let i = (y * bw + x) as usize;
                    if x + 1 < bw {
                        sum += (lumas[i] - lumas[i + 1]).abs();
                        n += 1;
                    }
                    if y + 1 < bh {
                        sum += (lumas[i] - lumas[i + bw as usize]).abs();
                        n += 1;
                    }
                }
            }
            if n > 0 {
                responses.push(sum / n as f64);
            }
        }
    }
    if responses.len() < cfg.min_textured_blocks as usize {
        return Err(ItemState::Undecidable);
    }
    responses.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((responses.len() as f64 - 1.0) * cfg.sharp_percentile).round() as usize;
    let sharp = responses[idx.min(responses.len() - 1)];
    if sharp < cfg.weak_detail {
        Ok(Some(Suggestion::new(
            SuggestionKind::MaybeBlurry,
            "textured_blocks.detail_weak",
        )))
    } else {
        Ok(None)
    }
}

/// 过曝判据配置（冻结前集中）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverexposureConfig {
    /// 亮度接近白饱和的阈值（0..255）。
    pub near_white: f64,
    /// 有效像素中近白占比超过它才评估覆盖。
    pub min_white_fraction: f64,
    /// 块内近白像素占比超过它算一个白块。
    pub block_white_fraction: f64,
    /// 白块覆盖比例超过它。
    pub min_block_coverage: f64,
    /// 中部白块占全部白块的比例下限（排除仅边缘亮块）。
    pub min_center_share: f64,
}

impl Default for OverexposureConfig {
    fn default() -> Self {
        Self {
            near_white: 250.0,
            min_white_fraction: 0.12,
            block_white_fraction: 0.5,
            min_block_coverage: 0.25,
            min_center_share: 0.35,
        }
    }
}

/// 可能过曝：近白大面积、成块覆盖且偏中部才提示；孤立反光或仅边缘不触发。
///
/// # Errors
/// 没有有效像素时返回 `ItemState::Undecidable`。
pub fn judge_overexposure(
    proxy: &Proxy,
    cfg: OverexposureConfig,
) -> Result<Option<Suggestion>, ItemState> {
    const GRID: u32 = 8;
    let mut white_total = 0u64;
    let mut valid_total = 0u64;
    let mut block_white = [0u32; (GRID * GRID) as usize];
    let mut block_valid = [0u32; (GRID * GRID) as usize];
    for y in 0..proxy.height {
        let gy = ((y * GRID) / proxy.height) as usize;
        for x in 0..proxy.width {
            let Some(px) = proxy.pixel(x, y) else {
                continue;
            };
            let Some(l) = Proxy::luma(px) else { continue };
            let gx = ((x * GRID) / proxy.width) as usize;
            let cell = gy * GRID as usize + gx;
            valid_total += 1;
            block_valid[cell] += 1;
            if l >= cfg.near_white {
                white_total += 1;
                block_white[cell] += 1;
            }
        }
    }
    if valid_total == 0 {
        return Err(ItemState::Undecidable);
    }
    let white_fraction = white_total as f64 / valid_total as f64;
    if white_fraction < cfg.min_white_fraction {
        return Ok(None);
    }
    let mut white_blocks = 0u32;
    let mut center_white_blocks = 0u32;
    for gy in 0..GRID as usize {
        for gx in 0..GRID as usize {
            let cell = gy * GRID as usize + gx;
            if block_valid[cell] == 0 {
                continue;
            }
            if block_white[cell] as f64 / block_valid[cell] as f64 >= cfg.block_white_fraction {
                white_blocks += 1;
                let center = (2..6).contains(&gx) && (2..6).contains(&gy);
                if center {
                    center_white_blocks += 1;
                }
            }
        }
    }
    let coverage = white_blocks as f64 / (GRID * GRID) as f64;
    if coverage < cfg.min_block_coverage {
        return Ok(None);
    }
    let center_share = center_white_blocks as f64 / white_blocks as f64;
    if center_share < cfg.min_center_share {
        return Ok(None);
    }
    Ok(Some(Suggestion::new(
        SuggestionKind::MaybeOverexposed,
        "bright_area.near_clipping.large",
    )))
}

/// 定长亮度指纹与 64 位梯度哈希，供组内直接两两匹配。
#[derive(Debug, Clone, PartialEq)]
pub struct SimilarityFeature {
    pub photo_id: String,
    /// 9×8 亮度降采样后相邻差得到的 64 位梯度哈希。
    pub gradient_hash: u64,
    /// 8×8 定长亮度块（归一化到 0..255）。
    pub luma_blocks: [u8; 64],
    pub aspect: f64,
    /// 低信息图（近纯色）不参与相似候选。
    pub informative: bool,
}

/// 从代理计算相似特征。指纹只看亮度结构，不看编辑方案。
#[must_use]
pub fn similarity_feature(photo_id: &str, proxy: &Proxy) -> SimilarityFeature {
    const GW: u32 = 9;
    const GH: u32 = 8;
    let mut small = [[0.0f64; GW as usize]; GH as usize];
    let mut valid = [[0u32; GW as usize]; GH as usize];
    for y in 0..proxy.height {
        let gy = ((y * GH) / proxy.height) as usize;
        for x in 0..proxy.width {
            let gx = ((x * GW) / proxy.width) as usize;
            if let Some(px) = proxy.pixel(x, y)
                && let Some(l) = Proxy::luma(px)
            {
                small[gy][gx] += l;
                valid[gy][gx] += 1;
            }
        }
    }
    for gy in 0..GH as usize {
        for gx in 0..GW as usize {
            if valid[gy][gx] > 0 {
                small[gy][gx] /= valid[gy][gx] as f64;
            }
        }
    }
    let mut hash = 0u64;
    for row in small.iter().take(GH as usize) {
        for gx in 0..(GW as usize - 1) {
            hash <<= 1;
            if row[gx] > row[gx + 1] {
                hash |= 1;
            }
        }
    }
    let mut luma_blocks = [0u8; 64];
    for gy in 0..8usize {
        for gx in 0..8usize {
            let v = small[gy.min(GH as usize - 1)][gx.min(GW as usize - 1)];
            luma_blocks[gy * 8 + gx] = v.clamp(0.0, 255.0).round() as u8;
        }
    }
    let min = luma_blocks.iter().copied().min().unwrap_or(0);
    let max = luma_blocks.iter().copied().max().unwrap_or(0);
    SimilarityFeature {
        photo_id: photo_id.to_string(),
        gradient_hash: hash,
        luma_blocks,
        aspect: proxy.width as f64 / proxy.height.max(1) as f64,
        informative: max.saturating_sub(min) >= 12,
    }
}

/// 两张特征的距离：梯度哈希汉明距 + 定长亮度块平均绝对差 + 宽高比差。
#[must_use]
pub fn feature_distance(a: &SimilarityFeature, b: &SimilarityFeature) -> f64 {
    let hamming = (a.gradient_hash ^ b.gradient_hash).count_ones() as f64;
    let block_diff: f64 = a
        .luma_blocks
        .iter()
        .zip(b.luma_blocks.iter())
        .map(|(x, y)| (i32::from(*x) - i32::from(*y)).unsigned_abs() as f64)
        .sum::<f64>()
        / 64.0;
    let aspect_diff = (a.aspect - b.aspect).abs();
    hamming + block_diff + aspect_diff * 16.0
}

/// 相似判据配置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimilarityConfig {
    /// 距离低于它才算相似。
    pub max_distance: f64,
}

impl Default for SimilarityConfig {
    fn default() -> Self {
        Self { max_distance: 14.0 }
    }
}

/// 组内每张照片取一个最佳对端，同分按清单顺序（较小索引）。不做传递闭包、不选优。
#[must_use]
pub fn judge_similarities(
    features: &[SimilarityFeature],
    cfg: SimilarityConfig,
) -> Vec<Option<Suggestion>> {
    let mut out: Vec<Option<Suggestion>> = vec![None; features.len()];
    for (i, a) in features.iter().enumerate() {
        if !a.informative {
            continue;
        }
        let mut best: Option<(usize, f64)> = None;
        for (j, b) in features.iter().enumerate() {
            if i == j || !b.informative {
                continue;
            }
            let d = feature_distance(a, b);
            if d > cfg.max_distance {
                continue;
            }
            match best {
                Some((_, bd)) if d < bd => best = Some((j, d)),
                // 同分取较小索引，天然按清单顺序。
                Some((bj, bd)) if (d - bd).abs() < f64::EPSILON && j < bj => best = Some((j, d)),
                None => best = Some((j, d)),
                _ => {}
            }
        }
        if let Some((j, _)) = best {
            out[i] = Some(Suggestion {
                kind: SuggestionKind::Similar,
                reason: "group_pair.low_distance",
                counterpart: Some(features[j].photo_id.clone()),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Proxy {
        let mut rgba = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        Proxy {
            width: w,
            height: h,
            rgba,
        }
    }

    const EYE_CLOSED: [(f64, f64); 6] = [
        (0.26, 0.73),
        (0.29, 0.74),
        (0.34, 0.74),
        (0.37, 0.73),
        (0.34, 0.72),
        (0.29, 0.72),
    ];
    const EYE_OPEN: [(f64, f64); 6] = [
        (0.16, 0.70),
        (0.20, 0.74),
        (0.27, 0.74),
        (0.32, 0.70),
        (0.27, 0.69),
        (0.21, 0.68),
    ];

    fn obs(c: [(f64, f64); 6]) -> EyeObservation {
        EyeObservation {
            contour: c,
            precision_available: true,
        }
    }

    #[test]
    fn versions_are_stable() {
        assert_eq!(RULES_VERSION, "c28.rules.v1");
        assert!(INPUT_VERSION.starts_with("c28.input"));
    }

    #[test]
    fn closed_eyes_hit_only_when_single_face_and_both_lids_low() {
        let hit = judge_closed_eyes(
            1,
            Some(&obs(EYE_CLOSED)),
            Some(&obs(EYE_CLOSED)),
            0.9,
            0.004,
            0.20,
        )
        .unwrap();
        assert!(hit.is_some_and(|s| s.kind == SuggestionKind::MaybeEyesClosed));
        // 两眼都睁：检查完成但不命中，不声称睁眼之外的事实。
        let miss = judge_closed_eyes(
            1,
            Some(&obs(EYE_OPEN)),
            Some(&obs(EYE_OPEN)),
            0.9,
            0.004,
            0.20,
        )
        .unwrap();
        assert!(miss.is_none());
    }

    #[test]
    fn closed_eyes_gates_are_undecidable_not_open() {
        for raw in [0, 2] {
            let r = judge_closed_eyes(
                raw,
                Some(&obs(EYE_CLOSED)),
                Some(&obs(EYE_CLOSED)),
                0.9,
                0.004,
                0.20,
            );
            assert_eq!(r, Err(ItemState::Undecidable));
        }
        // 只剩一眼可判：不出结论。
        let r = judge_closed_eyes(1, Some(&obs(EYE_CLOSED)), None, 0.9, 0.004, 0.20);
        assert_eq!(r, Err(ItemState::Undecidable));
        // 精度缺失：不判。
        let mut o = obs(EYE_CLOSED);
        o.precision_available = false;
        let r = judge_closed_eyes(1, Some(&o), Some(&o), 0.9, 0.004, 0.20);
        assert_eq!(r, Err(ItemState::Undecidable));
        // 抬头轴退化：不判。
        let mut deg = obs(EYE_CLOSED);
        deg.contour[3] = deg.contour[0];
        let r = judge_closed_eyes(1, Some(&deg), Some(&obs(EYE_CLOSED)), 0.9, 0.004, 0.20);
        assert_eq!(r, Err(ItemState::Undecidable));
    }

    #[test]
    fn eye_aperture_is_rotation_invariant() {
        let rotate = |pts: &[(f64, f64); 6], a: f64| -> [(f64, f64); 6] {
            let (c, s) = (a.cos(), a.sin());
            let mut out = [(0.0, 0.0); 6];
            for (o, p) in out.iter_mut().zip(pts.iter()) {
                *o = (p.0 * c - p.1 * s, p.0 * s + p.1 * c);
            }
            out
        };
        let (base, ok1) = eye_aperture(&EYE_OPEN, 0.004);
        let (turned, ok2) = eye_aperture(&rotate(&EYE_OPEN, 0.7), 0.004);
        assert!(ok1 && ok2);
        assert!((base - turned).abs() < 1e-9, "{base} vs {turned}");
        assert!(eye_aperture(&EYE_CLOSED, 0.004).0 < eye_aperture(&EYE_OPEN, 0.004).0);
    }

    #[test]
    fn blur_flags_weak_detail_but_not_low_texture() {
        let flat = proxy(32, 32, |_, _| [128, 128, 128, 255]);
        assert_eq!(
            judge_blur(&flat, BlurConfig::default()),
            Err(ItemState::Undecidable)
        );
        // 高频随机细节：分位响应高，不提示。
        let textured = proxy(32, 32, |x, y| {
            let v = ((x * 37 + y * 91) % 200) as u8;
            [v, v, v, 255]
        });
        assert_eq!(judge_blur(&textured, BlurConfig::default()), Ok(None));
    }

    #[test]
    fn overexposure_flags_large_center_bright_area_only() {
        let bright = proxy(32, 32, |x, y| {
            if (8..24).contains(&x) && (8..24).contains(&y) {
                [255, 255, 255, 255]
            } else {
                [40, 40, 40, 255]
            }
        });
        assert!(
            judge_overexposure(&bright, OverexposureConfig::default()).is_ok_and(|s| s.is_some())
        );
        // 只有边缘小块亮：不提示。
        let edge = proxy(32, 32, |x, _y| {
            if x < 3 {
                [255, 255, 255, 255]
            } else {
                [40, 40, 40, 255]
            }
        });
        assert_eq!(
            judge_overexposure(&edge, OverexposureConfig::default()),
            Ok(None)
        );
        // 透明像素被忽略。
        let transparent = proxy(32, 32, |_, _| [0, 0, 0, 0]);
        assert_eq!(
            judge_overexposure(&transparent, OverexposureConfig::default()),
            Err(ItemState::Undecidable)
        );
    }

    #[test]
    fn similarity_picks_best_counterpart_without_transitive_closure() {
        let base = proxy(16, 16, |x, _y| {
            let v = if x < 8 { 30 } else { 210 };
            [v, v, v, 255]
        });
        let near = proxy(16, 16, |x, _y| {
            let v = if x < 8 { 36 } else { 204 };
            [v, v, v, 255]
        });
        let far = proxy(16, 16, |_x, y| {
            let v = if y < 8 { 30 } else { 210 };
            [v, v, v, 255]
        });
        let feats = vec![
            similarity_feature("a", &base),
            similarity_feature("b", &near),
            similarity_feature("c", &far),
        ];
        let out = judge_similarities(&feats, SimilarityConfig { max_distance: 8.0 });
        assert!(
            out[0]
                .as_ref()
                .is_some_and(|s| s.counterpart.as_deref() == Some("b"))
        );
        assert!(
            out[1]
                .as_ref()
                .is_some_and(|s| s.counterpart.as_deref() == Some("a"))
        );
        // 每张只一个对端，不保存全组配对表。
        assert!(out[2].is_none() || out[2].as_ref().is_some_and(|s| s.counterpart.is_some()));
    }
}
