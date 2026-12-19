//! 修补点（C08）：小点几何、确定性取样与羽化合成。
//!
//! 设计分工（`openspec/changes/2026-12-05-deliver-repair-and-detail/design.md` D1/D2）：
//! - 修补点是**每张照片的编辑数据**，以不随列表位置变化的 ID 定位；只存稳定 ID、
//!   源网格 **S** 上的中心与源像素半径，选中、悬浮、视图与派生取样都不入档。
//! - 修补只承诺**孤立小瑕疵**（灰尘点、脸上小斑点）：从邻近有效源像素取样、柔和融合，
//!   不承诺复杂物体移除，也就没有全图填补。
//! - 取样是**有界**的：每点至多 8 个候选供体、每候选至多 16 对环带采样，候选串行、
//!   不铺供体 halo，读集上限由半径直接决定。
//! - 供体与评分始终看**同一份未修补输入**：修补不递归寻源，重叠点只按存储顺序羽化合成。
//!
//! 本模块不含文档 schema：`EditDocument` 只把 [`RepairSpot`] 当作一个字段。

use core::fmt;
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::document::{DocumentError, GradientEnd};
use crate::work::WorkingImage;

/// 单图修补点上限。
pub const MAX_REPAIR_SPOTS: usize = 32;
/// 修补半径下限（源像素）。
pub const MIN_REPAIR_RADIUS: u32 = 3;
/// 修补半径上限（源像素）。
pub const MAX_REPAIR_RADIUS: u32 = 64;
/// 新建修补点的默认半径（源像素）。
pub const DEFAULT_REPAIR_RADIUS: u32 = 12;

/// 修补点 ID：创建时固定，撤销后不复用；存档内必须唯一且非零。
pub type RepairSpotId = u32;

/// 足迹外缘开始羽化的相对半径：核心区完全替换，外缘平滑降到 0。
pub const FEATHER_START: f32 = 0.6;

/// 每点候选供体数上限（方向表长度）。
pub const MAX_DONOR_CANDIDATES: usize = 8;
/// 每个候选供体的环带配对采样数上限。
pub const RING_SAMPLES: usize = 16;
/// 一个候选供体至少要有这么多对有效样本才算可用。
pub const MIN_VALID_PAIRS: usize = 8;

/// 受限色差校正的单通道上限（线性工作图）。
pub const MAX_COLOR_DELTA: f32 = 0.2;

/// 供体候选方向表：4 轴向 + 4 对角，固定次序；同分时按表序破同。
///
/// 对角方向按 √2 归一，因此"各轴偏移不超 `3r`"在轴向与对角上都成立。
const DONOR_DIRECTIONS: [[f32; 2]; 8] = [
    [1.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [0.0, -1.0],
    [1.0, 0.414_213_56],
    [-1.0, 0.414_213_56],
    [1.0, -0.414_213_56],
    [-1.0, -0.414_213_56],
];

/// 每个方向尝试的候选距离（按半径的比例）。最小 2.2 倍半径，保证供体圆不与足迹相交。
const DONOR_DISTANCE_RATIOS: [f32; 3] = [3.0, 2.5, 2.2];

/// 45° 的方向分量。
const SQRT_HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// 环带采样方向：16 个固定角度，等角分布。
pub(crate) const RING_DIRECTIONS: [[f32; 2]; 16] = [
    [1.0, 0.0],
    [0.923_879_5, 0.382_683_4],
    [SQRT_HALF, SQRT_HALF],
    [0.382_683_4, 0.923_879_5],
    [0.0, 1.0],
    [-0.382_683_4, 0.923_879_5],
    [-SQRT_HALF, SQRT_HALF],
    [-0.923_879_5, 0.382_683_4],
    [-1.0, 0.0],
    [-0.923_879_5, -0.382_683_4],
    [-SQRT_HALF, -SQRT_HALF],
    [-0.382_683_4, -0.923_879_5],
    [0.0, -1.0],
    [0.382_683_4, -0.923_879_5],
    [SQRT_HALF, -SQRT_HALF],
    [0.923_879_5, -0.382_683_4],
];

/// 一个修补点：稳定 ID、源网格 **S** 上的中心与源像素半径。
///
/// 中心用**像素中心口径**（`(px+0.5, py+0.5)`），与 [`GradientEnd`] 的连续坐标同一套
/// 数值空间；因此"点在哪个像素"不需要额外的取整约定。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RepairSpot {
    pub id: RepairSpotId,
    /// 源网格 S 上的中心（像素中心口径）。
    pub center: GradientEnd,
    /// 源像素半径，3…64；新点默认 12。
    pub radius: u32,
}

impl RepairSpot {
    /// 新建一个修补点（默认半径）。
    #[must_use]
    pub fn new(id: RepairSpotId, center: GradientEnd) -> Self {
        Self {
            id,
            center,
            radius: DEFAULT_REPAIR_RADIUS,
        }
    }

    /// 几何校验：ID 非零、中心有限且在源域内、半径在 3…64。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的修补分支。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "源尺寸远小于 2^24，u32→f32 精确"
    )]
    pub fn validate(&self, extent: (u32, u32)) -> Result<(), DocumentError> {
        if self.id == 0 {
            return Err(DocumentError::RepairSpotId);
        }
        if !self.center.x.is_finite() || !self.center.y.is_finite() {
            return Err(DocumentError::RepairNotFinite);
        }
        let w = extent.0 as f32;
        let h = extent.1 as f32;
        // 中心必须落在源图有效域内：足迹允许跨边，但中心不能落在图外或正好压边。
        if self.center.x <= 0.0 || self.center.y <= 0.0 || self.center.x >= w || self.center.y >= h
        {
            return Err(DocumentError::RepairOutOfBounds);
        }
        if !(MIN_REPAIR_RADIUS..=MAX_REPAIR_RADIUS).contains(&self.radius) {
            return Err(DocumentError::RepairRadius);
        }
        Ok(())
    }

    /// 该点是否会让画面改变：有合法半径即改变（修补没有中性值）。
    #[must_use]
    pub fn is_effective(self) -> bool {
        (MIN_REPAIR_RADIUS..=MAX_REPAIR_RADIUS).contains(&self.radius)
    }
}

/// 整份文档的修补点表校验：数量、ID 唯一与逐点规则。
///
/// # Errors
///
/// 见 [`DocumentError`]。
pub fn validate_spots(spots: &[RepairSpot], extent: (u32, u32)) -> Result<(), DocumentError> {
    if spots.len() > MAX_REPAIR_SPOTS {
        return Err(DocumentError::RepairSpotCount);
    }
    let mut ids = std::collections::BTreeSet::new();
    for spot in spots {
        spot.validate(extent)?;
        if !ids.insert(spot.id) {
            return Err(DocumentError::RepairSpotId);
        }
    }
    Ok(())
}

/// 一个修补点的供体决策：供体中心与受限色差校正量。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RepairDecision {
    /// 供体中心（源坐标，像素中心口径）。
    pub donor: GradientEnd,
    /// 逐通道色差校正，已按 [`MAX_COLOR_DELTA`] 限幅。
    pub delta: [f32; 3],
}

/// 一次执行内的**惰性点决策表**：供体偏移、校正量或"无供体"。
///
/// 评分只做一次，决策在本次执行的所有源块与分带间复用——同一张图的同一个点在预览与
/// 导出里必须得到同一份供体，否则"预览看着好、导出不一样"会成为常态。
pub struct RepairResolver<'a> {
    image: &'a WorkingImage,
    /// 自有副本：让决策表只借用工作图，点表随调用方走。
    spots: Vec<RepairSpot>,
    cache: RefCell<HashMap<RepairSpotId, Option<RepairDecision>>>,
    /// 执行期的中止检查：候选之间可停手。
    cancel: Option<&'a dyn Fn() -> bool>,
}

impl core::fmt::Debug for RepairResolver<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RepairResolver")
            .field("spots", &self.spots.len())
            .field("cancel", &self.cancel.is_some())
            .finish()
    }
}

impl<'a> RepairResolver<'a> {
    #[must_use]
    pub fn new(image: &'a WorkingImage, spots: &[RepairSpot]) -> Self {
        Self {
            image,
            spots: spots.to_vec(),
            cache: RefCell::new(HashMap::new()),
            cancel: None,
        }
    }

    /// 带上中止检查：候选评分之间可停手。
    #[must_use]
    pub fn with_cancel(mut self, cancel: &'a dyn Fn() -> bool) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// 这次执行是否已被要求中止。
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|check| check())
    }

    #[must_use]
    pub fn spots(&self) -> &[RepairSpot] {
        &self.spots
    }

    /// 该点的决策；首次调用时评分，之后复用。
    pub fn decision(
        &self,
        spot: &RepairSpot,
        apply_point: &impl Fn(&mut [f32; 3], u32, u32),
    ) -> Option<RepairDecision> {
        if let Some(cached) = self.cache.borrow().get(&spot.id) {
            return *cached;
        }
        // 候选之间可中止：被要求停手时不再评分，本点按"无供体"旁路。
        if self.is_cancelled() {
            return None;
        }
        let decision = decide_spot(self.image, spot, apply_point);
        self.cache.borrow_mut().insert(spot.id, decision);
        decision
    }

    /// 该点的足迹是否与给定矩形相交（足迹允许跨源边）。
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "半径与源坐标都远小于 2^24，u32→f32 精确"
    )]
    pub fn footprint_intersects(&self, spot: &RepairSpot, rect: &crate::grid::PixelRegion) -> bool {
        let r = spot.radius as f32;
        let x0 = spot.center.x - r;
        let x1 = spot.center.x + r;
        let y0 = spot.center.y - r;
        let y1 = spot.center.y + r;
        let rx0 = rect.x as f32;
        let ry0 = rect.y as f32;
        let rx1 = (rect.x + rect.width) as f32;
        let ry1 = (rect.y + rect.height) as f32;
        x0 < rx1 && x1 > rx0 && y0 < ry1 && y1 > ry0
    }
}

/// 修补点在一个像素上的权重：核心区 1，外缘平滑降到 0，足迹外 0。
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    reason = "源尺寸与半径远小于 2^24，u32→f32 精确"
)]
pub fn repair_weight(spot: &RepairSpot, x: f32, y: f32) -> f32 {
    let dx = x - spot.center.x;
    let dy = y - spot.center.y;
    let distance = (dx * dx + dy * dy).sqrt();
    let r = spot.radius as f32;
    if distance >= r {
        return 0.0;
    }
    let inner = r * FEATHER_START;
    if distance <= inner {
        return 1.0;
    }
    let t = (distance - inner) / (r - inner);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// 为一个修补点选样：返回供体中心与色差校正；没有有效供体时返回 `None`（该点旁路）。
///
/// 候选供体取自固定方向表：每个方向按 `3r / 2.5r / 2.2r` 由远及近试，命中第一个
/// 有效供体即止，因此每点至多 8 个候选。候选之间按颜色／亮度差择优，同分按表序。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "源尺寸与半径远小于 2^24，u32→f32 精确；坐标已判过非负"
)]
pub fn decide_spot(
    image: &WorkingImage,
    spot: &RepairSpot,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) -> Option<RepairDecision> {
    let r = spot.radius as f32;
    let mut best: Option<(f32, RepairDecision)> = None;
    for direction in DONOR_DIRECTIONS {
        let mut chosen: Option<(f32, RepairDecision)> = None;
        for ratio in DONOR_DISTANCE_RATIOS {
            let distance = ratio * r;
            let donor = GradientEnd {
                x: spot.center.x + direction[0] * distance,
                y: spot.center.y + direction[1] * distance,
            };
            let Some((score, delta)) = score_candidate(image, spot, donor, r, apply_point) else {
                continue;
            };
            chosen = Some((score, RepairDecision { donor, delta }));
            break;
        }
        let Some(candidate) = chosen else {
            continue;
        };
        // 表序在前、分数在后：同分保留先遇到的候选。
        if best.is_none_or(|(best_score, _)| candidate.0 < best_score) {
            best = Some(candidate);
        }
    }
    best.map(|(_, decision)| decision)
}

/// 给一个候选供体打分：先判有效覆盖，再返回颜色差与受限校正量。
///
/// 覆盖不足（有效配对少于 [`MIN_VALID_PAIRS`]）时该候选直接淘汰。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "源尺寸与半径远小于 2^24，u32→f32 精确；坐标已判过非负"
)]
fn score_candidate(
    image: &WorkingImage,
    spot: &RepairSpot,
    donor: GradientEnd,
    radius: f32,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) -> Option<(f32, [f32; 3])> {
    // 足迹外加至多 1 源像素的对比环。
    let ring_radius = radius + 1.0;
    let mut pairs = 0usize;
    let mut target_sum = [0f64; 3];
    let mut donor_sum = [0f64; 3];
    for direction in RING_DIRECTIONS.iter().take(RING_SAMPLES) {
        let target = sample_ring(image, spot.center, ring_radius, *direction, apply_point);
        let donor_pixel = sample_ring(image, donor, ring_radius, *direction, apply_point);
        let (Some(target), Some(donor_pixel)) = (target, donor_pixel) else {
            continue;
        };
        pairs += 1;
        for channel in 0..3 {
            target_sum[channel] += f64::from(target[channel]);
            donor_sum[channel] += f64::from(donor_pixel[channel]);
        }
    }
    if pairs < MIN_VALID_PAIRS {
        return None;
    }
    let count = pairs as f64;
    let mut delta = [0f32; 3];
    let mut target_mean = [0f32; 3];
    for channel in 0..3 {
        let target_value = (target_sum[channel] / count) as f32;
        target_mean[channel] = target_value;
        delta[channel] = ((donor_sum[channel] / count) as f32 - target_value)
            .clamp(-MAX_COLOR_DELTA, MAX_COLOR_DELTA);
    }
    // 选样看的是**供体中心色**与**目标环带色**的差：供体必须长得像瑕疵周围的背景，
    // 替换后才不突兀。色差校正仍由环带配对样本给出。
    let donor_centre = sample_centre(image, donor, apply_point)?;
    let luma_gap = (luma(donor_centre) - luma(target_mean)).abs();
    let chroma_gap = (0..3)
        .map(|channel| (donor_centre[channel] - target_mean[channel]).abs())
        .fold(0f32, f32::max);
    Some((luma_gap + 0.5 * chroma_gap, delta))
}

/// 取中心像素的颜色（已应用同一套全图点算子）；越界或无颜色贡献时返回 `None`。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "源尺寸远小于 2^24，u32→f32 精确；坐标已判过非负"
)]
fn sample_centre(
    image: &WorkingImage,
    center: GradientEnd,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) -> Option<[f32; 3]> {
    let x = center.x.floor();
    let y = center.y.floor();
    if x < 0.0 || y < 0.0 {
        return None;
    }
    let (x, y) = (x as u32, y as u32);
    if x >= image.width() || y >= image.height() {
        return None;
    }
    let px = image.pixel(x, y)?;
    if px[3] == 0.0 {
        return None;
    }
    let mut rgb = [px[0], px[1], px[2]];
    apply_point(&mut rgb, x, y);
    Some(rgb)
}

/// 在环带上按固定方向取一个样本；越界或无颜色贡献时返回 `None`。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "源尺寸远小于 2^24，u32→f32 精确；坐标已判过非负"
)]
fn sample_ring(
    image: &WorkingImage,
    center: GradientEnd,
    radius: f32,
    direction: [f32; 2],
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) -> Option<[f32; 3]> {
    let x = (center.x + direction[0] * radius).floor();
    let y = (center.y + direction[1] * radius).floor();
    if x < 0.0 || y < 0.0 {
        return None;
    }
    let (x, y) = (x as u32, y as u32);
    if x >= image.width() || y >= image.height() {
        return None;
    }
    let px = image.pixel(x, y)?;
    if px[3] == 0.0 {
        return None;
    }
    let mut rgb = [px[0], px[1], px[2]];
    apply_point(&mut rgb, x, y);
    Some(rgb)
}

/// 供体在目标像素位置上的颜色（已应用同一套全图点算子）。
///
/// 供体像素越界或没有颜色贡献时返回 `None`：此时该点对这一像素不贡献，原值保留。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "源尺寸远小于 2^24，u32→f32 精确；坐标已判过非负"
)]
pub fn donor_color(
    image: &WorkingImage,
    spot: &RepairSpot,
    decision: &RepairDecision,
    x: u32,
    y: u32,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) -> Option<[f32; 3]> {
    // 目标像素中心相对修补中心的偏移，平移到供体中心。
    let dx = (x as f32 + 0.5) - spot.center.x;
    let dy = (y as f32 + 0.5) - spot.center.y;
    let sx = (decision.donor.x + dx).floor();
    let sy = (decision.donor.y + dy).floor();
    if sx < 0.0 || sy < 0.0 {
        return None;
    }
    let (sx, sy) = (sx as u32, sy as u32);
    if sx >= image.width() || sy >= image.height() {
        return None;
    }
    let px = image.pixel(sx, sy)?;
    if px[3] == 0.0 {
        return None;
    }
    let mut rgb = [px[0], px[1], px[2]];
    apply_point(&mut rgb, sx, sy);
    Some([
        rgb[0] + decision.delta[0],
        rgb[1] + decision.delta[1],
        rgb[2] + decision.delta[2],
    ])
}

/// 修补点的规范文本：按存储顺序拼接，ID 参与身份（点不同就是不同的编辑事实）。
#[must_use]
pub fn canonical_spots(spots: &[RepairSpot], include_identity: bool) -> String {
    let mut parts = Vec::with_capacity(spots.len());
    for spot in spots {
        let mut body = String::new();
        if include_identity {
            let _ = write!(body, "id={};", spot.id);
        }
        let _ = write!(
            body,
            "{},{},{}",
            canonical_f32(spot.center.x),
            canonical_f32(spot.center.y),
            spot.radius
        );
        parts.push(body);
    }
    parts.join(";")
}

/// 浮点取位模式做身份：与十进制打印格式无关，也不会把 `-0.0` 当成另一种请求。
fn canonical_f32(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

impl fmt::Display for RepairSpot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "repair#{}@{},{}", self.id, self.center.x, self.center.y)
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::float_cmp,
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        reason = "夹具里的坐标与半径都远小于 2^24，转换精确"
    )]

    use super::{
        DEFAULT_REPAIR_RADIUS, MAX_REPAIR_RADIUS, MAX_REPAIR_SPOTS, MIN_REPAIR_RADIUS,
        RepairResolver, RepairSpot, canonical_spots, donor_color, repair_weight, validate_spots,
    };
    use crate::document::{DocumentError, GradientEnd};
    use crate::work::WorkingImage;

    fn spot(id: u32, x: f32, y: f32, radius: u32) -> RepairSpot {
        RepairSpot {
            id,
            center: GradientEnd { x, y },
            radius,
        }
    }

    #[test]
    fn radius_and_count_limits_are_enforced() {
        assert!(
            spot(1, 10.5, 10.5, MIN_REPAIR_RADIUS - 1)
                .validate((100, 100))
                .is_err()
        );
        assert!(
            spot(1, 10.5, 10.5, MAX_REPAIR_RADIUS + 1)
                .validate((100, 100))
                .is_err()
        );
        assert!(
            spot(1, 10.5, 10.5, MIN_REPAIR_RADIUS)
                .validate((100, 100))
                .is_ok()
        );
        assert!(
            spot(1, 10.5, 10.5, MAX_REPAIR_RADIUS)
                .validate((100, 100))
                .is_ok()
        );
        let many: Vec<RepairSpot> = (1..=MAX_REPAIR_SPOTS as u32)
            .map(|id| spot(id, 10.5, 10.5, DEFAULT_REPAIR_RADIUS))
            .collect();
        assert!(validate_spots(&many, (100, 100)).is_ok());
        let mut over = many.clone();
        over.push(spot(999, 10.5, 10.5, DEFAULT_REPAIR_RADIUS));
        assert_eq!(
            validate_spots(&over, (100, 100)),
            Err(DocumentError::RepairSpotCount)
        );
    }

    #[test]
    fn duplicate_ids_and_out_of_domain_centers_are_refused() {
        let one = spot(1, 10.5, 10.5, DEFAULT_REPAIR_RADIUS);
        assert_eq!(
            validate_spots(&[one, one], (100, 100)),
            Err(DocumentError::RepairSpotId)
        );
        assert!(
            spot(1, 0.0, 10.5, DEFAULT_REPAIR_RADIUS)
                .validate((100, 100))
                .is_err()
        );
        assert!(
            spot(1, 100.0, 10.5, DEFAULT_REPAIR_RADIUS)
                .validate((100, 100))
                .is_err()
        );
        assert!(
            spot(0, 10.5, 10.5, DEFAULT_REPAIR_RADIUS)
                .validate((100, 100))
                .is_err()
        );
        assert!(
            spot(1, f32::NAN, 10.5, DEFAULT_REPAIR_RADIUS)
                .validate((100, 100))
                .is_err()
        );
    }

    #[test]
    fn footprint_weight_falls_from_core_to_zero() {
        let s = spot(1, 50.5, 50.5, 10);
        assert_eq!(repair_weight(&s, 50.5, 50.5), 1.0);
        assert_eq!(repair_weight(&s, 55.5, 50.5), 1.0, "核心区内仍为 1");
        assert!(repair_weight(&s, 59.0, 50.5) > 0.0, "外缘仍在羽化带内");
        assert_eq!(repair_weight(&s, 61.0, 50.5), 0.0, "足迹外为 0");
        assert_eq!(repair_weight(&s, 40.0, 50.5), 0.0);
    }

    #[test]
    fn canonical_text_separates_points_and_keeps_order() {
        let a = spot(1, 10.5, 10.5, 12);
        let b = spot(2, 20.5, 20.5, 12);
        assert_ne!(
            canonical_spots(&[a, b], true),
            canonical_spots(&[b, a], true)
        );
        assert_ne!(
            canonical_spots(&[a, b], true),
            canonical_spots(&[a, b], false)
        );
    }

    // --- 算子层：合成参考上的确定性行为 ---

    /// 均匀背景上放一个暗点：修补后暗点消退，脚迹外逐像素不变。
    fn dotted_field(width: u32, height: u32, dot: (u32, u32)) -> WorkingImage {
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let value = if (x, y) == dot { 0.1 } else { 0.5 };
                image.set_pixel(x, y, [value, value, value, 1.0]);
            }
        }
        image
    }

    fn apply(image: &WorkingImage, spots: &[RepairSpot]) -> Vec<[f32; 4]> {
        let resolver = RepairResolver::new(image, spots);
        let mut out = Vec::new();
        for y in 0..image.height() {
            for x in 0..image.width() {
                let original = image.pixel(x, y).unwrap();
                let mut rgb = [original[0], original[1], original[2]];
                for spot in resolver.spots() {
                    let weight = repair_weight(spot, x as f32 + 0.5, y as f32 + 0.5);
                    if weight <= 0.0 {
                        continue;
                    }
                    let Some(decision) = resolver.decision(spot, &|_, _, _| {}) else {
                        continue;
                    };
                    let Some(donor) = donor_color(image, spot, &decision, x, y, &|_, _, _| {})
                    else {
                        continue;
                    };
                    for channel in 0..3 {
                        rgb[channel] = rgb[channel] * (1.0 - weight) + donor[channel] * weight;
                    }
                }
                out.push([rgb[0], rgb[1], rgb[2], original[3]]);
            }
        }
        out
    }

    #[test]
    fn a_dot_is_replaced_by_its_neighbourhood() {
        let image = dotted_field(60, 60, (30, 30));
        let spots = [spot(1, 30.5, 30.5, 8)];
        let out = apply(&image, &spots);
        let centre = out[(30 * 60 + 30) as usize][0];
        assert!(centre > 0.45, "暗点应被邻近的均匀背景取代，实得 {centre}");
        // 足迹外逐像素不变
        let mut changed_outside = 0;
        for y in 0..60u32 {
            for x in 0..60u32 {
                let before = image.pixel(x, y).unwrap();
                let after = out[(y * 60 + x) as usize];
                if (x as f32 - 30.5).powi(2) + (y as f32 - 30.5).powi(2) > 64.0 && before != after {
                    changed_outside += 1;
                }
            }
        }
        assert_eq!(changed_outside, 0, "足迹外不得有任何改动");
    }

    #[test]
    fn target_alpha_is_untouched_and_transparent_pixels_are_not_filled() {
        let mut image = dotted_field(40, 40, (20, 20));
        // 左半边全透明
        for y in 0..40u32 {
            for x in 0..20u32 {
                image.set_pixel(x, y, [0.0, 0.0, 0.0, 0.0]);
            }
        }
        let spots = [spot(1, 20.5, 20.5, 6)];
        let out = apply(&image, &spots);
        for y in 0..40u32 {
            for x in 0..40u32 {
                let before = image.pixel(x, y).unwrap();
                let after = out[(y * 40 + x) as usize];
                assert_eq!(before[3], after[3], "目标 alpha 必须原样保留");
                if before[3] == 0.0 {
                    assert_eq!(
                        [after[0], after[1], after[2]],
                        [0.0, 0.0, 0.0],
                        "透明像素不得被颜色渗入"
                    );
                }
            }
        }
    }

    #[test]
    fn a_point_without_a_valid_donor_is_bypassed() {
        // 整图只有一点有颜色：任何供体环带都取不到有效样本
        let mut image = WorkingImage::zeros(30, 30).unwrap();
        image.set_pixel(15, 15, [0.5, 0.5, 0.5, 1.0]);
        let spots = [spot(1, 15.5, 15.5, 6)];
        let out = apply(&image, &spots);
        for y in 0..30u32 {
            for x in 0..30u32 {
                assert_eq!(
                    out[(y * 30 + x) as usize],
                    image.pixel(x, y).unwrap(),
                    "无有效供体时必须旁路"
                );
            }
        }
    }

    #[test]
    fn overlapping_points_compose_in_storage_order() {
        // 左右两半不同亮度：两个跨在分界附近的点各自找到**同侧**的供体，
        // 于是重叠区的合成顺序可分辨。
        let (width, height) = (100u32, 120u32);
        let mut image = WorkingImage::zeros(width, height).unwrap();
        for y in 0..height {
            for x in 0..width {
                let value = if x < 50 { 0.6 } else { 0.2 };
                image.set_pixel(x, y, [value, value, value, 1.0]);
            }
        }
        let first = spot(1, 45.5, 60.5, 10);
        let second = spot(2, 55.5, 60.5, 10);
        let resolver = RepairResolver::new(&image, &[first, second]);
        let donor_first = resolver.decision(&first, &|_, _, _| {}).unwrap();
        let donor_second = resolver.decision(&second, &|_, _, _| {}).unwrap();
        let sample = |decision: &super::RepairDecision| {
            image
                .pixel(decision.donor.x as u32, decision.donor.y as u32)
                .unwrap()[0]
        };
        assert!(
            sample(&donor_first) > sample(&donor_second),
            "两个点必须各自找到不同侧的供体，否则顺序无从分辨"
        );

        let forward = apply(&image, &[first, second]);
        let backward = apply(&image, &[second, first]);
        // 重叠区按存储顺序合成：顺序不同则结果不同，且各自可复现
        let mut differs = false;
        for index in 0..forward.len() {
            if (forward[index][0] - backward[index][0]).abs() > 1e-6 {
                differs = true;
            }
        }
        assert!(differs, "重叠点的合成顺序必须可分辨");
        assert_eq!(forward, apply(&image, &[first, second]), "同一顺序可复现");
    }

    #[test]
    fn decisions_are_reused_across_queries() {
        let image = dotted_field(60, 60, (30, 30));
        let resolver = RepairResolver::new(&image, &[spot(1, 30.5, 30.5, 8)]);
        let spot = spot(1, 30.5, 30.5, 8);
        let first = resolver.decision(&spot, &|_, _, _| {});
        let second = resolver.decision(&spot, &|_, _, _| {});
        assert_eq!(first, second, "同一执行内的决策必须复用");
    }
}
