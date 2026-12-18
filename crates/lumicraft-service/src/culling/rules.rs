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

/// V3-13/3.4：本次要检查的项目开关。未选的项不跑规则、不请求能力（尤其闭眼不请求 Vision），
/// 结果里也不产生该类别的状态，前端据此只显示用户选过的项目。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(
    clippy::struct_excessive_bools,
    reason = "四个检查项开关是协议的一部分"
)]
pub struct CheckOptions {
    pub blur: bool,
    pub overexposure: bool,
    pub similar: bool,
    pub closed_eyes: bool,
}

impl Default for CheckOptions {
    fn default() -> Self {
        Self {
            blur: true,
            overexposure: true,
            similar: true,
            closed_eyes: true,
        }
    }
}

impl CheckOptions {
    /// 是否至少启用一项（全关时服务拒绝启动并说明原因）。
    #[must_use]
    pub const fn any(self) -> bool {
        self.blur || self.overexposure || self.similar || self.closed_eyes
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
    Pending,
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
            Self::Pending => "pending",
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
    /// V3-13/2.5：闭眼命中的脸框 [x, y, w, h]（脸框相对量），供复核定位；其余为空。
    pub face_box: Option<[f64; 4]>,
}

impl Suggestion {
    fn new(kind: SuggestionKind, reason: &'static str) -> Self {
        Self {
            kind,
            reason,
            counterpart: None,
            face_box: None,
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

/// V3-13/2.5：逐脸闭眼命中结果。`box` 是脸框相对量 [x, y, w, h]，供复核定位到该脸。
#[derive(Debug, Clone, PartialEq)]
pub struct FaceEyeHit {
    pub box_rect: [f64; 4],
    pub reason: &'static str,
}

/// 逐脸闭眼判断（合照多人）。每张脸独立判定：双眼都有可靠观测且都支持闭合才命中，
/// 并回传该脸脸框；小脸/遮挡/侧脸/精度不足的脸计入 `undecidable`，不影响其他脸。
/// 不识别身份、不跨照片追踪人物。
#[must_use]
pub fn judge_closed_eyes_faces(
    faces: &[super::eyes::FaceEyes],
    axis_min: f64,
    close_ratio: f64,
) -> (Vec<FaceEyeHit>, usize) {
    let mut hits = Vec::new();
    let mut undecidable = 0usize;
    for face in faces {
        if face.confidence < 0.5 {
            undecidable += 1;
            continue;
        }
        let (Some(left), Some(right)) = (face.left.as_ref(), face.right.as_ref()) else {
            undecidable += 1;
            continue;
        };
        if !left.precision_available || !right.precision_available {
            undecidable += 1;
            continue;
        }
        let (lr, lok) = eye_aperture(&left.contour, axis_min);
        let (rr, rok) = eye_aperture(&right.contour, axis_min);
        if !lok || !rok {
            undecidable += 1;
            continue;
        }
        if lr <= close_ratio && rr <= close_ratio {
            hits.push(FaceEyeHit {
                box_rect: face.box_rect,
                reason: "face.both_eyes.aperture_low",
            });
        }
    }
    (hits, undecidable)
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
            // V3-13/2.4：按二维位置保留有效掩码。透明像素被跳过时不得用紧凑行宽索引，
            // 否则 i+1 / i+bw 会把跨行或隔着透明像素的两点当作相邻，虚增高频响应。
            let mut grid: Vec<Option<f64>> = vec![None; (bw * bh) as usize];
            let mut valid = 0usize;
            for yy in 0..bh {
                for xx in 0..bw {
                    if let Some(px) = proxy.pixel(bx + xx, by + yy)
                        && let Some(l) = Proxy::luma(px)
                    {
                        grid[(yy * bw + xx) as usize] = Some(l);
                        valid += 1;
                    }
                }
            }
            if valid < cfg.min_block_valid as usize {
                continue;
            }
            let min = grid.iter().flatten().copied().fold(f64::MAX, f64::min);
            let max = grid.iter().flatten().copied().fold(f64::MIN, f64::max);
            if max - min < cfg.texture_range {
                continue; // 纯色／低纹理块不提供细节证据
            }
            // 块内真实相邻的有效像素梯度均值：只在两点都在场且二维相邻时计入。
            let mut sum = 0.0;
            let mut n = 0usize;
            for yy in 0..bh {
                for xx in 0..bw {
                    let i = (yy * bw + xx) as usize;
                    let Some(a) = grid[i] else { continue };
                    if xx + 1 < bw
                        && let Some(b) = grid[i + 1]
                    {
                        sum += (a - b).abs();
                        n += 1;
                    }
                    if yy + 1 < bh
                        && let Some(d) = grid[i + bw as usize]
                    {
                        sum += (a - d).abs();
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
    /// V3-13/2.3：`DateTimeOriginal`（`YYYY:MM:DD HH:MM:SS`），供时间邻近判定；
    /// 缺拍摄信息为 `None`，仍可按画面匹配。
    pub capture_time: Option<String>,
    /// V3-13/2.3：机身 Make/Model，只有同机才纳入"疑似连拍"。
    pub device: Option<String>,
}

/// 从代理计算相似特征。指纹只看亮度结构，不看编辑方案。
/// 元数据（拍摄时间/设备）由调用方从**同一份验源字节**的 EXIF 读出后传入；
/// 不读路径、不查档库。保留旧两参入口给既有测试，默认无元数据。
#[must_use]
pub fn similarity_feature(photo_id: &str, proxy: &Proxy) -> SimilarityFeature {
    similarity_feature_with_meta(photo_id, proxy, None, None)
}

/// 带拍摄元数据的相似特征（V3-13/2.3）。
#[must_use]
pub fn similarity_feature_with_meta(
    photo_id: &str,
    proxy: &Proxy,
    capture_time: Option<String>,
    device: Option<String>,
) -> SimilarityFeature {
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
        capture_time,
        device,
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

/// 把 `YYYY:MM:DD HH:MM:SS` 解析为"秒序号"（相对任意固定纪元），用于时间邻近。
/// 只按字符串数值逐段解析，不依赖时区/本地时间，不把文件修改时间当拍摄时间。
/// 任一段非法或不可解析返回 `None`（缺时间按无时间处理）。
#[must_use]
#[allow(
    clippy::many_single_char_names,
    reason = "固定时间格式的年月日时分秒短绑定"
)]
pub fn capture_time_seconds(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    // YYYY:MM:DD HH:MM:SS —— 固定 19 字节。
    if b.len() < 19 {
        return None;
    }
    let num = |a: usize, z: usize| -> Option<i64> {
        let slice = s.get(a..z)?;
        if !slice.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        slice.parse::<i64>().ok()
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (h, mi, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 59 {
        return None;
    }
    // 民用日期到天的近似序号（仅用于同组内比较，不需公历精确）：年*372+月*31+日。
    // 相邻拍摄时间的相对差对本用途足够，且不会因闰年把"同一秒"拆开。
    let days = y * 372 + mo * 31 + d;
    Some(days * 86_400 + h * 3600 + mi * 60 + sec)
}

/// 相似判据配置。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimilarityConfig {
    /// 距离低于它才算相似。
    pub max_distance: f64,
    /// V3-13/2.3：同机且拍摄时间差不超过这些秒、画面也相似时标"疑似连拍"。
    /// `None` 表示不做连拍判定（缺拍摄信息时按纯画面相似）。
    pub burst_window_secs: Option<i64>,
    /// V3-13/2.3：每张参考最多保留几个直接命中供轮换（按本轮浏览顺序）。
    pub max_candidates: usize,
}

impl Default for SimilarityConfig {
    fn default() -> Self {
        Self {
            max_distance: 14.0,
            burst_window_secs: Some(2),
            max_candidates: 4,
        }
    }
}

/// V3-13/2.3：组内逐对核实相似，每张参考保留多个直接命中供轮换（按本轮浏览顺序）。
///
/// 关键约束：
/// - 只收与参考**直接比对成立**的对端，不做传递闭包（甲近乙、乙近丙不带入丙）；
/// - 时间邻近只作为加速索引与"疑似连拍"标记，**不能**替代画面距离——同秒但画面不同
///   不并入，缺时间仍可按画面匹配；
/// - 每对只要求直接距离达标，不等价即不收，纯色等信息不足项不参与。
///
/// 返回与 `features` 同序；每项是该参考的候选对端列表（空表示无直接命中）。
#[must_use]
pub fn judge_similarities(
    features: &[SimilarityFeature],
    cfg: SimilarityConfig,
) -> Vec<Vec<Suggestion>> {
    match_similarities(features, cfg, &|_, _| false, &|| false)
}

#[allow(clippy::too_many_lines, reason = "匹配索引与逐对判据在同一作用域使用")]
pub(crate) fn match_similarities(
    features: &[SimilarityFeature],
    cfg: SimilarityConfig,
    same_capture: &impl Fn(&str, &str) -> bool,
    cancelled: &impl Fn() -> bool,
) -> Vec<Vec<Suggestion>> {
    // 使用指纹与同机拍摄时间寻找候选，每个候选再按画面距离核实。
    const NEIGHBORS: usize = 40;
    let mut buckets = std::collections::HashMap::<(u8, u16), Vec<usize>>::new();
    let mut by_device = std::collections::HashMap::<&str, Vec<(i64, usize)>>::new();
    let times: Vec<Option<i64>> = features
        .iter()
        .map(|f| f.capture_time.as_deref().and_then(capture_time_seconds))
        .collect();

    for (i, feature) in features.iter().enumerate() {
        if cancelled() {
            return Vec::new();
        }
        if !feature.informative {
            continue;
        }
        for part in 0..4 {
            let value = (feature.gradient_hash >> (part * 16)) as u16;
            buckets.entry((part, value)).or_default().push(i);
        }
        if let (Some(device), Some(time)) = (feature.device.as_deref(), times[i]) {
            by_device.entry(device).or_default().push((time, i));
        }
    }
    for dated in by_device.values_mut() {
        dated.sort_unstable();
    }
    let mut out = vec![Vec::new(); features.len()];
    for (i, a) in features.iter().enumerate() {
        if !a.informative {
            continue;
        }
        if cancelled() {
            return Vec::new();
        }
        // 每个桶只取当前照片附近的一段。在小范围内直接比较所有照片，避免漏掉常见的短连拍。
        let mut candidates = std::collections::BTreeSet::new();
        if features.len() <= 2 * NEIGHBORS {
            candidates.extend(0..features.len());
        } else {
            for part in 0..4 {
                let value = (a.gradient_hash >> (part * 16)) as u16;
                if let Some(group) = buckets.get(&(part, value)) {
                    let pos = group.partition_point(|&index| index < i);
                    let end = (pos + NEIGHBORS + 1).min(group.len());
                    candidates.extend(group[pos.saturating_sub(NEIGHBORS)..end].iter().copied());
                }
            }
            if let (Some(time), Some(device), Some(window)) =
                (times[i], a.device.as_deref(), cfg.burst_window_secs)
                && let Some(dated) = by_device.get(device)
            {
                let pos = dated.partition_point(|&pair| pair < (time, i));
                let end = (pos + NEIGHBORS + 1).min(dated.len());
                candidates.extend(
                    dated[pos.saturating_sub(NEIGHBORS)..end]
                        .iter()
                        .filter(|(other, _)| (time - other).abs() <= window)
                        .map(|(_, j)| *j),
                );
            }
        }
        let mut hits = Vec::new();
        for j in candidates {
            if cancelled() {
                return Vec::new();
            }
            let b = &features[j];
            if i == j || !b.informative || same_capture(&a.photo_id, &b.photo_id) {
                continue;
            }
            let time_near = match (times[i], times[j]) {
                (Some(ta), Some(tb)) => cfg.burst_window_secs.is_some_and(|w| (ta - tb).abs() <= w),
                _ => false,
            };
            let d = feature_distance(a, b);
            if d > cfg.max_distance {
                continue;
            }
            let same_device = match (&a.device, &b.device) {
                (Some(x), Some(y)) => x == y,
                _ => false,
            };
            let burst = time_near && same_device;
            hits.push((j, d, burst));
        }
        // 距离优先、连拍优先，同分按索引（浏览顺序）稳定排列。
        hits.sort_by(|x, y| {
            y.2.cmp(&x.2)
                .then_with(|| x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal))
                .then_with(|| x.0.cmp(&y.0))
        });
        hits.truncate(cfg.max_candidates.max(1));
        hits.sort_unstable_by_key(|hit| hit.0);
        out[i] = hits
            .into_iter()
            .map(|(j, _, burst)| Suggestion {
                kind: SuggestionKind::Similar,
                reason: if burst {
                    "group_pair.burst_like"
                } else {
                    "group_pair.low_distance"
                },
                counterpart: Some(features[j].photo_id.clone()),
                face_box: None,
            })
            .collect();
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
    fn multi_face_closed_eye_keeps_per_face_position_and_undecidable() {
        // V3-13/2.5：合照里一人双眼闭合命中并回传脸框，另一人眼部缺失计入未判，
        // 不把整张照片断言为闭眼或全员睁眼。
        use super::super::eyes::FaceEyes;
        let closed_face = FaceEyes {
            confidence: 0.9,
            box_rect: [0.1, 0.2, 0.3, 0.5],
            left: Some(obs(EYE_CLOSED)),
            right: Some(obs(EYE_CLOSED)),
        };
        let blocked_face = FaceEyes {
            confidence: 0.8,
            box_rect: [0.6, 0.2, 0.3, 0.5],
            left: None,
            right: Some(obs(EYE_CLOSED)),
        };
        let (hits, undecidable) =
            judge_closed_eyes_faces(&[closed_face, blocked_face], 0.004, 0.20);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].box_rect, [0.1, 0.2, 0.3, 0.5]);
        assert_eq!(undecidable, 1);
        // 低置信脸也算未判。
        let low = FaceEyes {
            confidence: 0.3,
            box_rect: [0.0, 0.0, 1.0, 1.0],
            left: Some(obs(EYE_CLOSED)),
            right: Some(obs(EYE_CLOSED)),
        };
        let (_, u2) = judge_closed_eyes_faces(&[low], 0.004, 0.20);
        assert_eq!(u2, 1);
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
    fn blur_with_holes_uses_2d_neighbors_not_packed_index() {
        // V3-13/2.4：仅首行白、末行黑有效，中间整行透明。有效像素在二维上互不相邻，
        // 没有可评估的相邻梯度，应判"证据不足"。旧实现把有效像素紧凑成 32 个后用
        // i+bw 索引，既跨透明误配又在 i>32 时越界 panic。
        let sparse = proxy(16, 16, |_x, y| {
            if y == 0 {
                [255, 255, 255, 255]
            } else if y == 15 {
                [0, 0, 0, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        assert_eq!(
            judge_blur(&sparse, BlurConfig::default()),
            Err(ItemState::Undecidable)
        );
        // 半透明块：同一行内有效像素真实相邻，仍可判（不被当作稀疏而误杀）。
        let textured = proxy(32, 32, |x, y| {
            if x % 4 == 0 {
                [0, 0, 0, 0]
            } else {
                let v = ((x * 37 + y * 91) % 200) as u8;
                [v, v, v, 255]
            }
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
        let cfg = SimilarityConfig {
            max_distance: 8.0,
            burst_window_secs: None,
            max_candidates: 4,
        };
        let out = judge_similarities(&feats, cfg);
        assert!(
            out[0]
                .first()
                .is_some_and(|s| s.counterpart.as_deref() == Some("b"))
        );
        assert!(
            out[1]
                .first()
                .is_some_and(|s| s.counterpart.as_deref() == Some("a"))
        );
        // 甲近乙、乙近丙但甲不像丙：从甲进入不因传递带入丙。
        assert!(out[0].iter().all(|s| s.counterpart.as_deref() != Some("c")));
    }

    #[test]
    fn capture_time_seconds_parses_and_rejects_garbage() {
        assert_eq!(
            capture_time_seconds("2026:12:18 09:30:45"),
            capture_time_seconds("2026:12:18 09:30:45")
        );
        let a = capture_time_seconds("2026:12:18 09:30:45").unwrap();
        let b = capture_time_seconds("2026:12:18 09:30:47").unwrap();
        assert_eq!(b - a, 2);
        assert_eq!(capture_time_seconds("bad"), None);
        assert_eq!(capture_time_seconds("2026:13:01 09:30:45"), None);
        assert_eq!(capture_time_seconds("2026:12:18 25:00:00"), None);
    }

    #[test]
    fn similarity_marks_burst_only_for_same_device_near_time() {
        let base = proxy(32, 32, |x, y| {
            let v = ((x * 37 + y * 91) % 200) as u8;
            [v, v, v, 255]
        });
        let near = proxy(32, 32, |x, y| {
            let v = (((x * 37 + y * 91) % 200) as u8).saturating_add(3);
            [v, v, v, 255]
        });
        let t0 = "2026:12:18 09:30:45";
        let t1 = "2026:12:18 09:30:46";
        let mut feats = vec![
            similarity_feature_with_meta("a", &base, Some(t0.into()), Some("Canon R5".into())),
            similarity_feature_with_meta("b", &near, Some(t1.into()), Some("Canon R5".into())),
            similarity_feature_with_meta("c", &near, Some(t1.into()), Some("Nikon Z8".into())),
        ];
        let out = judge_similarities(&feats, SimilarityConfig::default());
        // a→b 同机同秒：疑似连拍。
        assert!(
            out[0]
                .iter()
                .any(|s| s.counterpart.as_deref() == Some("b")
                    && s.reason == "group_pair.burst_like")
        );
        // a→c 异机身：即使时间近也不标连拍（仍是普通相似）。
        assert!(out[0].iter().any(
            |s| s.counterpart.as_deref() == Some("c") && s.reason == "group_pair.low_distance"
        ));
        // 缺设备信息的两个近画面仍可匹配（不因无元数据漏配），但不标连拍。
        feats[1].device = None;
        feats[1].capture_time = None;
        let out2 = judge_similarities(&feats, SimilarityConfig::default());
        assert!(
            out2[0]
                .iter()
                .any(|s| s.counterpart.as_deref() == Some("b"))
        );
        assert!(out2[0].iter().all(
            |s| s.counterpart.as_deref() != Some("b") || s.reason == "group_pair.low_distance"
        ));
    }

    #[test]
    fn multiple_direct_hits_kept_in_browse_order() {
        let p = proxy(32, 32, |x, y| {
            let v = ((x * 37 + y * 91) % 200) as u8;
            [v, v, v, 255]
        });
        let feats: Vec<_> = ["a", "b", "c", "d"]
            .iter()
            .map(|id| similarity_feature(id, &p))
            .collect();
        let cfg = SimilarityConfig {
            max_candidates: 3,
            burst_window_secs: None,
            ..SimilarityConfig::default()
        };
        let out = judge_similarities(&feats, cfg);
        // a 与 b/c/d 都直接相似：保留多个命中，上限 3，且按索引（浏览顺序）。
        let counterparts: Vec<&str> = out[0]
            .iter()
            .filter_map(|s| s.counterpart.as_deref())
            .collect();
        assert_eq!(counterparts, vec!["b", "c", "d"]);
    }
}
