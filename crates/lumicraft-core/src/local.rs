//! 局部选区（C07）：几何、参数、权重与画笔索引。
//!
//! 设计分工（`openspec/changes/2026-12-04-deliver-local-adjustments/design.md` D1–D3）：
//! - 选区是**每张照片的编辑数据**，以不随列表位置变化的 ID 定位；几何、开关与参数分属各区。
//! - 选区只产生 `[0, 1]` 权重，作用在方向校正后的源网格 **S** 的像素中心；
//!   线性、径向、画笔共用同一求值入口，预览与导出跑同一份结果。
//! - 上限在**解码、接纳与读档**三处执行：单图 8 区、共 128 条已确认笔画、每条 512 点、
//!   全图 8192 点（擦除同计）。超限整次拒绝，不截断后当作成功。
//!
//! 本模块不含文档 schema：`EditDocument` 只把 [`LocalRegion`] 当作一个字段。

use core::fmt;
use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisBinding, AnalysisError, CoverageMap, PersonMaskBinding};
use crate::auto_mask::{AutoMaskBinding, AutoRegionKind};
use crate::document::{DocumentError, GradientEnd};
use crate::param::{ParamSet, ParamValue, SourceKind, spec_for_str};

/// 单图选区上限。
pub const MAX_LOCAL_REGIONS: usize = 8;
/// 单图已确认笔画上限（加画与擦除同计）。
pub const MAX_LOCAL_STROKES: usize = 128;
/// 单条笔画（所有子路径合计）的点数上限。
pub const MAX_STROKE_POINTS: usize = 512;
/// 单图所有笔画点数上限。
pub const MAX_LOCAL_POINTS: usize = 8192;
/// 画笔半径下限（源像素）。
pub const MIN_BRUSH_RADIUS: f32 = 1.0;
/// 画笔半径上限（源像素）。
pub const MAX_BRUSH_RADIUS: f32 = 1024.0;

/// 局部参数白名单：局部首批只开放曝光、高光、阴影（C07 D1）。
pub const LOCAL_ADJUSTMENT_KEYS: [&str; 3] = ["exposure.ev", "tone.highlights", "tone.shadows"];

/// 选区 ID：创建手势开始时固定，撤销后同一会话不复用；存档内必须唯一且非零。
pub type RegionId = u32;

/// 一种选区几何。`kind` 是线上与存档共用的稳定判别字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RegionGeometry {
    /// 线性渐变：起点权重 0、终点权重 1，中间线性过渡并截断。
    Linear {
        start: GradientEnd,
        end: GradientEnd,
    },
    /// 径向渐变：S 轴对齐椭圆，`feather` 是相对半轴的羽化比例。
    Radial {
        center: GradientEnd,
        radius_x: f32,
        radius_y: f32,
        feather: f32,
    },
    /// 画笔：按时间排序的加画／擦除笔画。
    Brush { strokes: Vec<BrushStroke> },
    /// 确认人物覆盖：对象本体在有版本档库中，文档只存稳定引用与按序手修。
    /// 允许首笔擦除基础覆盖，因为基础蒙版本身已经是加画区。
    Person {
        object_id: String,
        strokes: Vec<BrushStroke>,
    },
    /// C18 确认主体／天空覆盖：每方案每类至多一区，`inverted` 是当前反选状态，
    /// 每笔额外记住落笔时所在的反选侧，反转后仍按用户当时所见解释加／减。
    Auto {
        auto_kind: AutoRegionKind,
        object_id: String,
        inverted: bool,
        strokes: Vec<AutoStroke>,
    },
}

/// 一笔自动区手修：几何与既有画笔一致，额外的 `inverted` 是落笔时的作用侧。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoStroke {
    pub stroke: BrushStroke,
    pub inverted: bool,
}

impl AutoStroke {
    #[must_use]
    pub fn point_count(&self) -> usize {
        self.stroke.point_count()
    }

    /// 形状校验：几何与点数走既有画笔规则，反选侧只是解释标记。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的局部几何分支。
    pub fn validate(&self) -> Result<(), DocumentError> {
        self.stroke.validate()
    }
}

impl RegionGeometry {
    /// 工具类型名，用于右栏列表与日志。
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Linear { .. } => "linear",
            Self::Radial { .. } => "radial",
            Self::Brush { .. } => "brush",
            Self::Person { .. } => "person",
            Self::Auto { auto_kind, .. } => auto_kind.as_str(),
        }
    }

    /// 该几何是否含可生效的形状。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        match self {
            Self::Linear { .. } | Self::Radial { .. } => true,
            Self::Brush { strokes } => !strokes.is_empty(),
            Self::Person { object_id, .. } | Self::Auto { object_id, .. } => !object_id.is_empty(),
        }
    }
}

/// 一条画笔笔画：一次按下到松手。
///
/// 一笔可含多个**非空子路径**：出图再进入时另起子路径，求值只连接同一子路径的相邻点。
/// 存档、候选替换与求值都保留断点；撤销与点数上限按整笔计。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrushStroke {
    /// `true` 为擦除；首笔必须是加画。
    pub erase: bool,
    /// 刷头半径（源像素，1…1024）。
    pub radius: f32,
    /// 羽化比例（0…1）；0 即硬边。
    pub feather: f32,
    /// 子路径；每项至少一个点。单点子路径是圆。
    pub paths: Vec<Vec<GradientEnd>>,
}

impl BrushStroke {
    /// 本笔点数（所有子路径合计）。
    #[must_use]
    pub fn point_count(&self) -> usize {
        self.paths.iter().map(Vec::len).sum()
    }

    /// 形状校验：半径、羽化、子路径非空、点数与坐标有限。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的局部几何分支。
    pub fn validate(&self) -> Result<(), DocumentError> {
        if !self.radius.is_finite()
            || !(MIN_BRUSH_RADIUS..=MAX_BRUSH_RADIUS).contains(&self.radius)
            || !self.feather.is_finite()
            || !(0.0..=1.0).contains(&self.feather)
        {
            return Err(DocumentError::LocalGeometry);
        }
        if self.paths.is_empty() {
            return Err(DocumentError::LocalGeometry);
        }
        let mut points = 0usize;
        for path in &self.paths {
            if path.is_empty() {
                return Err(DocumentError::LocalGeometry);
            }
            points += path.len();
            for point in path {
                if !point.x.is_finite() || !point.y.is_finite() {
                    return Err(DocumentError::LocalNotFinite);
                }
            }
        }
        if points > MAX_STROKE_POINTS {
            return Err(DocumentError::LocalBrushLimits);
        }
        Ok(())
    }
}

/// 一个局部选区：稳定 ID、开关、带类型的几何与三个局部参数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalRegion {
    pub id: RegionId,
    pub enabled: bool,
    pub geometry: RegionGeometry,
    /// 只允许 [`LOCAL_ADJUSTMENT_KEYS`]；零值规范为缺席。
    pub params: ParamSet,
}

impl LocalRegion {
    /// 新建一个只带曝光的线性选区（旧单渐变迁读与测试共用）。
    #[must_use]
    pub fn linear(id: RegionId, start: GradientEnd, end: GradientEnd, exposure_ev: f32) -> Self {
        let mut params = ParamSet::new();
        if exposure_ev != 0.0 {
            let spec = spec_for_str("exposure.ev");
            if let Some(spec) = spec {
                let _ = params.insert(
                    &spec.key,
                    ParamValue::F32(exposure_ev),
                    SourceKind::Ordinary,
                );
            }
        }
        Self {
            id,
            enabled: true,
            geometry: RegionGeometry::Linear { start, end },
            params,
        }
    }

    /// 取一个局部 f32 参数；未设置时返回规格默认值。
    #[must_use]
    pub fn param(&self, key: &str) -> f32 {
        spec_for_str(key).map_or(0.0, |spec| self.params.f32(&spec.key))
    }

    /// 三个局部参数是否全为默认值（零）。
    #[must_use]
    pub fn params_are_neutral(&self) -> bool {
        LOCAL_ADJUSTMENT_KEYS
            .iter()
            .all(|key| self.param(key) == 0.0)
    }

    /// 本选区是否会改变画面：启用、有形状、参数非中性。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled && self.geometry.is_effective() && !self.params_are_neutral()
    }

    /// 几何与参数校验（不含与整份文档相关的 ID 唯一性）。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的局部分支。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "源尺寸远小于 2^24，u32→f32 精确（与 LinearGradient::validate 同一口径）"
    )]
    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), DocumentError> {
        if self.id == 0 {
            return Err(DocumentError::LocalRegionId);
        }
        match &self.geometry {
            RegionGeometry::Linear { start, end } => {
                validate_endpoints(*start, *end, extent)?;
            }
            RegionGeometry::Radial {
                center,
                radius_x,
                radius_y,
                feather,
            } => {
                if !center.x.is_finite()
                    || !center.y.is_finite()
                    || !radius_x.is_finite()
                    || !radius_y.is_finite()
                    || !feather.is_finite()
                {
                    return Err(DocumentError::LocalNotFinite);
                }
                let w = extent.0 as f32;
                let h = extent.1 as f32;
                if center.x < 0.0 || center.y < 0.0 || center.x > w || center.y > h {
                    return Err(DocumentError::LocalOutOfBounds);
                }
                if !(1.0..=w.max(1.0)).contains(radius_x)
                    || !(1.0..=h.max(1.0)).contains(radius_y)
                    || !(0.0..=1.0).contains(feather)
                {
                    return Err(DocumentError::LocalGeometry);
                }
            }
            RegionGeometry::Brush { strokes } => {
                validate_strokes(strokes, false)?;
            }
            RegionGeometry::Person { object_id, strokes } => {
                if object_id.is_empty() {
                    return Err(DocumentError::LocalGeometry);
                }
                validate_strokes(strokes, true)?;
            }
            RegionGeometry::Auto {
                object_id, strokes, ..
            } => {
                if object_id.is_empty() || strokes.len() > MAX_LOCAL_STROKES {
                    return Err(DocumentError::LocalBrushLimits);
                }
                let mut total = 0usize;
                for stroke in strokes {
                    stroke.validate()?;
                    total += stroke.point_count();
                }
                if total > MAX_LOCAL_POINTS {
                    return Err(DocumentError::LocalBrushLimits);
                }
            }
        }
        for (key, value) in self.params.iter() {
            if !LOCAL_ADJUSTMENT_KEYS.contains(&key) {
                return Err(DocumentError::LocalParamKey(key.to_string()));
            }
            let spec =
                spec_for_str(key).ok_or_else(|| DocumentError::LocalParamKey(key.to_string()))?;
            spec.validate(value, source)
                .map_err(|_| DocumentError::LocalParam)?;
        }
        Ok(())
    }
}

fn validate_strokes(strokes: &[BrushStroke], allow_first_erase: bool) -> Result<(), DocumentError> {
    if strokes.len() > MAX_LOCAL_STROKES {
        return Err(DocumentError::LocalBrushLimits);
    }
    if !allow_first_erase && strokes.first().is_some_and(|stroke| stroke.erase) {
        return Err(DocumentError::LocalGeometry);
    }
    let mut total = 0usize;
    for stroke in strokes {
        stroke.validate()?;
        total += stroke.point_count();
    }
    if total > MAX_LOCAL_POINTS {
        return Err(DocumentError::LocalBrushLimits);
    }
    Ok(())
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "源尺寸远小于 2^24，u32→f32 精确"
)]
fn validate_endpoints(
    start: GradientEnd,
    end: GradientEnd,
    extent: (u32, u32),
) -> Result<(), DocumentError> {
    if [start, end]
        .iter()
        .any(|e| !e.x.is_finite() || !e.y.is_finite())
    {
        return Err(DocumentError::LocalNotFinite);
    }
    let w = extent.0 as f32;
    let h = extent.1 as f32;
    if [start, end]
        .iter()
        .any(|e| e.x < 0.0 || e.y < 0.0 || e.x > w || e.y > h)
    {
        return Err(DocumentError::LocalOutOfBounds);
    }
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    if dx * dx + dy * dy < 1.0 {
        return Err(DocumentError::LocalGeometry);
    }
    Ok(())
}

/// 整份文档的选区表校验：数量、ID 唯一与逐区规则。
///
/// # Errors
///
/// 见 [`DocumentError`]。
pub fn validate_regions(
    regions: &[LocalRegion],
    extent: (u32, u32),
    source: SourceKind,
) -> Result<(), DocumentError> {
    if regions.len() > MAX_LOCAL_REGIONS {
        return Err(DocumentError::LocalRegionCount);
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut kinds = std::collections::BTreeSet::new();
    for region in regions {
        region.validate(extent, source)?;
        if !ids.insert(region.id) {
            return Err(DocumentError::LocalRegionId);
        }
        if let RegionGeometry::Auto { auto_kind, .. } = region.geometry
            && !kinds.insert(auto_kind)
        {
            return Err(DocumentError::LocalRegionCount);
        }
    }
    Ok(())
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 线性权重：源坐标点上的投影截断到 `[0, 1]`。
#[must_use]
pub fn linear_weight(start: GradientEnd, end: GradientEnd, x: f32, y: f32) -> f32 {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let denom = dx * dx + dy * dy;
    if denom == 0.0 {
        // 校验过的选区不会走到这里；真到了就把整幅判给终点而不是留下 NaN。
        return 1.0;
    }
    let t = ((x - start.x) * dx + (y - start.y) * dy) / denom;
    t.clamp(0.0, 1.0)
}

/// 径向权重：内圈 `1−feather` 内为 1，平滑降到椭圆边界的 0；羽化为 0 即硬边。
#[must_use]
pub fn radial_weight(
    center: GradientEnd,
    radius_x: f32,
    radius_y: f32,
    feather: f32,
    x: f32,
    y: f32,
) -> f32 {
    let nx = (x - center.x) / radius_x;
    let ny = (y - center.y) / radius_y;
    let distance = (nx * nx + ny * ny).sqrt();
    if feather <= 0.0 {
        return if distance <= 1.0 { 1.0 } else { 0.0 };
    }
    let inner = 1.0 - feather;
    if distance <= inner {
        1.0
    } else if distance >= 1.0 {
        0.0
    } else {
        1.0 - smoothstep(inner, 1.0, distance)
    }
}

/// V4-15：单笔刷头的原始覆盖权重（忽略加/擦标记），供景深修正按覆盖混合使用。
#[must_use]
pub fn brush_coverage(stroke: &BrushStroke, x: f32, y: f32) -> f32 {
    brush_weight(stroke, x, y).clamp(0.0, 1.0)
}

/// 单笔刷头权重：到子路径最近距离的径向轮廓。
fn brush_weight(stroke: &BrushStroke, x: f32, y: f32) -> f32 {
    let mut nearest = f32::INFINITY;
    for path in &stroke.paths {
        if path.len() == 1 {
            let point = path[0];
            nearest = nearest.min(hypot(x - point.x, y - point.y));
            continue;
        }
        for pair in path.windows(2) {
            nearest = nearest.min(distance_to_segment(x, y, pair[0], pair[1]));
            if nearest == 0.0 {
                break;
            }
        }
    }
    if !nearest.is_finite() {
        return 0.0;
    }
    let radius = stroke.radius;
    if nearest >= radius {
        return 0.0;
    }
    if stroke.feather <= 0.0 {
        return 1.0;
    }
    let inner = radius * (1.0 - stroke.feather);
    if nearest <= inner {
        1.0
    } else {
        1.0 - smoothstep(inner, radius, nearest)
    }
}

fn hypot(dx: f32, dy: f32) -> f32 {
    (dx * dx + dy * dy).sqrt()
}

fn distance_to_segment(point_x: f32, point_y: f32, from: GradientEnd, to: GradientEnd) -> f32 {
    let dx = to.x - from.x;
    let dy = to.y - from.y;
    let denom = dx * dx + dy * dy;
    if denom == 0.0 {
        return hypot(point_x - from.x, point_y - from.y);
    }
    let t = (((point_x - from.x) * dx + (point_y - from.y) * dy) / denom).clamp(0.0, 1.0);
    hypot(point_x - (from.x + t * dx), point_y - (from.y + t * dy))
}

/// 按顺序合成笔画：加画取最大覆盖，擦除按 `old × (1−w)` 削减。
#[must_use]
pub fn compose_strokes(strokes: &[BrushStroke], x: f32, y: f32) -> f32 {
    compose_strokes_from(0.0, strokes, x, y)
}

/// 把现有人物权重按同一笔序修边，不依赖该区局部参数的强度。
#[must_use]
pub fn compose_strokes_from(mut coverage: f32, strokes: &[BrushStroke], x: f32, y: f32) -> f32 {
    for stroke in strokes {
        let w = brush_weight(stroke, x, y);
        if w <= 0.0 {
            continue;
        }
        if stroke.erase {
            coverage *= 1.0 - w;
        } else if w > coverage {
            coverage = w;
        }
    }
    coverage
}

// ---- 编译后的求值入口 ----

/// 一条可剔除的笔段：起点、终点、半径、羽化与所属笔画。
#[derive(Debug, Clone, Copy)]
struct Segment {
    a: GradientEnd,
    b: GradientEnd,
    radius: f32,
    inner: f32,
    feather: f32,
    stroke: u32,
}

impl Segment {
    fn weight(&self, x: f32, y: f32) -> f32 {
        let distance = if self.a == self.b {
            hypot(x - self.a.x, y - self.a.y)
        } else {
            distance_to_segment(x, y, self.a, self.b)
        };
        if distance >= self.radius {
            return 0.0;
        }
        if self.feather <= 0.0 {
            return 1.0;
        }
        if distance <= self.inner {
            1.0
        } else {
            1.0 - smoothstep(self.inner, self.radius, distance)
        }
    }
}

/// 画笔索引：源空间均匀网格 + 少量"大足迹"段兜底。
///
/// 目标只为"当前源足迹"服务：不生成整张蒙版，查询只看覆盖该像素的笔段。
#[derive(Debug, Clone)]
struct BrushIndex {
    segments: Vec<Segment>,
    /// 每条笔画的加／擦属性，按笔画顺序。
    erase: Vec<bool>,
    /// 每条笔画落笔时的反选侧；普通区恒为 false。
    inverted: Vec<bool>,
    /// 网格单元 → 段下标（按笔画、段序升序，天然分组）。
    cells: Vec<Vec<u32>>,
    cols: u32,
    rows: u32,
    cell: f32,
    /// 覆盖单元过多的大段：每次查询都检查，但数量有限。
    global: Vec<u32>,
}

/// 一个源足迹覆盖的单元范围。
const BRUSH_CELL: f32 = 64.0;
/// 单段最多登记进多少个单元，超过就进兜底表。
const MAX_CELLS_PER_SEGMENT: usize = 2048;

impl BrushIndex {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "网格行列由源尺寸与固定单元尺寸算出，已夹在非负整数范围"
    )]
    fn build(strokes: &[BrushStroke], extent: (u32, u32)) -> Self {
        let cell = BRUSH_CELL;
        let cols = (extent.0 as f32 / cell).ceil().max(1.0) as u32;
        let rows = (extent.1 as f32 / cell).ceil().max(1.0) as u32;
        let mut index = Self {
            segments: Vec::new(),
            erase: strokes.iter().map(|stroke| stroke.erase).collect(),
            inverted: vec![false; strokes.len()],
            cells: vec![Vec::new(); (cols as usize) * (rows as usize)],
            cols,
            rows,
            cell,
            global: Vec::new(),
        };
        for (stroke_idx, brush) in strokes.iter().enumerate() {
            index.push_stroke(stroke_idx, brush, &brush.paths);
        }
        index
    }

    /// 自动区的手修索引：每笔保留落笔时的反选侧，仍按同一网格与顺序求值。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "网格行列由源尺寸与固定单元尺寸算出，已夹在非负整数范围"
    )]
    fn build_auto(strokes: &[AutoStroke], extent: (u32, u32)) -> Self {
        let cell = BRUSH_CELL;
        let cols = (extent.0 as f32 / cell).ceil().max(1.0) as u32;
        let rows = (extent.1 as f32 / cell).ceil().max(1.0) as u32;
        let mut index = Self {
            segments: Vec::new(),
            erase: strokes.iter().map(|entry| entry.stroke.erase).collect(),
            inverted: strokes.iter().map(|entry| entry.inverted).collect(),
            cells: vec![Vec::new(); (cols as usize) * (rows as usize)],
            cols,
            rows,
            cell,
            global: Vec::new(),
        };
        for (stroke_idx, entry) in strokes.iter().enumerate() {
            index.push_stroke(stroke_idx, &entry.stroke, &entry.stroke.paths);
        }
        index
    }

    fn push_stroke(&mut self, stroke_idx: usize, brush: &BrushStroke, paths: &[Vec<GradientEnd>]) {
        let stroke = u32::try_from(stroke_idx).unwrap_or(u32::MAX);
        let radius = brush.radius;
        let inner = radius * (1.0 - brush.feather);
        for path in paths {
            if path.len() == 1 {
                self.push(Segment {
                    a: path[0],
                    b: path[0],
                    radius,
                    inner,
                    feather: brush.feather,
                    stroke,
                });
                continue;
            }
            for pair in path.windows(2) {
                self.push(Segment {
                    a: pair[0],
                    b: pair[1],
                    radius,
                    inner,
                    feather: brush.feather,
                    stroke,
                });
            }
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "单元行列与段下标都已夹在非负整数范围"
    )]
    fn push(&mut self, segment: Segment) {
        let index = u32::try_from(self.segments.len()).unwrap_or(u32::MAX);
        self.segments.push(segment);
        let min_x = segment.a.x.min(segment.b.x) - segment.radius;
        let max_x = segment.a.x.max(segment.b.x) + segment.radius;
        let min_y = segment.a.y.min(segment.b.y) - segment.radius;
        let max_y = segment.a.y.max(segment.b.y) + segment.radius;
        let c0 = (min_x / self.cell).floor().max(0.0) as u32;
        let c1 = (max_x / self.cell).floor().max(0.0) as u32;
        let r0 = (min_y / self.cell).floor().max(0.0) as u32;
        let r1 = (max_y / self.cell).floor().max(0.0) as u32;
        let c1 = c1.min(self.cols.saturating_sub(1));
        let r1 = r1.min(self.rows.saturating_sub(1));
        if c0 > c1 || r0 > r1 {
            return;
        }
        let span = (u64::from(c1 - c0) + 1) * (u64::from(r1 - r0) + 1);
        if span > u64::try_from(MAX_CELLS_PER_SEGMENT).unwrap_or(u64::MAX) {
            self.global.push(index);
            return;
        }
        for row in r0..=r1 {
            for col in c0..=c1 {
                let cell = (row as usize) * (self.cols as usize) + col as usize;
                self.cells[cell].push(index);
            }
        }
    }

    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "查询点来自源像素中心，行列都落在网格内"
    )]
    fn coverage(&self, x: f32, y: f32) -> f32 {
        self.coverage_from(0.0, x, y)
    }

    /// 从一份已确认的基础覆盖开始按笔画顺序合成；人物区允许首笔擦除。
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "查询点来自源像素中心，行列都落在网格内"
    )]
    fn coverage_from(&self, base: f32, x: f32, y: f32) -> f32 {
        let col = (x / self.cell).floor().max(0.0) as usize;
        let row = (y / self.cell).floor().max(0.0) as usize;
        if col >= self.cols as usize || row >= self.rows as usize {
            return base;
        }
        let cell = &self.cells[row * self.cols as usize + col];
        let mut coverage = base;
        let mut current: Option<u32> = None;
        let mut stroke_max = 0.0f32;
        let mut visit = |index: u32| {
            let Some(segment) = self.segments.get(index as usize) else {
                return;
            };
            if current != Some(segment.stroke) {
                if let Some(stroke) = current {
                    coverage = self.apply(stroke, coverage, stroke_max);
                }
                current = Some(segment.stroke);
                stroke_max = 0.0;
            }
            let w = segment.weight(x, y);
            if w > stroke_max {
                stroke_max = w;
            }
        };
        for &index in cell {
            visit(index);
        }
        for &index in &self.global {
            visit(index);
        }
        if let Some(stroke) = current {
            coverage = self.apply(stroke, coverage, stroke_max);
        }
        coverage
    }

    fn apply(&self, stroke: u32, coverage: f32, weight: f32) -> f32 {
        if weight <= 0.0 {
            return coverage;
        }
        let inverted = self.inverted.get(stroke as usize).copied().unwrap_or(false);
        // 先把工作权重切到该笔落笔时所见的一侧；反选笔结束后再切回基础侧。
        let mut side = if inverted { 1.0 - coverage } else { coverage };
        side = if self.erase.get(stroke as usize).copied().unwrap_or(false) {
            side * (1.0 - weight)
        } else if weight > side {
            weight
        } else {
            side
        };
        if inverted { 1.0 - side } else { side }
    }
}

#[derive(Debug, Clone)]
enum CompiledGeometry {
    Linear {
        start: GradientEnd,
        end: GradientEnd,
    },
    Radial {
        center: GradientEnd,
        radius_x: f32,
        radius_y: f32,
        feather: f32,
    },
    Brush(BrushIndex),
    Person {
        coverage: CoverageMap,
        strokes: BrushIndex,
    },
    Auto {
        coverage: CoverageMap,
        strokes: BrushIndex,
        inverted: bool,
    },
}

#[derive(Debug, Clone)]
struct CompiledRegion {
    geometry: CompiledGeometry,
    ev: f32,
    highlights: f32,
    shadows: f32,
}

impl CompiledGeometry {
    fn weight(&self, x: f32, y: f32) -> f32 {
        match self {
            Self::Linear { start, end } => linear_weight(*start, *end, x, y),
            Self::Radial {
                center,
                radius_x,
                radius_y,
                feather,
            } => radial_weight(*center, *radius_x, *radius_y, *feather, x, y),
            Self::Brush(index) => index.coverage(x, y),
            Self::Person { coverage, strokes } => {
                strokes.coverage_from(coverage.weight_at(x, y), x, y)
            }
            Self::Auto {
                coverage,
                strokes,
                inverted,
            } => {
                let edited = strokes.coverage_from(coverage.weight_at(x, y), x, y);
                if *inverted { 1.0 - edited } else { edited }
            }
        }
    }
}

impl CompiledRegion {
    fn weight(&self, x: f32, y: f32) -> f32 {
        self.geometry.weight(x, y)
    }

    /// 本区在入口亮度 `y` 下的指数：`EV + 高光响应 + 阴影响应`（C05 同一响应函数）。
    fn exponent(&self, y: f32) -> f32 {
        let mut exponent = self.ev;
        if self.highlights != 0.0 {
            exponent += 0.50 * self.highlights * smoothstep(0.45, 0.80, y);
        }
        if self.shadows != 0.0 {
            exponent += 0.55 * self.shadows * (1.0 - smoothstep(0.08, 0.35, y));
        }
        exponent
    }
}

/// 一次执行内编译好的局部算子：只含启用且有效的选区。
///
/// 求值按**稳定文档顺序**累加 `w × 指数`，最后一次 `2^总指数` 乘到线性 RGB。
/// 单区纯曝光时与 C04–C06 的 `2^(w×EV)` 逐位等价（同一 f32 乘法与 `powf`）。
#[derive(Debug, Clone, Default)]
pub struct LocalOps {
    regions: Vec<CompiledRegion>,
    /// BR03 测试消费者：一份已核对的规范蒙版作为额外局部曝光权重来源。
    analysis: Option<AnalysisBinding>,
    /// V3-11：命名手动蒙版求值器；空表不改变任何像素。
    masks: crate::manual_mask::CompiledMasks,
    /// V3-11：全局黑白开关；开启时旁路局部颜色项，明暗仍生效。
    monochrome: bool,
}

fn compile_region(
    region: &LocalRegion,
    extent: (u32, u32),
    persons: &[PersonMaskBinding],
    autos: &[AutoMaskBinding],
) -> Result<Option<CompiledRegion>, AnalysisError> {
    if !region.is_effective() {
        return Ok(None);
    }
    let geometry = match &region.geometry {
        RegionGeometry::Linear { start, end } => CompiledGeometry::Linear {
            start: *start,
            end: *end,
        },
        RegionGeometry::Radial {
            center,
            radius_x,
            radius_y,
            feather,
        } => CompiledGeometry::Radial {
            center: *center,
            radius_x: *radius_x,
            radius_y: *radius_y,
            feather: *feather,
        },
        RegionGeometry::Brush { strokes } => {
            CompiledGeometry::Brush(BrushIndex::build(strokes, extent))
        }
        RegionGeometry::Person { object_id, strokes } => {
            let binding = persons
                .iter()
                .find(|binding| binding.reference().object_id == *object_id)
                .ok_or(AnalysisError::MissingPersonObject)?;
            binding.check_source_size(extent)?;
            CompiledGeometry::Person {
                coverage: binding.coverage().clone(),
                strokes: BrushIndex::build(strokes, extent),
            }
        }
        RegionGeometry::Auto {
            auto_kind: kind,
            object_id,
            inverted,
            strokes,
        } => {
            let binding = autos
                .iter()
                .find(|binding| binding.kind() == *kind && binding.object_id() == *object_id)
                .ok_or(AnalysisError::MissingAutoObject)?;
            binding.check_source_size(extent)?;
            CompiledGeometry::Auto {
                coverage: binding.coverage().clone(),
                strokes: BrushIndex::build_auto(strokes, extent),
                inverted: *inverted,
            }
        }
    };
    Ok(Some(CompiledRegion {
        geometry,
        ev: region.param("exposure.ev"),
        highlights: region.param("tone.highlights"),
        shadows: region.param("tone.shadows"),
    }))
}

impl LocalOps {
    /// 从文档选区表编译；禁用、无形状或参数全中性的区不参与成像。
    ///
    /// `extent` 只用于画笔索引的网格划分，不改变任何权重。
    #[must_use]
    pub fn compile(regions: &[LocalRegion], extent: (u32, u32)) -> Self {
        let mut compiled = Vec::new();
        for region in regions {
            if let Ok(Some(region)) = compile_region(region, extent, &[], &[]) {
                compiled.push(region);
            }
        }
        Self {
            regions: compiled,
            analysis: None,
            masks: crate::manual_mask::CompiledMasks::default(),
            monochrome: false,
        }
    }

    /// 带已确认人物覆盖的正式编译入口：人物引用没有解析到附件、或附件的 S 网格
    /// 与实际工作图不一致时整次失败，不静默退化成无人物或全图蒙版。
    ///
    /// # Errors
    ///
    /// 见 [`compile_region`]；人物覆盖对象缺失、版本或尺寸不符。
    pub fn compile_with_person(
        regions: &[LocalRegion],
        extent: (u32, u32),
        persons: &[PersonMaskBinding],
    ) -> Result<Self, AnalysisError> {
        let mut compiled = Vec::new();
        for region in regions {
            if let Some(region) = compile_region(region, extent, persons, &[])? {
                compiled.push(region);
            }
        }
        Ok(Self {
            regions: compiled,
            analysis: None,
            masks: crate::manual_mask::CompiledMasks::default(),
            monochrome: false,
        })
    }

    /// 从文档选区编译，并可绑定一份已核对的分析蒙版。
    ///
    /// # Errors
    ///
    /// 绑定的请求 S 尺寸与实际执行工作图尺寸不一致时拒绝，不挂到新键上。
    pub fn compile_with_analysis(
        regions: &[LocalRegion],
        extent: (u32, u32),
        analysis: Option<&AnalysisBinding>,
    ) -> Result<Self, AnalysisError> {
        let mut ops = Self::compile(regions, extent);
        if let Some(binding) = analysis {
            binding.check_source_size(extent)?;
            ops.analysis = Some(binding.clone());
        }
        Ok(ops)
    }

    /// C18 正式编译入口：人物、主体／天空覆盖与 BR03 测试消费者共用一份局部算子。
    /// 任一启用且有效的自动区没有解析到对应附件时整次失败，不退化成无蒙版。
    ///
    /// # Errors
    ///
    /// 见 [`compile_region`]；自动对象缺失、类型不符、版本或 S 网格不一致。
    pub fn compile_with_all(
        regions: &[LocalRegion],
        extent: (u32, u32),
        persons: &[PersonMaskBinding],
        autos: &[AutoMaskBinding],
        analysis: Option<&AnalysisBinding>,
    ) -> Result<Self, AnalysisError> {
        let mut compiled = Vec::new();
        for region in regions {
            if let Some(region) = compile_region(region, extent, persons, autos)? {
                compiled.push(region);
            }
        }
        let mut ops = Self {
            regions: compiled,
            analysis: None,
            masks: crate::manual_mask::CompiledMasks::default(),
            monochrome: false,
        };
        if let Some(binding) = analysis {
            binding.check_source_size(extent)?;
            ops.analysis = Some(binding.clone());
        }
        Ok(ops)
    }

    /// 是否没有任何有效选区，也没有分析消费者。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.regions.is_empty() && self.analysis.is_none()
    }

    /// 是否装配了分析消费者。
    #[must_use]
    pub const fn has_analysis(&self) -> bool {
        self.analysis.is_some()
    }

    /// V3-11：装配命名手动蒙版求值器。空表不改变像素；`monochrome` 旁路局部颜色项。
    #[must_use]
    pub fn with_masks(
        mut self,
        masks: crate::manual_mask::CompiledMasks,
        monochrome: bool,
    ) -> Self {
        self.masks = masks;
        self.monochrome = monochrome;
        self
    }

    /// V3-11：手动蒙版是否装配了有效贡献（旧区路径不受影响）。
    #[must_use]
    pub fn has_manual_masks(&self) -> bool {
        !self.masks.is_empty()
    }

    /// V3-11：把手动蒙版的明暗指数与颜色乘子**增量**作用到线性 RGB。
    ///
    /// 调用点在施加旧的局部增益**之后**调用它；因此此处只算手动蒙版自身的贡献，
    /// 旧的 `gain_at_pixel` 路径逐位不变（旧档逐字节兼容，R6 回归）。高光/阴影响应
    /// 用本步骤入口亮度；全局黑白开启时旁路局部颜色项。`rgb` 原地修改，alpha 不变。
    #[allow(
        clippy::cast_precision_loss,
        reason = "像素索引远小于 2^24，u32→f32 精确"
    )]
    pub fn apply_manual_masks(&self, px: u32, py: u32, rgb: &mut [f32; 3]) {
        if self.masks.is_empty() {
            return;
        }
        let x = px as f32 + 0.5;
        let y = py as f32 + 0.5;
        let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        let (exponent, color, chroma) = self.masks.local_effect_at(x, y, luma, self.monochrome);
        let gain = (2.0f32).powf(exponent);
        rgb[0] *= color[0] * gain;
        rgb[1] *= color[1] * gain;
        rgb[2] *= color[2] * gain;
        if chroma.to_bits() != 1.0_f32.to_bits() {
            let light = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
            for channel in rgb {
                *channel = light + (*channel - light) * chroma;
            }
        }
    }

    /// 源坐标点上的总指数；`rgb` 是**本步骤入口**的线性 RGB。
    #[must_use]
    pub fn exponent_at(&self, x: f32, y: f32, rgb: [f32; 3]) -> f32 {
        if self.is_empty() {
            return 0.0;
        }
        let luma = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2];
        let mut total = 0.0f32;
        for region in &self.regions {
            let weight = region.weight(x, y);
            if weight <= 0.0 {
                continue;
            }
            total += weight * region.exponent(luma);
        }
        if let Some(binding) = &self.analysis {
            let weight = binding.coverage.weight_at(x, y);
            if weight > 0.0 {
                total += weight * binding.consumer_ev;
            }
        }
        total
    }

    /// 像素中心上的增益 `2^总指数`。
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "像素索引远小于 2^24，u32→f32 精确"
    )]
    pub fn gain_at_pixel(&self, px: u32, py: u32, rgb: [f32; 3]) -> f32 {
        let x = px as f32 + 0.5;
        let y = py as f32 + 0.5;
        (2.0f32).powf(self.exponent_at(x, y, rgb))
    }
}

/// C19 T04 · 照片层的主体裁切消费者。
///
/// 从**确切修订**的唯一 `Subject` 自动区装配：复用 C18 同一份软覆盖、反选与有序
/// 手修笔求值器（含每笔落笔时的极性），与局部三参数的有效性筛选分开。局部曝光／
/// 高光／阴影全中性也仍可消费主体裁切（裁切开关独立于局部三项）。坏对象、类型／
/// 源／显影不符一律 fail closed——由构建入口拒绝，不在此退化成全幅。
#[derive(Debug, Clone)]
pub struct SubjectCutout {
    geometry: CompiledGeometry,
    /// 按 S 实际读取的覆盖与有序笔求值参数取的签名，供 C19 块键使用（D5）。
    signature: String,
}

impl SubjectCutout {
    /// 从一份已核对的 C18 主体绑定 + 该区反选与有序笔迹装配裁切消费者。
    ///
    /// # Errors
    ///
    /// 源尺寸与覆盖栅格不符时返回 [`AnalysisError`]。
    pub fn new(
        binding: &AutoMaskBinding,
        inverted: bool,
        strokes: &[AutoStroke],
        extent: (u32, u32),
    ) -> Result<Self, AnalysisError> {
        binding.check_source_size(extent)?;
        let geometry = CompiledGeometry::Auto {
            coverage: binding.coverage().clone(),
            strokes: BrushIndex::build_auto(strokes, extent),
            inverted,
        };
        // 签名取实际覆盖内容、映射解释、反选与每笔规范求值参数（坐标、半径、羽化、
        // 添减、极性、子路径与顺序）；包围盒只用于剔除，不在此表达。
        let mut sig = format!(
            "subject:content={}:inv={}:",
            binding.coverage().content_id(),
            u8::from(inverted)
        );
        for stroke in strokes {
            let _ = write!(sig, "p{}:", u8::from(stroke.inverted));
            canonical_auto_stroke(&mut sig, &stroke.stroke);
        }
        Ok(Self {
            geometry,
            signature: sig,
        })
    }

    /// S 像素中心的主体覆盖权重（含反选与有序笔迹求值），范围 [0,1]。
    #[must_use]
    #[allow(
        clippy::cast_precision_loss,
        reason = "像素索引远小于 2^24，u32→f32 精确"
    )]
    pub fn weight_at_pixel(&self, x: u32, y: u32) -> f32 {
        self.geometry
            .weight(x as f32 + 0.5, y as f32 + 0.5)
            .clamp(0.0, 1.0)
    }

    /// S 浮点坐标上的主体覆盖权重。
    #[must_use]
    pub fn weight_at(&self, x: f32, y: f32) -> f32 {
        self.geometry.weight(x, y).clamp(0.0, 1.0)
    }

    #[must_use]
    pub fn signature(&self) -> &str {
        &self.signature
    }
}

impl PartialEq for SubjectCutout {
    fn eq(&self, other: &Self) -> bool {
        self.signature == other.signature
    }
}

/// 有序笔迹的规范求值参数（半径、羽化、添减、子路径断点与顺序）。
fn canonical_auto_stroke(out: &mut String, stroke: &BrushStroke) {
    let _ = write!(
        out,
        "r{}:f{}:e{}:",
        canonical_f32(stroke.radius),
        canonical_f32(stroke.feather),
        u8::from(stroke.erase)
    );
    for (idx, path) in stroke.paths.iter().enumerate() {
        let _ = write!(out, "sub{idx}=");
        for point in path {
            let _ = write!(
                out,
                "{},{};",
                canonical_f32(point.x),
                canonical_f32(point.y)
            );
        }
    }
}

/// 选区表的规范文本：文档身份与成像身份共用。
///
/// 顺序即文档顺序（画笔合成依赖它）；ID 与启用状态**不进**成像身份，由调用方决定。
#[must_use]
#[allow(clippy::too_many_lines, reason = "三种几何各有自己的规范文本分支")]
pub fn canonical_regions(
    regions: &[LocalRegion],
    include_identity: bool,
    effective_only: bool,
) -> String {
    let mut parts = Vec::with_capacity(regions.len());
    for region in regions {
        if effective_only && !region.is_effective() {
            continue;
        }
        let mut body = String::new();
        if include_identity {
            let _ = write!(
                body,
                "id={};enabled={};",
                region.id,
                u8::from(region.enabled)
            );
        }
        match &region.geometry {
            RegionGeometry::Linear { start, end } => {
                let _ = write!(
                    body,
                    "linear:{},{},{},{}",
                    canonical_f32(start.x),
                    canonical_f32(start.y),
                    canonical_f32(end.x),
                    canonical_f32(end.y)
                );
            }
            RegionGeometry::Radial {
                center,
                radius_x,
                radius_y,
                feather,
            } => {
                let _ = write!(
                    body,
                    "radial:{},{},{},{},{}",
                    canonical_f32(center.x),
                    canonical_f32(center.y),
                    canonical_f32(*radius_x),
                    canonical_f32(*radius_y),
                    canonical_f32(*feather)
                );
            }
            RegionGeometry::Brush { strokes } => {
                body.push_str("brush:");
                canonical_strokes(&mut body, strokes);
            }
            RegionGeometry::Person { object_id, strokes } => {
                let _ = write!(body, "person:{object_id}:");
                canonical_strokes(&mut body, strokes);
            }
            RegionGeometry::Auto {
                auto_kind: kind,
                object_id,
                inverted,
                strokes,
            } => {
                let _ = write!(
                    body,
                    "auto:{}:{object_id}:inv={}:",
                    kind.as_str(),
                    u8::from(*inverted)
                );
                for stroke in strokes {
                    let _ = write!(body, "s{}:", u8::from(stroke.inverted));
                    canonical_strokes(&mut body, std::slice::from_ref(&stroke.stroke));
                }
            }
        }
        body.push_str(":params=");
        for (key, value) in region.params.iter() {
            body.push_str(key);
            body.push('=');
            body.push_str(&crate::plan::canonical_value(value));
            body.push(';');
        }
        parts.push(body);
    }
    parts.join("||")
}

/// 手绘笔画数组的规范文本（供蒙版内容摘要与身份核对使用）。
#[must_use]
pub fn canonical_brush_strokes(strokes: &[BrushStroke]) -> String {
    let mut body = String::new();
    canonical_strokes(&mut body, strokes);
    body
}

fn canonical_strokes(body: &mut String, strokes: &[BrushStroke]) {
    for stroke in strokes {
        let _ = write!(
            body,
            "{}:{}:{}:",
            u8::from(stroke.erase),
            canonical_f32(stroke.radius),
            canonical_f32(stroke.feather)
        );
        for (index, path) in stroke.paths.iter().enumerate() {
            if index > 0 {
                body.push('|');
            }
            for (point_index, point) in path.iter().enumerate() {
                if point_index > 0 {
                    body.push(';');
                }
                let _ = write!(
                    body,
                    "{},{}",
                    canonical_f32(point.x),
                    canonical_f32(point.y)
                );
            }
        }
        body.push('/');
    }
}

fn canonical_f32(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

impl fmt::Display for RegionGeometry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::{
        AutoStroke, BrushStroke, LOCAL_ADJUSTMENT_KEYS, LocalOps, LocalRegion, MAX_LOCAL_POINTS,
        MAX_STROKE_POINTS, RegionGeometry, brush_weight, compose_strokes, linear_weight,
        radial_weight, validate_regions,
    };
    use crate::CoverageRect;
    use crate::document::{DocumentError, GradientEnd};
    use crate::param::{ParamKey, ParamValue, SourceKind};

    const EXTENT: (u32, u32) = (200, 100);

    fn point(x: f32, y: f32) -> GradientEnd {
        GradientEnd { x, y }
    }

    fn stroke(erase: bool, radius: f32, feather: f32, paths: Vec<Vec<GradientEnd>>) -> BrushStroke {
        BrushStroke {
            erase,
            radius,
            feather,
            paths,
        }
    }

    #[test]
    fn linear_weight_projects_and_clamps() {
        let start = point(10.0, 50.0);
        let end = point(110.0, 50.0);
        assert_eq!(linear_weight(start, end, 10.0, 50.0), 0.0);
        assert_eq!(linear_weight(start, end, 60.0, 50.0), 0.5);
        assert_eq!(linear_weight(start, end, 110.0, 50.0), 1.0);
        assert_eq!(linear_weight(start, end, 0.0, 50.0), 0.0);
        assert_eq!(linear_weight(start, end, 200.0, 50.0), 1.0);
    }

    #[test]
    fn radial_feather_hits_center_edge_and_outside() {
        let center = point(100.0, 50.0);
        assert_eq!(radial_weight(center, 40.0, 20.0, 0.5, 100.0, 50.0), 1.0);
        assert_eq!(radial_weight(center, 40.0, 20.0, 0.5, 140.0, 50.0), 0.0);
        assert_eq!(radial_weight(center, 40.0, 20.0, 0.5, 200.0, 50.0), 0.0);
        // 内圈 1−0.5 之内仍为 1
        assert_eq!(radial_weight(center, 40.0, 20.0, 0.5, 120.0, 50.0), 1.0);
        let mid = radial_weight(center, 40.0, 20.0, 0.5, 130.0, 50.0);
        assert!(mid > 0.0 && mid < 1.0);
        // 硬边：边界内 1、外 0
        assert_eq!(radial_weight(center, 40.0, 20.0, 0.0, 139.9, 50.0), 1.0);
        assert_eq!(radial_weight(center, 40.0, 20.0, 0.0, 140.1, 50.0), 0.0);
    }

    #[test]
    fn brush_single_point_is_a_disc_and_feathers_out() {
        let disc = stroke(false, 10.0, 0.0, vec![vec![point(50.0, 50.0)]]);
        assert_eq!(brush_weight(&disc, 50.0, 50.0), 1.0);
        assert_eq!(brush_weight(&disc, 59.0, 50.0), 1.0);
        assert_eq!(brush_weight(&disc, 61.0, 50.0), 0.0);
        let soft = stroke(false, 10.0, 1.0, vec![vec![point(50.0, 50.0)]]);
        let mid = brush_weight(&soft, 55.0, 50.0);
        assert!(mid > 0.0 && mid < 1.0);
    }

    #[test]
    fn brush_accumulates_within_a_stroke_and_erases_in_order() {
        let add = stroke(
            false,
            6.0,
            0.0,
            vec![vec![point(10.0, 10.0), point(90.0, 10.0)]],
        );
        let erase = stroke(
            true,
            4.0,
            0.0,
            vec![vec![point(50.0, 0.0), point(50.0, 20.0)]],
        );
        assert_eq!(compose_strokes(std::slice::from_ref(&add), 50.0, 10.0), 1.0);
        let erased = compose_strokes(&[add, erase], 50.0, 10.0);
        assert_eq!(erased, 0.0);
    }

    #[test]
    fn stroke_paths_are_not_connected_across_breaks() {
        // 两条子路径：若误连，中间 (50, 50) 会被覆盖
        let split = stroke(
            false,
            3.0,
            0.0,
            vec![
                vec![point(10.0, 50.0), point(20.0, 50.0)],
                vec![point(80.0, 50.0), point(90.0, 50.0)],
            ],
        );
        assert_eq!(compose_strokes(&[split], 50.0, 50.0), 0.0);
        assert_eq!(
            compose_strokes(
                &[stroke(
                    false,
                    3.0,
                    0.0,
                    vec![vec![point(10.0, 50.0), point(90.0, 50.0)]]
                )],
                50.0,
                50.0
            ),
            1.0
        );
    }

    #[test]
    fn brush_may_cross_source_but_limits_reject_whole_region() {
        let crossing = LocalRegion {
            id: 1,
            enabled: true,
            geometry: RegionGeometry::Brush {
                strokes: vec![stroke(
                    false,
                    50.0,
                    0.0,
                    vec![vec![point(-20.0, 50.0), point(220.0, 50.0)]],
                )],
            },
            params: crate::ParamSet::new(),
        };
        crossing.validate(EXTENT, SourceKind::Ordinary).unwrap();
        let too_many = LocalRegion {
            id: 2,
            enabled: true,
            geometry: RegionGeometry::Brush {
                strokes: vec![stroke(
                    false,
                    4.0,
                    0.0,
                    vec![vec![point(0.0, 0.0); MAX_STROKE_POINTS + 1]],
                )],
            },
            params: crate::ParamSet::new(),
        };
        assert_eq!(
            too_many.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::LocalBrushLimits)
        );
        let mut points = Vec::new();
        for index in 0..=MAX_LOCAL_POINTS / MAX_STROKE_POINTS {
            #[allow(
                clippy::cast_precision_loss,
                reason = "测试索引远小于 2^24，usize→f32 精确"
            )]
            let x = index as f32;
            points.push(vec![point(x, 0.0); MAX_STROKE_POINTS]);
        }
        let over_total = LocalRegion {
            id: 3,
            enabled: true,
            geometry: RegionGeometry::Brush {
                strokes: points
                    .into_iter()
                    .map(|path| stroke(false, 4.0, 0.0, vec![path]))
                    .collect(),
            },
            params: crate::ParamSet::new(),
        };
        assert_eq!(
            over_total.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::LocalBrushLimits)
        );
    }

    #[test]
    fn region_ids_are_unique_and_non_zero() {
        let mut region = LocalRegion::linear(1, point(0.0, 0.0), point(10.0, 0.0), 1.0);
        validate_regions(std::slice::from_ref(&region), EXTENT, SourceKind::Ordinary).unwrap();
        let mut duplicate = region.clone();
        duplicate.id = 1;
        assert_eq!(
            validate_regions(&[region.clone(), duplicate], EXTENT, SourceKind::Ordinary),
            Err(DocumentError::LocalRegionId)
        );
        region.id = 0;
        assert_eq!(
            region.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::LocalRegionId)
        );
    }

    #[test]
    fn local_params_are_whitelisted() {
        let mut region = LocalRegion::linear(1, point(0.0, 0.0), point(10.0, 0.0), 1.0);
        region
            .params
            .insert(
                &ParamKey::new(crate::Domain::Tone, "highlights"),
                ParamValue::F32(-1.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        region
            .params
            .insert(
                &ParamKey::new(crate::Domain::Tone, "shadows"),
                ParamValue::F32(1.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        region.validate(EXTENT, SourceKind::Ordinary).unwrap();
        assert_eq!(
            LOCAL_ADJUSTMENT_KEYS,
            ["exposure.ev", "tone.highlights", "tone.shadows"]
        );
        region
            .params
            .insert(
                &ParamKey::new(crate::Domain::Color, "saturation"),
                ParamValue::F32(1.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        assert_eq!(
            region.validate(EXTENT, SourceKind::Ordinary),
            Err(DocumentError::LocalParamKey("color.saturation".to_string()))
        );
    }

    #[test]
    fn local_ops_skip_disabled_and_neutral_regions() {
        let neutral = LocalRegion::linear(1, point(0.0, 0.0), point(10.0, 0.0), 0.0);
        assert!(super::LocalOps::compile(std::slice::from_ref(&neutral), EXTENT).is_empty());
        let mut disabled = neutral;
        disabled.enabled = false;
        disabled
            .params
            .insert(
                &ParamKey::new(crate::Domain::Exposure, "ev"),
                ParamValue::F32(2.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        assert!(super::LocalOps::compile(&[disabled], EXTENT).is_empty());
    }

    #[test]
    fn tone_exponent_reuses_the_c05_light_response() {
        // 高光／阴影的响应函数必须与 C05 光调同一份：入口亮度决定指数
        let mut region = LocalRegion::linear(1, point(0.0, 0.0), point(10.0, 0.0), 0.0);
        region
            .params
            .insert(
                &ParamKey::new(crate::Domain::Tone, "highlights"),
                ParamValue::F32(1.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        let ops = super::LocalOps::compile(&[region], EXTENT);
        // y=0.8 响应为 1：指数 = w × 0.50
        let gain = ops.gain_at_pixel(7, 0, [0.8, 0.8, 0.8]);
        let weight = linear_weight(point(0.0, 0.0), point(10.0, 0.0), 7.5, 0.5);
        let expected = (2.0f32).powf(weight * 0.50);
        assert_eq!(gain, expected);
        // y=0.3 高光响应为 0：无效果旁路
        assert_eq!(ops.gain_at_pixel(7, 0, [0.3, 0.3, 0.3]), 1.0);
    }

    #[test]
    fn overlapping_regions_accumulate_weights_in_document_order() {
        // 同点两个选区：总指数是各自 w×指数 之和，一次乘 2^总
        let a = LocalRegion::linear(1, point(0.0, 0.0), point(10.0, 0.0), 1.0);
        let mut b = LocalRegion::linear(2, point(0.0, 0.0), point(10.0, 0.0), 0.5);
        b.enabled = true;
        let ops = super::LocalOps::compile(&[a.clone(), b.clone()], EXTENT);
        let rgb = [0.3, 0.3, 0.3];
        let weight = linear_weight(point(0.0, 0.0), point(10.0, 0.0), 5.5, 0.5);
        let expected = (2.0f32).powf(weight * 1.0 + weight * 0.5);
        assert_eq!(ops.gain_at_pixel(5, 0, rgb), expected);
        // 禁用一个选区后只剩另一个的指数
        let mut disabled = a;
        disabled.enabled = false;
        let ops = super::LocalOps::compile(&[disabled, b], EXTENT);
        let expected = (2.0f32).powf(weight * 0.5);
        assert_eq!(ops.gain_at_pixel(5, 0, rgb), expected);
    }

    #[test]
    fn brush_regions_query_only_their_footprint() {
        // 半径 3 的硬边圆点：圆心增益满额，半径外不受影响
        let disc = LocalRegion {
            id: 1,
            enabled: true,
            geometry: RegionGeometry::Brush {
                strokes: vec![BrushStroke {
                    erase: false,
                    radius: 3.0,
                    feather: 0.0,
                    paths: vec![vec![point(5.0, 5.0)]],
                }],
            },
            params: crate::ParamSet::new(),
        };
        let mut region = disc;
        region
            .params
            .insert(
                &ParamKey::new(crate::Domain::Exposure, "ev"),
                ParamValue::F32(1.0),
                SourceKind::Ordinary,
            )
            .unwrap();
        let ops = super::LocalOps::compile(&[region], (20, 20));
        let rgb = [0.3, 0.3, 0.3];
        assert_eq!(
            ops.gain_at_pixel(4, 4, rgb),
            2.0,
            "圆心 (4.5,4.5) 在半径 3 内"
        );
        assert_eq!(ops.gain_at_pixel(9, 9, rgb), 1.0, "半径外不生效");
        assert_eq!(ops.gain_at_pixel(9, 4, rgb), 1.0);
    }

    #[test]
    fn single_linear_exposure_matches_legacy_gain_bits() {
        let region = LocalRegion::linear(1, point(3.5, 2.0), point(30.0, 18.0), -1.25);
        let ops = super::LocalOps::compile(&[region], EXTENT);
        for (px, py) in [(0u32, 0u32), (7, 5), (29, 17)] {
            #[allow(
                clippy::cast_precision_loss,
                reason = "像素索引远小于 2^24，u32→f32 精确"
            )]
            let x = px as f32 + 0.5;
            #[allow(
                clippy::cast_precision_loss,
                reason = "像素索引远小于 2^24，u32→f32 精确"
            )]
            let y = py as f32 + 0.5;
            let weight = linear_weight(point(3.5, 2.0), point(30.0, 18.0), x, y);
            let legacy = (2.0f32).powf(weight * -1.25);
            assert_eq!(ops.gain_at_pixel(px, py, [0.2, 0.2, 0.2]), legacy);
        }
    }
    #[test]
    fn auto_region_inverts_completed_coverage_and_stroke_side() {
        use crate::auto_mask::{
            AUTO_MAPPING_VERSION, AUTO_MASK_SCHEMA_VERSION, AUTO_RESULT_VERSION, AutoMaskBinding,
            AutoMaskRef, AutoRegionKind, build_coverage,
        };
        let extent = (16, 16);
        let rect = CoverageRect {
            x0: 0,
            y0: 0,
            x1: 16,
            y1: 16,
        };
        let mut reference = AutoMaskRef {
            object_id: "auto-test".to_string(),
            kind: AutoRegionKind::Subject,
            schema: AUTO_MASK_SCHEMA_VERSION,
            source_hex: "aa".to_string(),
            develop_key: "dev".to_string(),
            source_size: extent,
            rect,
            width: 2,
            height: 2,
            content_id: String::new(),
            mapping_version: AUTO_MAPPING_VERSION,
            result_version: AUTO_RESULT_VERSION,
            provider_version: "test".to_string(),
            os_version: "test".to_string(),
        };
        let coverage = build_coverage(&reference, 2, 2, vec![0.25; 4].into()).unwrap();
        reference.content_id = coverage.content_id().to_string();
        let binding = AutoMaskBinding::new(reference, coverage).unwrap();
        let mut region = LocalRegion::linear(1, point(0.0, 0.0), point(1.0, 0.0), 1.0);
        region.geometry = RegionGeometry::Auto {
            auto_kind: AutoRegionKind::Subject,
            object_id: "auto-test".to_string(),
            inverted: false,
            strokes: Vec::new(),
        };
        let ops = LocalOps::compile_with_all(
            std::slice::from_ref(&region),
            extent,
            &[],
            std::slice::from_ref(&binding),
            None,
        )
        .unwrap();
        assert_eq!(ops.exponent_at(8.0, 8.0, [0.2, 0.2, 0.2]), 0.25);
        if let RegionGeometry::Auto { inverted, .. } = &mut region.geometry {
            *inverted = true;
        }
        let ops_inv = LocalOps::compile_with_all(
            std::slice::from_ref(&region),
            extent,
            &[],
            std::slice::from_ref(&binding),
            None,
        )
        .unwrap();
        assert_eq!(ops_inv.exponent_at(8.0, 8.0, [0.2, 0.2, 0.2]), 0.75);
        // 在反选态落一笔「擦除」：作用到补集侧后切回，基础侧覆盖会上升。
        if let RegionGeometry::Auto { strokes, .. } = &mut region.geometry {
            strokes.push(AutoStroke {
                inverted: true,
                stroke: BrushStroke {
                    erase: true,
                    radius: 1.0,
                    feather: 0.0,
                    paths: vec![vec![point(8.0, 8.0)]],
                },
            });
        }
        let ops_stroke = LocalOps::compile_with_all(
            std::slice::from_ref(&region),
            extent,
            &[],
            &[binding],
            None,
        )
        .unwrap();
        let exponent = ops_stroke.exponent_at(8.0, 8.0, [0.2, 0.2, 0.2]);
        assert!(
            exponent < 0.25,
            "反选侧擦除应转到基础侧补回，实测 {exponent}"
        );
    }
}
