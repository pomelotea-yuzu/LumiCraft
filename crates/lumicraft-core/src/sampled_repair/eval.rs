//! 取样修复的纯求值器（V3-12）。
//!
//! 全部几何在源网格 **S** 上、像素中心口径；半径与羽化以源像素计。求值器只依赖
//! 「修复前线性工作图 B」与各处覆盖形状，预览与导出共用同一份实现，保证同一修订
//! 得到逐字节一致的结果。所有候选择、补偿都在构造时算一次并在本次执行的块间复用。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::many_single_char_names,
    reason = "源尺寸与半径远小于 2^24；u32/usize 坐标与本模块统计都在有限范围内，转 f32/f64 精确"
)]

use crate::analysis::CoverageMap;
use crate::document::GradientEnd;
use crate::local::{BrushStroke, compose_strokes_from, radial_weight};
use crate::manual_mask::{BlendOp, EdgeAdjust, MaskComponent, RangeBinding};
use crate::repair::{
    MAX_COLOR_DELTA, RING_DIRECTIONS, RING_SAMPLES, RepairResolver, RepairSpot,
    donor_color as legacy_donor_color, repair_weight as legacy_repair_weight,
};
use crate::work::WorkingImage;

use super::{
    CoverageRefine, RepairEntry, RepairKind, RepairShape, STRENGTH_LIMIT, SampledRepair,
    SampledRepairSegment, SourceMode,
};

/// 自动选源的固定方向表：4 轴 + 4 对角，按表序破同。对角以 √2 归一。
const SQRT_HALF: f32 = core::f32::consts::FRAC_1_SQRT_2;
const SOURCE_DIRECTIONS: [[f32; 2]; 8] = [
    [1.0, 0.0],
    [-1.0, 0.0],
    [0.0, 1.0],
    [0.0, -1.0],
    [SQRT_HALF, SQRT_HALF],
    [-SQRT_HALF, SQRT_HALF],
    [SQRT_HALF, -SQRT_HALF],
    [-SQRT_HALF, -SQRT_HALF],
];
/// 每个方向尝试的距离（目标典型尺度的倍数）。
const SOURCE_DISTANCES: [f32; 3] = [2.5, 2.0, 3.2];
/// 环带配对的最少有效样本：低于此值认为没有可靠的光色依据。
const MIN_EDGE_PAIRS: usize = 6;

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    if a >= b {
        return f32::from(x >= b);
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

// ---------- 覆盖求值 ----------

/// 固定范围查找：按 `object_id` 找覆盖图；缺失对象返回 0，且整项标为 broken。
#[derive(Debug, Clone, Default)]
pub struct RangeLookup<'a> {
    bindings: Vec<(&'a str, &'a CoverageMap)>,
}

impl<'a> RangeLookup<'a> {
    #[must_use]
    pub fn new(bindings: &'a [RangeBinding]) -> Self {
        Self {
            bindings: bindings
                .iter()
                .map(|b| (b.object_id.as_str(), &b.coverage))
                .collect(),
        }
    }

    #[must_use]
    pub fn contains(&self, object_id: &str) -> bool {
        self.bindings.iter().any(|(id, _)| *id == object_id)
    }

    #[must_use]
    fn weight(&self, object_id: &str, x: f32, y: f32) -> f32 {
        self.bindings
            .iter()
            .find(|(id, _)| *id == object_id)
            .map_or(0.0, |(_, coverage)| coverage.weight_at(x, y))
    }

    /// 按 `object_id` 取绑定序号；与 `weight` 同源，边界/保护覆盖据此在求值时取图。
    #[must_use]
    fn index_of(&self, object_id: &str) -> Option<usize> {
        self.bindings.iter().position(|(id, _)| *id == object_id)
    }

    /// 按绑定序号取覆盖权重；序号来自 `index_of`，越界返回零（编译期已标旁路）。
    #[must_use]
    fn coverage_at(&self, index: usize, x: f32, y: f32) -> f32 {
        self.bindings
            .get(index)
            .map_or(0.0, |(_, coverage)| coverage.weight_at(x, y))
    }
}

fn component_weight(component: &MaskComponent, x: f32, y: f32, ranges: &RangeLookup<'_>) -> f32 {
    let mut w = match &component.geometry {
        crate::manual_mask::ComponentGeometry::Linear { start, end } => {
            crate::local::linear_weight(*start, *end, x, y)
        }
        crate::manual_mask::ComponentGeometry::Radial {
            center,
            radius_x,
            radius_y,
            feather,
        } => radial_weight(*center, *radius_x, *radius_y, *feather, x, y),
        crate::manual_mask::ComponentGeometry::Lasso { points, feather } => {
            lasso_weight(points, *feather, x, y)
        }
        crate::manual_mask::ComponentGeometry::Brush { strokes } => {
            crate::local::compose_strokes(strokes, x, y)
        }
        crate::manual_mask::ComponentGeometry::ColorRange { object_id, .. }
        | crate::manual_mask::ComponentGeometry::LuminanceRange { object_id, .. }
        | crate::manual_mask::ComponentGeometry::Automatic { object_id, .. } => {
            ranges.weight(object_id, x, y)
        }
    };
    if component.inverted {
        w = 1.0 - w;
    }
    w.clamp(0.0, 1.0)
}

/// 套索覆盖：奇偶规则点在多边形内，边缘按 feather 比例平滑。feather 为 0 时硬边。
fn lasso_weight(points: &[GradientEnd], feather: f32, x: f32, y: f32) -> f32 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut inside = false;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[j];
        if (a.y > y) != (b.y > y) {
            let crossing = a.x + (y - a.y) * (b.x - a.x) / (b.y - a.y);
            if x < crossing {
                inside = !inside;
            }
        }
        j = i;
    }
    if feather <= 0.0 {
        return f32::from(inside);
    }
    // 到各边的有符号最近距离：内部为正、外部为负，用 feather 做软过渡。
    let mut nearest = f32::INFINITY;
    for pair in points.windows(2) {
        nearest = nearest.min(signed_distance_to_segment(x, y, pair[0], pair[1]));
    }
    nearest = nearest.min(signed_distance_to_segment(
        x,
        y,
        points[points.len() - 1],
        points[0],
    ));
    let d = if inside {
        nearest.abs()
    } else {
        -nearest.abs()
    };
    if d >= feather {
        return f32::from(inside);
    }
    if d <= 0.0 {
        return 0.0;
    }
    // 内侧从 1 平滑降到边界的 0.5，外侧从 0.5 升到 0。
    if inside {
        0.5 + 0.5 * smoothstep(0.0, feather, d)
    } else {
        0.5 * smoothstep(0.0, feather, d)
    }
}

fn signed_distance_to_segment(px: f32, py: f32, from: GradientEnd, to: GradientEnd) -> f32 {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let denom = dx * dx + dy * dy;
    let t = if denom == 0.0 {
        0.0
    } else {
        (((px - from.x) * dx + (py - from.y) * dy) / denom).clamp(0.0, 1.0)
    };
    let cx = from.x + t * dx;
    let cy = from.y + t * dy;
    let vx = px - cx;
    let vy = py - cy;
    (vx * vx + vy * vy).sqrt()
}

/// 形状的基础覆盖（未含边缘与人工补擦）。
fn shape_weight(shape: &RepairShape, x: f32, y: f32, ranges: &RangeLookup<'_>) -> f32 {
    match shape {
        RepairShape::Circle {
            center,
            radius,
            feather,
        } => radial_weight(*center, *radius, *radius, *feather, x, y),
        RepairShape::Brush { strokes } => crate::local::compose_strokes(strokes, x, y),
        RepairShape::Area {
            components,
            inverted,
        } => {
            if components.is_empty() {
                return 0.0;
            }
            let mut accum = 0.0f32;
            for component in components {
                if !component.enabled {
                    continue;
                }
                let w = component_weight(component, x, y, ranges);
                accum = match component.blend {
                    BlendOp::Add => accum + (1.0 - accum) * w,
                    BlendOp::Subtract => accum * (1.0 - w),
                    BlendOp::Intersect => accum * w,
                };
            }
            let accum = accum.clamp(0.0, 1.0);
            if *inverted { 1.0 - accum } else { accum }
        }
    }
}

/// 边缘调节：内缩/外扩用围绕 0.5 的仿射，羽化用 4 方向邻域。全零时原样返回。
fn apply_edge(
    shape: &RepairShape,
    edge: EdgeAdjust,
    base: f32,
    x: f32,
    y: f32,
    ranges: &RangeLookup<'_>,
) -> f32 {
    if edge.is_neutral() {
        return base;
    }
    let inset = f32::from(edge.inset);
    let feather = f32::from(edge.feather);
    let mut w = (base - 0.5) * (1.0 + inset / 128.0) + 0.5;
    if feather > 0.0 {
        let radius = (feather / 4.0).max(1.0);
        let mut sum = 0.0f32;
        for (dx, dy) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)] {
            sum += shape_weight(shape, x + dx * radius, y + dy * radius, ranges);
        }
        let blend = (feather / (feather + 8.0)).clamp(0.0, 0.9);
        w = w * (1.0 - blend) + (sum / 4.0) * blend;
    }
    w.clamp(0.0, 1.0)
}

/// V4-24/1.2：按与取样修复相同的覆盖解释求形状在 (x, y) 处的权重。
/// 生成式草稿把套索／画笔目标与保护栅格化为 O 网格蒙版时复用，不复制求值规则。
#[must_use]
pub fn repair_shape_weight(
    shape: &RepairShape,
    refine: &CoverageRefine,
    bindings: &[RangeBinding],
    x: f32,
    y: f32,
) -> f32 {
    let ranges = RangeLookup::new(bindings);
    coverage_weight(shape, refine, x, y, &ranges)
}

/// 一层覆盖的最终权重：基础形状 → 边缘 → 人工补擦 → 钳制。
fn coverage_weight(
    shape: &RepairShape,
    refine: &CoverageRefine,
    x: f32,
    y: f32,
    ranges: &RangeLookup<'_>,
) -> f32 {
    if !shape.is_effective() && refine.strokes.is_empty() {
        return 0.0;
    }
    let base = shape_weight(shape, x, y, ranges);
    let edged = apply_edge(shape, refine.edge, base, x, y, ranges);
    compose_strokes_from(edged, &refine.strokes, x, y).clamp(0.0, 1.0)
}

// ---------- 修复前工作图 B 的取样 ----------

/// 取 B 上一个像素（已应用同一套全图点算子）。越界或全透明返回 `None`。
fn sample_b_pixel(
    image: &WorkingImage,
    x: u32,
    y: u32,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) -> Option<[f32; 3]> {
    let px = image.pixel(x, y)?;
    if px[3] == 0.0 {
        return None;
    }
    let mut rgb = [px[0], px[1], px[2]];
    apply_point(&mut rgb, x, y);
    Some(rgb)
}

/// V3-15：核对双线性取样的全部有效供体像素是否落在确认供体范围内。
/// 与 [`sample_b_bilinear`] 用同一组坐标和权重；权重为零的邻居不贡献，不要求覆盖。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "坐标由有限查询点钳制，负坐标先判无效"
)]
#[must_use]
fn donor_footprint_valid(index: usize, center: GradientEnd, ranges: &RangeLookup<'_>) -> bool {
    if index == usize::MAX {
        return false;
    }
    let fx = center.x - 0.5;
    let fy = center.y - 0.5;
    if !fx.is_finite() || !fy.is_finite() || fx < 0.0 || fy < 0.0 {
        return false;
    }
    let x0 = fx.floor();
    let y0 = fy.floor();
    let (x0, y0) = (x0 as u32, y0 as u32);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    for (dx, dy, w) in [
        (0u32, 0u32, (1.0 - tx) * (1.0 - ty)),
        (1, 0, tx * (1.0 - ty)),
        (0, 1, (1.0 - tx) * ty),
        (1, 1, tx * ty),
    ] {
        if w <= 0.0 {
            continue;
        }
        // 覆盖图按源像素中心取权重（+0.5）；任一有贡献的源像素在范围外即失败。
        if ranges.coverage_at(index, (x0 + dx) as f32 + 0.5, (y0 + dy) as f32 + 0.5) <= 0.0 {
            return false;
        }
    }
    true
}

/// 在 B 上按像素中心双线性取样，按 alpha 归一，保留目标 alpha。
///
/// 返回 `(rgb, valid_weight)`；`valid_weight` 为有效贡献的归一和，越界或全透明时为 0。
/// 不拉伸边界：取不到的邻居不贡献，不拿边缘像素往外推。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "坐标已在有限范围内，且图像尺寸远小于 2^24"
)]
fn sample_b_bilinear(
    image: &WorkingImage,
    center: GradientEnd,
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) -> ([f32; 3], f32) {
    let fx = center.x - 0.5;
    let fy = center.y - 0.5;
    if !fx.is_finite() || !fy.is_finite() {
        return ([0.0; 3], 0.0);
    }
    let x0 = fx.floor();
    let y0 = fy.floor();
    if x0 < 0.0 || y0 < 0.0 {
        return ([0.0; 3], 0.0);
    }
    let (x0, y0) = (x0 as u32, y0 as u32);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let mut acc = [0f64; 3];
    let mut weight = 0f32;
    // 2×2 邻域：像素中心分别落在 (x0+0.5, y0+0.5) …
    for (dx, dy, w) in [
        (0u32, 0u32, (1.0 - tx) * (1.0 - ty)),
        (1, 0, tx * (1.0 - ty)),
        (0, 1, (1.0 - tx) * ty),
        (1, 1, tx * ty),
    ] {
        if w <= 0.0 {
            continue;
        }
        let Some(rgb) = sample_b_pixel(image, x0 + dx, y0 + dy, apply_point) else {
            continue;
        };
        weight += w;
        for channel in 0..3 {
            acc[channel] += f64::from(w) * f64::from(rgb[channel]);
        }
    }
    if weight <= 0.0 {
        return ([0.0; 3], 0.0);
    }
    let rgb = [
        (acc[0] / f64::from(weight)) as f32,
        (acc[1] / f64::from(weight)) as f32,
        (acc[2] / f64::from(weight)) as f32,
    ];
    (rgb, (weight).min(1.0))
}

// ---------- 编译后的单项决策 ----------

#[derive(Debug, Clone)]
struct CompiledRepair {
    kind: RepairKind,
    enabled: bool,
    /// V4-16：v2 解释（固定来源 + 单层保护扣权）。
    operator_v2: bool,
    strength: f32,
    target: RepairShape,
    target_refine: CoverageRefine,
    protection: Option<crate::sampled_repair::Protection>,
    /// V3-14：人物边界上限 P′ 与最终保护覆盖在 ranges 中的索引；缺对象整项旁路。
    boundary: Option<usize>,
    protection_cover: Option<usize>,
    /// V3-15：人像供体范围索引；有值时全部取样足迹必须落在覆盖内。
    donor_cover: Option<usize>,
    target_anchor: GradientEnd,
    source_anchor: GradientEnd,
    /// 边界光色补偿量（线性 RGB，已限幅）；仿制不用。
    delta: [f32; 3],
    /// 引用对象是否齐全；缺对象时整项旁路（fail closed）。
    complete: bool,
}

#[derive(Debug, Clone)]
enum CompiledEntry {
    Sampled(CompiledRepair),
    Legacy(RepairSpot),
}

/// 一次执行内编译好的修复表：自动选源与边界补偿只算一次，所有块／分带共用。
pub struct SampledRepairResolver<'a> {
    image: &'a WorkingImage,
    entries: Vec<CompiledEntry>,
    /// 兼容项用原 `RepairResolver` 评分，保证旧圆点像素逐位一致。
    legacy: Option<RepairResolver<'a>>,
    ranges: RangeLookup<'a>,
    cancel: Option<&'a dyn Fn() -> bool>,
}

impl core::fmt::Debug for SampledRepairResolver<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("SampledRepairResolver")
            .field("entries", &self.entries.len())
            .field("cancel", &self.cancel.is_some())
            .finish()
    }
}

impl<'a> SampledRepairResolver<'a> {
    /// 从段编译求值表。`ranges` 已按 `object_id` 对应并核过源尺寸；缺失对象标为 broken。
    #[must_use]
    pub fn new(
        image: &'a WorkingImage,
        segment: Option<&SampledRepairSegment>,
        ranges: &'a [RangeBinding],
    ) -> Self {
        let ranges = RangeLookup::new(ranges);
        let mut entries = Vec::new();
        let mut legacy_spots = Vec::new();
        if let Some(segment) = segment {
            for entry in &segment.items {
                match entry {
                    RepairEntry::Legacy(spot) => {
                        legacy_spots.push(*spot);
                        entries.push(CompiledEntry::Legacy(*spot));
                    }
                    RepairEntry::Sampled(repair) => {
                        entries.push(CompiledEntry::Sampled(compile_repair(
                            image, repair, &ranges,
                        )));
                    }
                }
            }
        }
        // RepairResolver 内部自有点表副本，不需要借用 legacy_spots。
        let legacy = if legacy_spots.is_empty() {
            None
        } else {
            Some(RepairResolver::new(image, &legacy_spots))
        };
        Self {
            image,
            entries,
            legacy,
            ranges,
            cancel: None,
        }
    }

    #[must_use]
    pub fn with_cancel(mut self, cancel: &'a dyn Fn() -> bool) -> Self {
        self.cancel = Some(cancel);
        if let Some(legacy) = self.legacy.take() {
            self.legacy = Some(legacy.with_cancel(cancel));
        }
        self
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|check| check())
    }

    /// 这一像素是否在任何有效项的足迹内（含圆、笔画、区域的外接范围粗判）。
    /// 精确覆盖由 [`Self::color_at`] 逐项判；这里只是块级跳过。
    #[must_use]
    pub fn footprint_intersects(&self, x: u32, y: u32) -> bool {
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        self.entries.iter().any(|entry| match entry {
            CompiledEntry::Legacy(spot) => legacy_repair_weight(spot, px, py) > 0.0,
            CompiledEntry::Sampled(repair) => {
                if !repair.enabled || !repair.complete || repair.strength <= 0.0 {
                    return false;
                }
                coverage_weight(&repair.target, &repair.target_refine, px, py, &self.ranges) > 0.0
            }
        })
    }

    /// 对一个像素按列表顺序合成所有有效修复，返回修复后的线性 RGB。
    ///
    /// 每项都从同一份 B 取样；后项把结果混入累计颜色，不会把前项修过的内容再复制。
    /// 目标 alpha 不动；无有效取样或无效覆盖时保留进入该项的颜色。
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn color_at(
        &self,
        x: u32,
        y: u32,
        current: [f32; 3],
        apply_point: &impl Fn(&mut [f32; 3], u32, u32),
    ) -> [f32; 3] {
        if self.is_cancelled() {
            return current;
        }
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        let mut rgb = current;
        for entry in &self.entries {
            match entry {
                CompiledEntry::Legacy(spot) => {
                    let weight = legacy_repair_weight(spot, px, py);
                    if weight <= 0.0 {
                        continue;
                    }
                    // 兼容项用原 RepairResolver 评分，像素与旧圆点逐位一致。
                    let Some(legacy) = &self.legacy else {
                        continue;
                    };
                    let Some(decision) = legacy.decision(spot, apply_point) else {
                        continue;
                    };
                    let Some(donor) =
                        legacy_donor_color(self.image, spot, &decision, x, y, apply_point)
                    else {
                        continue;
                    };
                    blend(&mut rgb, donor, weight);
                }
                CompiledEntry::Sampled(repair) => {
                    apply_sampled(self, repair, px, py, &mut rgb, apply_point);
                }
            }
        }
        rgb
    }
}

/// V4-16：新保护笔迹按序混合——补画趋向全保护、擦除趋向零，按笔尖覆盖量线性混合。
fn compose_protection_strokes(mut coverage: f32, strokes: &[BrushStroke], x: f32, y: f32) -> f32 {
    for stroke in strokes {
        let w = crate::local::brush_coverage(stroke, x, y).clamp(0.0, 1.0);
        if w <= 0.0 {
            continue;
        }
        let target = if stroke.erase { 0.0 } else { 1.0 };
        coverage = coverage * (1.0 - w) + target * w;
    }
    coverage.clamp(0.0, 1.0)
}

/// V4-16：单项保护在同一套解释下的有效权重（v1 双层扣权；v2 单层混合）。
/// 供服务在把旧双层保护迁入新解释时冻结旧有效权重为底。
#[must_use]
pub fn repair_protection_weight(
    repair: &SampledRepair,
    bindings: &[RangeBinding],
    x: f32,
    y: f32,
) -> f32 {
    let ranges = RangeLookup::new(bindings);
    let cover = repair
        .protection_cover
        .as_ref()
        .map_or(0.0, |cover| ranges.weight(&cover.object_id, x, y))
        .clamp(0.0, 1.0);
    let operator_v2 = repair.algorithm_version >= super::SAMPLED_REPAIR_OPERATOR_VERSION;
    if operator_v2 {
        let mut effective = cover;
        if let Some(p) = &repair.protection {
            match &p.shape {
                RepairShape::Brush { strokes } => {
                    effective = compose_protection_strokes(effective, strokes, x, y);
                    effective = compose_protection_strokes(effective, &p.refine.strokes, x, y);
                }
                other => {
                    let shape_layer = coverage_weight(other, &p.refine, x, y, &ranges);
                    effective = effective.max(shape_layer);
                }
            }
        }
        effective.clamp(0.0, 1.0)
    } else {
        let old_shape = repair
            .protection
            .as_ref()
            .map_or(0.0, |p| coverage_weight(&p.shape, &p.refine, x, y, &ranges))
            .clamp(0.0, 1.0);
        1.0 - (1.0 - old_shape) * (1.0 - cover)
    }
}

fn blend(rgb: &mut [f32; 3], donor: [f32; 3], weight: f32) {
    let w = weight.clamp(0.0, 1.0);
    for channel in 0..3 {
        rgb[channel] = rgb[channel] * (1.0 - w) + donor[channel] * w;
    }
}

fn apply_sampled(
    resolver: &SampledRepairResolver<'_>,
    repair: &CompiledRepair,
    px: f32,
    py: f32,
    rgb: &mut [f32; 3],
    apply_point: &impl Fn(&mut [f32; 3], u32, u32),
) {
    if !repair.enabled || !repair.complete || repair.strength <= 0.0 {
        return;
    }
    let target = coverage_weight(
        &repair.target,
        &repair.target_refine,
        px,
        py,
        &resolver.ranges,
    );
    if target <= 0.0 {
        return;
    }
    // V3-14：人物边界 P′ 以 min 限定目标（审阅 R2：半覆盖 0.5 不衰减成 0.25）。
    let limited = match repair.boundary {
        Some(index) => target.min(resolver.ranges.coverage_at(index, px, py)),
        None => target,
    };
    let cover = repair
        .protection_cover
        .map_or(0.0, |index| resolver.ranges.coverage_at(index, px, py))
        .clamp(0.0, 1.0);
    let protection = if repair.operator_v2 {
        // V4-16：新保护以借用权重为底，按笔迹顺序混合；成像只按最终保护权重扣一次。
        let mut effective = cover;
        if let Some(p) = &repair.protection {
            match &p.shape {
                RepairShape::Brush { strokes } => {
                    effective = compose_protection_strokes(effective, strokes, px, py);
                    effective = compose_protection_strokes(effective, &p.refine.strokes, px, py);
                }
                other => {
                    let shape_layer = coverage_weight(other, &p.refine, px, py, &resolver.ranges);
                    effective = effective.max(shape_layer);
                }
            }
        }
        effective
    } else {
        // v1 旧双层扣权：手绘保护与借用覆盖分别扣一次（1−(1−p)(1−c)）。
        let old_shape = repair.protection.as_ref().map_or(0.0, |p| {
            coverage_weight(&p.shape, &p.refine, px, py, &resolver.ranges)
        });
        1.0 - (1.0 - old_shape.clamp(0.0, 1.0)) * (1.0 - cover)
    };
    let weight = limited * (1.0 - protection.clamp(0.0, 1.0)) * repair.strength;
    if weight <= 0.0 {
        return;
    }
    // q = p + (s − t)，按像素中心双线性取样。
    let query = GradientEnd {
        x: px + (repair.source_anchor.x - repair.target_anchor.x),
        y: py + (repair.source_anchor.y - repair.target_anchor.y),
    };
    // V3-15（审阅 R1）：人像修复的全部有效供体足迹必须落在确认供体范围内。
    // 双线性权重 > 0 的 2×2 源像素逐点核对，任一点越界（眼镜/邻人/保护区）即整项旁路。
    if let Some(index) = repair.donor_cover
        && !donor_footprint_valid(index, query, &resolver.ranges)
    {
        return;
    }
    let (mut donor, valid) = sample_b_bilinear(resolver.image, query, apply_point);
    if valid <= 0.0 {
        return;
    }
    if repair.kind.blends() {
        for (channel, value) in donor.iter_mut().enumerate() {
            *value = (*value + repair.delta[channel]).max(0.0);
        }
    }
    blend(rgb, donor, weight);
}

/// 编译单项：解析自动选源的确定锚点，并从外缘配对算边界补偿。
fn compile_repair(
    image: &WorkingImage,
    repair: &SampledRepair,
    ranges: &RangeLookup<'_>,
) -> CompiledRepair {
    let mut complete = repair.range_refs.iter().all(|id| ranges.contains(id))
        && components_complete(&repair.target, ranges)
        && repair
            .protection
            .as_ref()
            .is_none_or(|p| components_complete(&p.shape, ranges));
    // V3-14：边界与最终保护覆盖须能在 ranges 中按 object_id 找到；缺失整项旁路。
    let mut resolve_cover = |cover: &Option<crate::sampled_repair::AutoCoverRef>| -> Option<usize> {
        let reference = cover.as_ref()?;
        if let Some(index) = ranges.index_of(&reference.object_id) {
            Some(index)
        } else {
            complete = false;
            Some(usize::MAX)
        }
    };
    let boundary = resolve_cover(&repair.boundary);
    let protection_cover = resolve_cover(&repair.protection_cover);
    // V3-15：人像供体范围；缺对象整项旁路（fail closed，不用原锚点碰运气）。
    let donor_cover = if repair.donor_cover.is_some() {
        match resolve_cover(&repair.donor_cover) {
            Some(index) if index != usize::MAX => Some(index),
            _ => {
                complete = false;
                Some(usize::MAX)
            }
        }
    } else {
        None
    };
    let operator_v2 = repair.algorithm_version >= super::SAMPLED_REPAIR_OPERATOR_VERSION;
    // V4-16：v2 固定使用确认时的锚点；v1 旧 Auto 保留动态搜索与原回退。
    let source_anchor = if !operator_v2 && repair.source_mode == SourceMode::Auto {
        find_source(image, repair, ranges).unwrap_or(repair.source_anchor)
    } else {
        repair.source_anchor
    };
    let delta = if repair.kind.blends() {
        edge_delta(image, repair, source_anchor, ranges)
    } else {
        [0.0; 3]
    };
    CompiledRepair {
        kind: repair.kind,
        enabled: repair.enabled,
        operator_v2,
        strength: repair.strength.min(STRENGTH_LIMIT),
        target: repair.target.clone(),
        target_refine: repair.target_refine.clone(),
        protection: repair.protection.clone(),
        boundary,
        protection_cover,
        donor_cover,
        target_anchor: repair.target_anchor,
        source_anchor,
        delta,
        complete,
    }
}

fn components_complete(shape: &RepairShape, ranges: &RangeLookup<'_>) -> bool {
    match shape {
        RepairShape::Area { components, .. } => components.iter().all(|component| match &component
            .geometry
        {
            crate::manual_mask::ComponentGeometry::ColorRange { object_id, .. }
            | crate::manual_mask::ComponentGeometry::LuminanceRange { object_id, .. } => {
                ranges.contains(object_id)
            }
            _ => true,
        }),
        _ => true,
    }
}

/// 自动选源：围绕目标按固定方向／距离提出有界候选，淘汰与目标重叠、覆盖不足、
/// 缺少有效边界配对的候选，按亮度＋色差＋纹理差择优，同分按表序。
#[allow(clippy::cast_precision_loss)]
fn find_source(
    image: &WorkingImage,
    repair: &SampledRepair,
    ranges: &RangeLookup<'_>,
) -> Option<GradientEnd> {
    let scale = shape_scale(&repair.target);
    if scale <= 0.0 {
        return None;
    }
    let t = repair.target_anchor;
    let mut best: Option<(f32, GradientEnd)> = None;
    for direction in SOURCE_DIRECTIONS {
        for ratio in SOURCE_DISTANCES {
            let candidate = GradientEnd {
                x: t.x + direction[0] * scale * ratio,
                y: t.y + direction[1] * scale * ratio,
            };
            // 自重叠：候选中心落进目标足迹则淘汰（把瑕疵 itself 带回来）。
            if coverage_weight(
                &repair.target,
                &repair.target_refine,
                candidate.x,
                candidate.y,
                ranges,
            ) > 0.05
            {
                continue;
            }
            let Some((score, pairs)) = boundary_score(image, repair, candidate, ranges) else {
                continue;
            };
            if pairs < MIN_EDGE_PAIRS {
                continue;
            }
            if best.is_none_or(|(best_score, _)| score < best_score) {
                best = Some((score, candidate));
            }
        }
    }
    best.map(|(_, anchor)| anchor)
}

/// 目标典型尺度：圆用半径，笔迹用包围盒对角线的一半，区域用外接框。
fn shape_scale(shape: &RepairShape) -> f32 {
    match shape {
        RepairShape::Circle { radius, .. } => *radius,
        RepairShape::Brush { strokes } => stroke_scale(strokes),
        RepairShape::Area { components, .. } => {
            let mut scale = 0.0f32;
            for component in components {
                match &component.geometry {
                    crate::manual_mask::ComponentGeometry::Radial {
                        radius_x, radius_y, ..
                    } => scale = scale.max(radius_x.max(*radius_y)),
                    crate::manual_mask::ComponentGeometry::Lasso { points, .. } => {
                        for p in points {
                            scale = scale.max(p.x.abs().max(p.y.abs()));
                        }
                    }
                    _ => {}
                }
            }
            scale
        }
    }
}

fn stroke_scale(strokes: &[BrushStroke]) -> f32 {
    let mut scale = 0.0f32;
    for stroke in strokes {
        scale = scale.max(stroke.radius);
        for path in &stroke.paths {
            for p in path {
                scale = scale.max(p.x.abs().max(p.y.abs()));
            }
        }
    }
    scale
}

/// V4-16：新修复操作的找源建议。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SourceSuggestion {
    pub anchor: GradientEnd,
    /// 目标内部有像素落在透明/越界供体上（预览需标出，成像保留目标像素）。
    pub partial: bool,
    /// 有效供体像素占比（0…1）。
    pub valid_ratio: f32,
}

/// 目标实际足迹尺度：按形状外接框与半径计算，不再取绝对坐标最大值。
fn target_footprint_scale(shape: &RepairShape, anchor: GradientEnd) -> f32 {
    match shape {
        RepairShape::Circle { radius, .. } => (*radius).max(1.0),
        RepairShape::Brush { strokes } => {
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let mut radius = 1.0f32;
            for stroke in strokes {
                radius = radius.max(stroke.radius);
                for path in &stroke.paths {
                    for p in path {
                        min_x = min_x.min(p.x);
                        max_x = max_x.max(p.x);
                        min_y = min_y.min(p.y);
                        max_y = max_y.max(p.y);
                    }
                }
            }
            if !min_x.is_finite() {
                return 2.0;
            }
            let width = (max_x - min_x).max(0.0) + 2.0 * radius;
            let height = (max_y - min_y).max(0.0) + 2.0 * radius;
            (width.max(height) * 0.5).max(1.0)
        }
        RepairShape::Area { components, .. } => {
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let mut touch = |x: f32, y: f32| {
                min_x = min_x.min(x);
                max_x = max_x.max(x);
                min_y = min_y.min(y);
                max_y = max_y.max(y);
            };
            for component in components {
                if !component.enabled {
                    continue;
                }
                match &component.geometry {
                    crate::manual_mask::ComponentGeometry::Linear { start, end } => {
                        touch(start.x, start.y);
                        touch(end.x, end.y);
                    }
                    crate::manual_mask::ComponentGeometry::Radial {
                        center,
                        radius_x,
                        radius_y,
                        ..
                    } => {
                        touch(center.x - radius_x, center.y - radius_y);
                        touch(center.x + radius_x, center.y + radius_y);
                    }
                    crate::manual_mask::ComponentGeometry::Lasso { points, .. } => {
                        for p in points {
                            touch(p.x, p.y);
                        }
                    }
                    crate::manual_mask::ComponentGeometry::Brush { strokes } => {
                        for stroke in strokes {
                            for path in &stroke.paths {
                                for p in path {
                                    touch(p.x - stroke.radius, p.y - stroke.radius);
                                    touch(p.x + stroke.radius, p.y + stroke.radius);
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            if !min_x.is_finite() {
                return 2.0;
            }
            (anchor.x - min_x)
                .abs()
                .max((anchor.x - max_x).abs())
                .max((anchor.y - min_y).abs())
                .max((anchor.y - max_y).abs())
                .max(1.0)
        }
    }
}

/// V4-16：有界找源——按实际足迹尺度限定搜索距离，并核对位移后目标内部有可用供体。
///
/// 全透明或全越界的来源不能通过；部分无效时返回 `partial` 提示，成像保留目标像素。
#[must_use]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "搜索点与图像尺寸都在有限源网格内，坐标钳制后取样"
)]
pub fn search_sampled_source(
    image: &WorkingImage,
    repair: &SampledRepair,
    bindings: &[RangeBinding],
) -> Option<SourceSuggestion> {
    let ranges = RangeLookup::new(bindings);
    let scale = target_footprint_scale(&repair.target, repair.target_anchor).max(2.0);
    let (width, height) = (image.width(), image.height());
    if width == 0 || height == 0 {
        return None;
    }
    let distances = [1.5f32, 2.1, 2.8, 3.6];
    let mut best: Option<(f32, SourceSuggestion)> = None;
    let directions = [
        SOURCE_DIRECTIONS[0],
        SOURCE_DIRECTIONS[1],
        SOURCE_DIRECTIONS[2],
        SOURCE_DIRECTIONS[3],
        SOURCE_DIRECTIONS[4],
        SOURCE_DIRECTIONS[5],
        SOURCE_DIRECTIONS[6],
        SOURCE_DIRECTIONS[7],
    ];
    for direction in directions {
        for ratio in distances {
            let candidate = GradientEnd {
                x: repair.target_anchor.x + direction[0] * scale * ratio,
                y: repair.target_anchor.y + direction[1] * scale * ratio,
            };
            if !(0.0..=f64::from(width)).contains(&f64::from(candidate.x))
                || !(0.0..=f64::from(height)).contains(&f64::from(candidate.y))
            {
                continue;
            }
            if coverage_weight(
                &repair.target,
                &repair.target_refine,
                candidate.x,
                candidate.y,
                &ranges,
            ) > 0.05
            {
                continue;
            }
            let Some((score, pairs)) =
                bounded_boundary_score(image, repair, candidate, scale, &ranges)
            else {
                continue;
            };
            if pairs < MIN_EDGE_PAIRS {
                continue;
            }
            let valid_ratio = donor_validity(image, repair, candidate, scale, &ranges);
            if valid_ratio <= 0.0 {
                continue;
            }
            let total = score + (1.0 - valid_ratio) * 0.5;
            if best
                .as_ref()
                .is_none_or(|(best_score, _)| total < *best_score)
            {
                best = Some((
                    total,
                    SourceSuggestion {
                        anchor: candidate,
                        partial: valid_ratio < 0.999,
                        valid_ratio,
                    },
                ));
            }
        }
    }
    best.map(|(_, suggestion)| suggestion)
}

/// 外环评分（按足迹尺度定环带半径）。
fn bounded_boundary_score(
    image: &WorkingImage,
    repair: &SampledRepair,
    source: GradientEnd,
    scale: f32,
    ranges: &RangeLookup<'_>,
) -> Option<(f32, usize)> {
    let ring = scale * 1.15;
    let offset = (
        source.x - repair.target_anchor.x,
        source.y - repair.target_anchor.y,
    );
    let mut pairs = 0usize;
    let mut error = 0f64;
    for direction in RING_DIRECTIONS.iter().take(RING_SAMPLES) {
        let tx = repair.target_anchor.x + direction[0] * ring;
        let ty = repair.target_anchor.y + direction[1] * ring;
        if coverage_weight(&repair.target, &repair.target_refine, tx, ty, ranges) > 0.15 {
            continue;
        }
        let (Some(t), Some(s)) = (
            raw_b_pixel_at(image, tx, ty),
            raw_b_pixel_at(image, tx + offset.0, ty + offset.1),
        ) else {
            continue;
        };
        pairs += 1;
        let luma_gap = (luma(t) - luma(s)).abs();
        let chroma_gap = (0..3).map(|c| (t[c] - s[c]).abs()).fold(0f32, f32::max);
        error += f64::from(luma_gap + 0.5 * chroma_gap);
    }
    if pairs == 0 {
        None
    } else {
        Some(((error / pairs as f64) as f32, pairs))
    }
}

/// 目标内部取样点位移后的供体有效性占比；全无效返回 0（不代表可用来源）。
fn donor_validity(
    image: &WorkingImage,
    repair: &SampledRepair,
    source: GradientEnd,
    scale: f32,
    ranges: &RangeLookup<'_>,
) -> f32 {
    let offset = (
        source.x - repair.target_anchor.x,
        source.y - repair.target_anchor.y,
    );
    let span = scale.clamp(1.0, 64.0);
    let mut total = 0usize;
    let mut valid = 0usize;
    let steps = 5;
    for iy in 0..steps {
        for ix in 0..steps {
            let fx = (ix as f32 + 0.5) / steps as f32 * 2.0 - 1.0;
            let fy = (iy as f32 + 0.5) / steps as f32 * 2.0 - 1.0;
            let tx = repair.target_anchor.x + fx * span;
            let ty = repair.target_anchor.y + fy * span;
            if coverage_weight(&repair.target, &repair.target_refine, tx, ty, ranges) <= 0.15 {
                continue;
            }
            total += 1;
            let sx = tx + offset.0;
            let sy = ty + offset.1;
            if raw_b_pixel_at(image, sx, sy).is_some() {
                valid += 1;
            }
        }
    }
    if total == 0 {
        // 轮廓极细时退回目标锚点本身。
        let sx = repair.target_anchor.x + offset.0;
        let sy = repair.target_anchor.y + offset.1;
        return f32::from(u8::from(raw_b_pixel_at(image, sx, sy).is_some()));
    }
    valid as f32 / total as f32
}

/// 在无点算子的工作图上取一个像素（选源评分只看线性色，避免与补偿重复）。
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn raw_b_pixel(image: &WorkingImage, x: u32, y: u32) -> Option<[f32; 3]> {
    let px = image.pixel(x, y)?;
    (px[3] > 0.0).then_some([px[0], px[1], px[2]])
}

/// 沿目标外缘取环带配对，评分＝亮度差 + 色差 + 纹理起伏差。
fn boundary_score(
    image: &WorkingImage,
    repair: &SampledRepair,
    source: GradientEnd,
    ranges: &RangeLookup<'_>,
) -> Option<(f32, usize)> {
    let scale = shape_scale(&repair.target).max(1.0);
    let ring = scale * 1.15;
    let offset = (
        source.x - repair.target_anchor.x,
        source.y - repair.target_anchor.y,
    );
    let mut pairs = 0usize;
    let mut error = 0f64;
    for direction in RING_DIRECTIONS.iter().take(RING_SAMPLES) {
        let tx = repair.target_anchor.x + direction[0] * ring;
        let ty = repair.target_anchor.y + direction[1] * ring;
        if coverage_weight(&repair.target, &repair.target_refine, tx, ty, ranges) > 0.15 {
            continue;
        }
        let (Some(t), Some(s)) = (
            raw_b_pixel_at(image, tx, ty),
            raw_b_pixel_at(image, tx + offset.0, ty + offset.1),
        ) else {
            continue;
        };
        pairs += 1;
        let luma_gap = (luma(t) - luma(s)).abs();
        let chroma_gap = (0..3).map(|c| (t[c] - s[c]).abs()).fold(0f32, f32::max);
        error += f64::from(luma_gap + 0.5 * chroma_gap);
    }
    if pairs == 0 {
        None
    } else {
        Some(((error / pairs as f64) as f32, pairs))
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn raw_b_pixel_at(image: &WorkingImage, x: f32, y: f32) -> Option<[f32; 3]> {
    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 {
        return None;
    }
    raw_b_pixel(image, x as u32, y as u32)
}

/// 边界光色补偿：在目标外缘取「目标 − 来源」的线性 RGB 配对，去离群后限幅，
/// 得到这一项自己的补偿量；样本不足返回零（不借别处样本、不自动改算法）。
#[allow(clippy::cast_precision_loss)]
fn edge_delta(
    image: &WorkingImage,
    repair: &SampledRepair,
    source: GradientEnd,
    ranges: &RangeLookup<'_>,
) -> [f32; 3] {
    let scale = shape_scale(&repair.target).max(1.0);
    let ring = scale * 1.08;
    let offset = (
        source.x - repair.target_anchor.x,
        source.y - repair.target_anchor.y,
    );
    let mut samples: Vec<[f32; 3]> = Vec::new();
    for direction in RING_DIRECTIONS.iter().take(RING_SAMPLES) {
        let tx = repair.target_anchor.x + direction[0] * ring;
        let ty = repair.target_anchor.y + direction[1] * ring;
        if coverage_weight(&repair.target, &repair.target_refine, tx, ty, ranges) > 0.15 {
            continue;
        }
        let (Some(t), Some(s)) = (
            raw_b_pixel_at(image, tx, ty),
            raw_b_pixel_at(image, tx + offset.0, ty + offset.1),
        ) else {
            continue;
        };
        samples.push([t[0] - s[0], t[1] - s[1], t[2] - s[2]]);
    }
    if samples.len() < MIN_EDGE_PAIRS {
        return [0.0; 3];
    }
    // 稳健均值：逐通道排序去掉首尾各一个极值，再取均值并限幅。
    let mut delta = [0f32; 3];
    for channel in 0..3 {
        let mut values: Vec<f32> = samples.iter().map(|s| s[channel]).collect();
        values.sort_by(f32::total_cmp);
        let trimmed = &values[1..values.len() - 1];
        let mean = trimmed.iter().sum::<f32>() / trimmed.len() as f32;
        delta[channel] = mean.clamp(-MAX_COLOR_DELTA, MAX_COLOR_DELTA);
    }
    delta
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::GradientEnd;
    use crate::manual_mask::EdgeAdjust;
    use crate::work::WorkingImage;
    use crate::{AutoCoverRef, SAMPLED_REPAIR_OPERATOR_VERSION};

    fn identity() -> fn(&mut [f32; 3], u32, u32) {
        |_: &mut [f32; 3], _: u32, _: u32| {}
    }

    fn flat(w: u32, h: u32, value: f32) -> WorkingImage {
        let mut image = WorkingImage::zeros(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                image.set_pixel(x, y, [value, value, value, 1.0]);
            }
        }
        image
    }

    #[test]
    fn circle_weight_with_feather_falls_from_core_to_zero() {
        let shape = RepairShape::Circle {
            center: GradientEnd { x: 20.5, y: 20.5 },
            radius: 10.0,
            feather: 0.4,
        };
        let refine = CoverageRefine::default();
        let ranges = RangeLookup::default();
        assert_eq!(coverage_weight(&shape, &refine, 20.5, 20.5, &ranges), 1.0);
        assert!(coverage_weight(&shape, &refine, 29.0, 20.5, &ranges) > 0.0);
        assert_eq!(coverage_weight(&shape, &refine, 31.0, 20.5, &ranges), 0.0);
    }

    #[test]
    fn refine_strokes_can_add_and_erase_coverage() {
        let shape = RepairShape::Circle {
            center: GradientEnd { x: 20.5, y: 20.5 },
            radius: 6.0,
            feather: 0.0,
        };
        let erase = BrushStroke {
            erase: true,
            radius: 3.0,
            feather: 0.0,
            paths: vec![vec![GradientEnd { x: 20.5, y: 20.5 }]],
        };
        let refine = CoverageRefine {
            edge: EdgeAdjust::NEUTRAL,
            strokes: vec![erase],
        };
        let ranges = RangeLookup::default();
        assert_eq!(coverage_weight(&shape, &refine, 20.5, 20.5, &ranges), 0.0);
    }

    #[test]
    fn bilinear_sampling_normalizes_and_rejects_out_of_bounds() {
        let mut image = flat(40, 40, 0.5);
        image.set_pixel(10, 10, [1.0, 1.0, 1.0, 1.0]);
        let apply = identity();
        let (rgb, valid) = sample_b_bilinear(&image, GradientEnd { x: 10.5, y: 10.5 }, &apply);
        assert_eq!(valid, 1.0);
        assert!((rgb[0] - 1.0).abs() < 1e-6);
        let (_, valid) = sample_b_bilinear(&image, GradientEnd { x: -2.0, y: 10.5 }, &apply);
        assert_eq!(valid, 0.0);
    }

    #[test]
    fn transparent_source_pixels_are_not_sampled() {
        let mut image = flat(40, 40, 0.5);
        image.set_pixel(10, 10, [0.9, 0.9, 0.9, 0.0]);
        let apply = identity();
        let (_, valid) = sample_b_bilinear(&image, GradientEnd { x: 10.5, y: 10.5 }, &apply);
        assert_eq!(valid, 0.0);
    }

    /// 全幅常量覆盖绑定：便于在已知权重点核对边界/保护语义。
    fn constant_binding(object_id: &str, value: f32) -> RangeBinding {
        let reference = crate::manual_mask_range::RangeObjectRef {
            object_id: object_id.to_string(),
            kind: crate::manual_mask_range::RangeKind::Auto(
                crate::manual_mask_range::AutoSelectKind::Body,
            ),
            schema: crate::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "ab".to_string(),
            source_size: (40, 40),
            rect: crate::analysis::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 40,
                y1: 40,
            },
            width: 40,
            height: 40,
            content_id: String::new(),
            geometry_interpretation: crate::RANGE_GEOMETRY_VERSION,
            object_version: crate::AUTO_REGION_RULE_VERSION,
        };
        let samples = vec![value; 40 * 40];
        let coverage =
            crate::manual_mask_range::build_range_coverage(&reference, 40, 40, samples.into())
                .unwrap();
        RangeBinding {
            object_id: object_id.to_string(),
            coverage,
        }
    }

    /// 供体范围：除一个像素（眼镜/邻人占位）为 0 外，其余全覆盖。
    fn holed_binding(object_id: &str, hole: (u32, u32)) -> RangeBinding {
        let reference = crate::manual_mask_range::RangeObjectRef {
            object_id: object_id.to_string(),
            kind: crate::manual_mask_range::RangeKind::Auto(
                crate::manual_mask_range::AutoSelectKind::Body,
            ),
            schema: crate::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "ab".to_string(),
            source_size: (40, 40),
            rect: crate::analysis::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 40,
                y1: 40,
            },
            width: 40,
            height: 40,
            content_id: String::new(),
            geometry_interpretation: crate::RANGE_GEOMETRY_VERSION,
            object_version: crate::AUTO_REGION_RULE_VERSION,
        };
        let mut samples = vec![1.0; 40 * 40];
        samples[hole.1 as usize * 40 + hole.0 as usize] = 0.0;
        let coverage =
            crate::manual_mask_range::build_range_coverage(&reference, 40, 40, samples.into())
                .unwrap();
        RangeBinding {
            object_id: object_id.to_string(),
            coverage,
        }
    }

    /// 审阅 R1：供体锚点在覆盖内，但双线性足迹跨到被排除像素时整项旁路。
    #[test]
    fn donor_footprint_crossing_exclusion_is_blocked() {
        let image = flat(40, 40, 0.0);
        let mut repair = area_repair(None, None);
        repair.donor_cover = Some(AutoCoverRef {
            object_id: "donor".to_string(),
            develop_prefix: "dev".to_string(),
        });
        // 源锚点设为 36.0 → 目标 (20,20) 的查询中心 36.0,21.0，双线性源像素
        // (35,20)(36,20)(35,21)(36,21) 各占 0.25。令 (36,21) 为被排除像素。
        repair.source_anchor = GradientEnd { x: 36.0, y: 21.0 };
        let bindings = vec![holed_binding("donor", (36, 21))];
        let resolver = SampledRepairResolver::new(&image, Some(&segment_of(repair)), &bindings);
        assert!(!resolver.is_empty(), "供体对象齐全时不应整项旁路");
        let apply = identity();
        // 目标中心 (20,20) 权重为 1，来源色 0；若供体越界被拦，输出维持目标色 1。
        let out = resolver.color_at(20, 20, [1.0, 1.0, 1.0], &apply);
        assert_eq!(out, [1.0, 1.0, 1.0], "足迹跨出供体范围必须整项旁路");
    }

    /// 供体足迹全在覆盖内时正常混色（防止约束过严把合法修复也挡掉）。
    #[test]
    fn donor_footprint_inside_coverage_blends() {
        let image = flat(40, 40, 0.0);
        let mut repair = area_repair(None, None);
        repair.donor_cover = Some(AutoCoverRef {
            object_id: "donor".to_string(),
            develop_prefix: "dev".to_string(),
        });
        // 空洞放在远离取样足迹的位置。
        repair.source_anchor = GradientEnd { x: 36.0, y: 21.0 };
        let bindings = vec![holed_binding("donor", (5, 5))];
        let resolver = SampledRepairResolver::new(&image, Some(&segment_of(repair)), &bindings);
        let apply = identity();
        let out = resolver.color_at(20, 20, [1.0, 1.0, 1.0], &apply);
        assert!(out[0] < 1.0, "足迹全在覆盖内应正常混入来源色");
    }

    fn area_repair(boundary: Option<&str>, cover: Option<&str>) -> SampledRepair {
        let cover_ref = |id: &str| AutoCoverRef {
            object_id: id.to_string(),
            develop_prefix: "dev".to_string(),
        };
        SampledRepair {
            id: 1,
            kind: RepairKind::Area,
            enabled: true,
            strength: 1.0,
            algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
            target: RepairShape::Circle {
                center: GradientEnd { x: 20.5, y: 20.5 },
                radius: 10.0,
                feather: 0.0,
            },
            target_refine: CoverageRefine::default(),
            protection: None,
            boundary: boundary.map(cover_ref),
            protection_cover: cover.map(cover_ref),
            donor_cover: None,
            target_anchor: GradientEnd { x: 20.5, y: 20.5 },
            source_anchor: GradientEnd { x: 35.5, y: 20.5 },
            source_mode: SourceMode::Manual,
            range_refs: Vec::new(),
        }
    }

    /// 两处入口软边一致：人物边界 0.5 + 目标 1.0 时取 min 得 0.5，不是相乘得 0.5×0.5。
    /// 用修复混入来源色（0.0）的比例反推权重：min 得 0.5 → 输出 0.5；相乘得 0.25 → 0.75。
    #[test]
    fn boundary_uses_min_not_multiply_for_half_coverage() {
        let image = flat(40, 40, 0.0);
        let repair = area_repair(Some("boundary"), None);
        let bindings = vec![constant_binding("boundary", 0.5)];
        let resolver = SampledRepairResolver::new(&image, Some(&segment_of(repair)), &bindings);
        assert!(!resolver.is_empty(), "边界对象齐全时不应整项旁路");
        let apply = identity();
        // 中心点目标形状权重为 1，边界覆盖 0.5 → min 后 0.5；来源色 0.0，输出 1−0.5=0.5。
        let out = resolver.color_at(20, 20, [1.0, 1.0, 1.0], &apply);
        assert!(
            (out[0] - 0.5).abs() < 1e-6,
            "半覆盖边界应取 min 得权重 0.5，实际 {out:?}"
        );
    }

    #[test]
    fn protection_cover_zeroes_weight_at_full_protection() {
        let image = flat(40, 40, 0.0);
        let repair = area_repair(None, Some("protect"));
        let bindings = vec![constant_binding("protect", 1.0)];
        let resolver = SampledRepairResolver::new(&image, Some(&segment_of(repair)), &bindings);
        let apply = identity();
        let out = resolver.color_at(20, 20, [1.0, 1.0, 1.0], &apply);
        assert!(
            (out[0] - 1.0).abs() < 1e-6,
            "全保护处应保持原样（权重 0），实际 {out:?}"
        );
    }

    #[test]
    fn missing_boundary_or_cover_bypasses_whole_repair() {
        let image = flat(40, 40, 0.0);
        let repair = area_repair(Some("missing"), None);
        let bindings: Vec<RangeBinding> = Vec::new();
        let resolver = SampledRepairResolver::new(&image, Some(&segment_of(repair)), &bindings);
        let apply = identity();
        let out = resolver.color_at(20, 20, [1.0, 1.0, 1.0], &apply);
        assert!((out[0] - 1.0).abs() < 1e-6, "旁路不得改动像素");
    }

    fn segment_of(repair: SampledRepair) -> SampledRepairSegment {
        SampledRepairSegment {
            version: crate::SAMPLED_REPAIR_SEGMENT_VERSION,
            items: vec![RepairEntry::Sampled(repair)],
        }
    }
}
