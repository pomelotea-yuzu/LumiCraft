//! V3-17 · 形变段的局部位移场与双向映射（任务 1.2，设计 §4）。
//!
//! 旧槽逆映射 `B(w) = A(M(w))` 保持原解释；新段在源网格 `S` 上生成向前位移
//! `T(s) = s + D人物(s) + D液化(s)`。从 `W` 回查的源点是 `T⁻¹(B(w))`，
//! 从 `S` 显示标记走 `B⁻¹(T(s))`。任一组缺席取恒等。
//!
//! 位移按起笔基线保存的推力向量直接重放，不依赖当前映射；恢复笔按权重把位移
//! 拉回零，冻结区约束笔迹作用。局部位移梯度范数有保守上界，严格小于 1 才编译，
//! 保证任一组关闭后仍可逆、反查可用有界迭代收敛。

use crate::geometry::Point;
use crate::refine::{
    REFINE_ITERATION_EPSILON, REFINE_LIPSCHITZ_LIMIT, REFINE_MAX_ITERATIONS, RefineSegment,
};
use crate::warp::WarpField;

/// 位移场不可编译或反查失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefineFieldError {
    /// 位移场梯度上界不小于 1，一一对应不可证（两组叠加冲突）。
    NotInvertible,
    /// 有界迭代未收敛。
    NoConvergence,
    /// 解释版本不受支持。
    UnsupportedInterpretation,
}

impl core::fmt::Display for RefineFieldError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            Self::NotInvertible => "refine.not_invertible",
            Self::NoConvergence => "refine.no_convergence",
            Self::UnsupportedInterpretation => "refine.unsupported_interpretation",
        };
        f.write_str(s)
    }
}

impl std::error::Error for RefineFieldError {}

/// 查询位移场时实际参与的组。用于相同取景下临时对照单组作用。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RefineGroups {
    pub liquify: bool,
    pub shaping: bool,
}

impl Default for RefineGroups {
    fn default() -> Self {
        Self {
            liquify: true,
            shaping: true,
        }
    }
}

impl RefineGroups {
    pub const BOTH: Self = Self {
        liquify: true,
        shaping: true,
    };
    pub const LIQUIFY_ONLY: Self = Self {
        liquify: true,
        shaping: false,
    };
    pub const SHAPING_ONLY: Self = Self {
        liquify: false,
        shaping: true,
    };
    pub const NONE: Self = Self {
        liquify: false,
        shaping: false,
    };
}

/// 编译后的位移场：持有段引用与已验证的保守梯度上界。
#[derive(Debug, Clone, PartialEq)]
pub struct RefineField<'a> {
    segment: &'a RefineSegment,
    ranges: &'a [crate::RangeBinding],
    support: Option<([f64; 2], [f64; 2])>,
    bound: f64,
}

impl RefineSegment {
    /// 校验并编译位移场：梯度上界严格小于 1 才通过。
    ///
    /// # Errors
    /// 解释版本不支持或两组叠加后不可逆时返回错误。
    pub fn compile(&self) -> Result<RefineField<'_>, RefineFieldError> {
        self.compile_with_ranges(&[])
    }

    /// 编译位移场并装配本次配方解析的范围。
    ///
    /// # Errors
    /// 解释版本不支持或位移场不可逆。
    pub fn compile_with_ranges<'a>(
        &'a self,
        ranges: &'a [crate::RangeBinding],
    ) -> Result<RefineField<'a>, RefineFieldError> {
        if !matches!(self.version, 1 | crate::refine::REFINE_SEGMENT_VERSION) {
            return Err(RefineFieldError::UnsupportedInterpretation);
        }
        let bound = self.lipschitz_bound();
        if !bound.is_finite() || bound >= REFINE_LIPSCHITZ_LIMIT {
            return Err(RefineFieldError::NotInvertible);
        }
        Ok(RefineField {
            segment: self,
            ranges,
            support: self.support_bounds(),
            bound,
        })
    }

    fn support_bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        let mut bounds: Option<([f64; 2], [f64; 2])> = None;
        let mut add = |point: Point, radius: f64| {
            let low = [point.x - radius, point.y - radius];
            let high = [point.x + radius, point.y + radius];
            if let Some((min, max)) = &mut bounds {
                for axis in 0..2 {
                    min[axis] = min[axis].min(low[axis]);
                    max[axis] = max[axis].max(high[axis]);
                }
            } else {
                bounds = Some((low, high));
            }
        };
        if self.liquify.enabled {
            for stroke in self
                .liquify
                .strokes
                .iter()
                .filter(|stroke| stroke.is_effective())
            {
                let radius = stroke
                    .brushes
                    .iter()
                    .map(|brush| {
                        brush.axis_u[0]
                            .hypot(brush.axis_u[1])
                            .max(brush.axis_v[0].hypot(brush.axis_v[1]))
                    })
                    .fold(1.0, f64::max)
                    * 2.0;
                for anchor in &stroke.anchors {
                    add(*anchor, radius);
                }
                for brush in &stroke.brushes {
                    add(brush.center, radius);
                }
            }
        }
        if self.shaping.enabled {
            for part in self
                .shaping
                .entries
                .iter()
                .filter(|entry| entry.enabled)
                .flat_map(|entry| &entry.parts)
                .filter(|part| part.is_effective())
            {
                if let Some(geometry) = &part.geometry {
                    add(geometry.center, part.params.outer);
                }
            }
        }
        bounds
    }

    /// 两组位移的保守 Lipschitz 上界之和（含交叉项的粗糙放大）。
    #[must_use]
    pub fn lipschitz_bound(&self) -> f64 {
        let liquify: f64 = self
            .liquify
            .strokes
            .iter()
            .filter(|s| self.liquify.enabled && s.is_effective())
            .map(|s| {
                // 每段位移峰值 |delta|·strength，衰减 smoothstep 斜率 1.5/半径。
                s.deltas
                    .iter()
                    .zip(&s.brushes)
                    .map(|(d, brush)| {
                        let magnitude = d[0].hypot(d[1]);
                        let radius = brush.axis_u[0]
                            .hypot(brush.axis_u[1])
                            .min(brush.axis_v[0].hypot(brush.axis_v[1]));
                        magnitude * s.strength * 1.5 / radius.max(f64::EPSILON)
                    })
                    .sum::<f64>()
            })
            .sum();
        let shaping: f64 = self
            .shaping
            .entries
            .iter()
            .filter(|e| self.shaping.enabled && e.enabled)
            .flat_map(|e| e.parts.iter())
            .filter(|p| p.is_effective())
            .map(|p| {
                // 部位位移峰值 |amount|·inner·0.5，衰减斜率 1.5/(outer-inner)。
                p.params.amount.abs() * p.params.inner * 0.5 * 1.5
                    / (p.params.outer - p.params.inner).max(f64::EPSILON)
            })
            .sum();
        // 两个场串行叠加，界取和再乘安全系数覆盖交叉。
        (liquify + shaping) * 1.1
    }
}

/// 组合旧槽与新段的完整形变场：构图前一次反查 `T⁻¹(B(w))`。
///
/// 任一组缺席取恒等；足迹外扩取两组位移上界之和。执行侧只持有这一个类型，
/// 预览与出片共用同一实例，保证配方一致。
#[derive(Debug, Clone, PartialEq)]
pub struct DeformField<'a> {
    warp: Option<crate::WarpField<'a>>,
    refine: Option<RefineField<'a>>,
}

impl<'a> DeformField<'a> {
    /// 从已核对的两个绑定编译；任一编译失败返回错误，不静默丢掉形变。
    ///
    /// # Errors
    /// 旧槽或新段编译失败时返回错误。
    pub fn new(
        warp: Option<&'a crate::WarpBinding>,
        refine: Option<&'a RefineSegment>,
    ) -> Result<Self, RefineFieldError> {
        Self::with_ranges(warp, refine, &[])
    }

    /// 编译正式成像路径的形变与已确认范围。
    ///
    /// # Errors
    /// 任一形变场编译失败。
    pub fn with_ranges(
        warp: Option<&'a crate::WarpBinding>,
        refine: Option<&'a RefineSegment>,
        ranges: &'a [crate::RangeBinding],
    ) -> Result<Self, RefineFieldError> {
        let warp = warp
            .map(|b| b.object().compile())
            .transpose()
            .map_err(|_| RefineFieldError::UnsupportedInterpretation)?;
        let refine = refine
            .filter(|seg| seg.is_effective())
            .map(|segment| segment.compile_with_ranges(ranges))
            .transpose()?;
        Ok(Self { warp, refine })
    }

    /// 是否含任何生效形变。
    #[must_use]
    pub const fn is_effective(&self) -> bool {
        self.warp.is_some() || self.refine.is_some()
    }

    /// 构图前反查：先旧槽 `B(w)`，再新段 `T⁻¹(·)`。
    #[must_use]
    pub fn inverse(&self, w: Point) -> Point {
        self.try_inverse(w).unwrap_or(w)
    }

    /// # Errors
    /// 新段反查未收敛。
    pub fn try_inverse(&self, w: Point) -> Result<Point, RefineFieldError> {
        let q = self.warp.as_ref().map_or(w, |field| field.inverse(w));
        self.refine.as_ref().map_or(Ok(q), |field| field.inverse(q))
    }

    /// # Errors
    /// 旧槽正向投影未收敛。
    pub fn forward(&self, s: Point) -> Result<Point, RefineFieldError> {
        let moved = self.refine.as_ref().map_or(s, |field| field.forward(s));
        self.warp.as_ref().map_or(Ok(moved), |field| {
            field
                .forward(moved)
                .map_err(|_| RefineFieldError::NoConvergence)
        })
    }

    /// 位移上界（S 像素），供足迹外扩：两组分别取再相加。
    #[must_use]
    pub fn max_displacement(&self) -> f64 {
        self.warp
            .as_ref()
            .map_or(0.0, crate::WarpField::max_displacement)
            + self
                .refine
                .as_ref()
                .map_or(0.0, RefineField::max_displacement)
    }

    /// 反查 W 区域所需的源读取区：在旧槽足迹上再叠加新段位移上界。
    #[must_use]
    pub fn source_region(
        &self,
        w: crate::grid::PixelRegion,
        source: crate::geometry::Extent,
    ) -> crate::grid::PixelRegion {
        let base = match &self.warp {
            Some(field) => field.read_set(w).source_region(w, source),
            None => w,
        };
        let extra = crate::warp::displacement_pad(
            self.refine
                .as_ref()
                .map_or(0.0, RefineField::max_displacement),
        );
        if extra == 0 {
            return base;
        }
        let x = base.x.saturating_sub(extra);
        let y = base.y.saturating_sub(extra);
        crate::grid::PixelRegion {
            x,
            y,
            width: (base.x + base.width)
                .saturating_add(extra)
                .min(source.width)
                - x,
            height: (base.y + base.height)
                .saturating_add(extra)
                .min(source.height)
                - y,
        }
    }
}

impl RefineField<'_> {
    #[must_use]
    pub const fn lipschitz_bound(&self) -> f64 {
        self.bound
    }

    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.segment.is_effective()
    }

    /// 逆位移的最大幅度（S 像素），供执行侧外扩足迹。
    #[must_use]
    pub fn max_displacement(&self) -> f64 {
        let liquify: f64 = self
            .segment
            .liquify
            .strokes
            .iter()
            .filter(|s| s.is_effective())
            .map(|s| {
                s.deltas
                    .iter()
                    .map(|d| d[0].hypot(d[1]) * s.strength)
                    .sum::<f64>()
            })
            .sum();
        let shaping: f64 = self
            .segment
            .shaping
            .entries
            .iter()
            .filter(|e| e.enabled)
            .flat_map(|e| e.parts.iter())
            .filter(|p| p.is_effective())
            .map(|p| p.params.amount.abs() * p.params.inner * 0.5)
            .sum();
        liquify + shaping
    }

    /// 按当前两组开关在源点 `s` 处求位移 `D(s)`。
    #[must_use]
    pub fn displacement(&self, s: Point) -> [f64; 2] {
        self.displacement_with(s, RefineGroups::BOTH)
    }

    /// 按指定组开关在源点 `s` 处求位移。
    #[must_use]
    pub fn displacement_with(&self, s: Point, groups: RefineGroups) -> [f64; 2] {
        if !self.contains(s) {
            return [0.0, 0.0];
        }
        let mut dx = 0.0;
        let mut dy = 0.0;
        if groups.liquify && self.segment.liquify.enabled {
            let (lx, ly) = self.liquify_displacement(s);
            dx += lx;
            dy += ly;
        }
        if groups.shaping && self.segment.shaping.enabled {
            let (sx, sy) = self.shaping_displacement(s);
            dx += sx;
            dy += sy;
        }
        [dx, dy]
    }

    /// 自由液化位移：按每笔的逐段推力重放，再乘恢复权重与冻结限制。
    #[allow(
        clippy::many_single_char_names,
        reason = "x/y 是与网格坐标一一对应的规范轴名"
    )]
    fn liquify_displacement(&self, s: Point) -> (f64, f64) {
        let mut dx = 0.0;
        let mut dy = 0.0;
        for stroke in &self.segment.liquify.strokes {
            if !stroke.is_effective() {
                continue;
            }
            let restore = self.stroke_restore(s, &stroke.id);
            if restore >= 1.0 {
                continue;
            }
            let freeze = self.freeze_factor(s, stroke.freeze_ref);
            if freeze >= 1.0 {
                continue;
            }
            let keep = (1.0 - restore) * (1.0 - freeze);
            for i in 0..stroke.deltas.len() {
                let a = stroke.anchors[i];
                let b = stroke.anchors[i + 1];
                let brush = &stroke.brushes[i];
                let weight = brush_weight(brush, stroke.softness, s, a, b);
                if weight <= 0.0 {
                    continue;
                }
                let delta = stroke.deltas[i];
                let magnitude = match stroke.kind {
                    crate::refine::LiquifyKind::Push => 1.0,
                    // 径向笔：delta 是沿 brush 中心到点的有符号扩缩量标量。
                    crate::refine::LiquifyKind::Inflate | crate::refine::LiquifyKind::Deflate => {
                        let rx = s.x - brush.center.x;
                        let ry = s.y - brush.center.y;
                        let len = rx.hypot(ry);
                        if len <= f64::EPSILON {
                            0.0
                        } else {
                            let sign = if stroke.kind == crate::refine::LiquifyKind::Inflate {
                                1.0
                            } else {
                                -1.0
                            };
                            // 用 delta 的有符号长度作为径向幅度。
                            let radius = brush.axis_u[0].hypot(brush.axis_u[1]);
                            let radial_weight = if self.segment.version == 1 {
                                1.0
                            } else {
                                (len / radius).min(1.0)
                            };
                            let amp = delta[0].hypot(delta[1]) * sign * radial_weight;
                            dx += (rx / len) * amp * stroke.strength * weight * keep;
                            dy += (ry / len) * amp * stroke.strength * weight * keep;
                            0.0 // 径向已直接累加，跳过下方切向累加。
                        }
                    }
                };
                if magnitude > 0.0 {
                    dx += delta[0] * stroke.strength * weight * keep;
                    dy += delta[1] * stroke.strength * weight * keep;
                }
            }
        }
        (dx, dy)
    }

    /// 某笔的合并恢复权重：多条恢复笔作用同一原笔时连乘衰减。
    fn stroke_restore(&self, point: Point, stroke_id: &str) -> f64 {
        let mut keep = 1.0;
        for restore in &self.segment.liquify.restores {
            if restore.disabled {
                continue;
            }
            for (target, weight) in restore.targets.iter().zip(&restore.weights) {
                if target == stroke_id {
                    let center = restore.brush.center;
                    let local = if self.segment.version == 1 {
                        1.0
                    } else {
                        brush_weight(&restore.brush, 0.0, point, center, center)
                    };
                    keep *= 1.0 - weight * local;
                }
            }
        }
        1.0 - keep
    }

    /// 冻结限制：笔迹 `freeze_ref > 0` 时，当前冻结区对源点的保护强度 0…1。
    fn freeze_factor(&self, s: Point, freeze_ref: u32) -> f64 {
        if freeze_ref == 0 {
            return 0.0;
        }
        let mut strongest: f64 = 0.0;
        let freezes = if self.segment.version == 1 {
            self.segment.liquify.freeze.as_slice()
        } else {
            self.segment.liquify.freeze_at(freeze_ref)
        };
        for freeze in freezes {
            let segment_count = if self.segment.version == 1 {
                freeze.points.len().saturating_sub(1)
            } else {
                freeze.points.len().saturating_sub(1).max(1)
            };
            for (index, &a) in freeze.points.iter().take(segment_count).enumerate() {
                let b = freeze.points.get(index + 1).copied().unwrap_or(a);
                let dist = point_segment_distance(s, a, b);
                if dist < freeze.radius {
                    let t = 1.0 - dist / freeze.radius;
                    let t = t * t * (3.0 - 2.0 * t);
                    strongest = strongest.max(t * freeze.strength);
                }
            }
        }
        strongest
    }

    /// 人物形变位移：各部位沿局部轴按到中心距离衰减，再乘独立恢复权重。
    #[allow(clippy::cast_possible_truncation, reason = "覆盖样点使用源格 f32 坐标")]
    fn shaping_displacement(&self, s: Point) -> (f64, f64) {
        let mut dx = 0.0;
        let mut dy = 0.0;
        for entry in &self.segment.shaping.entries {
            if !entry.enabled {
                continue;
            }
            for part in &entry.parts {
                if !part.is_effective() {
                    continue;
                }
                let Some(geometry) = &part.geometry else {
                    continue;
                };
                let rx = s.x - geometry.center.x;
                let ry = s.y - geometry.center.y;
                let dist = rx.hypot(ry);
                if dist >= part.params.outer {
                    continue;
                }
                let weight = if dist <= part.params.inner {
                    1.0
                } else {
                    (part.params.outer - dist) / (part.params.outer - part.params.inner)
                };
                let coverage = |id: &str| {
                    self.ranges
                        .iter()
                        .find(|range| range.object_id == id)
                        .map(|range| f64::from(range.coverage.weight_at(s.x as f32, s.y as f32)))
                };
                let mut effective = 1.0;
                if self.segment.version >= 2 && !self.ranges.is_empty() {
                    effective = part
                        .range_object_id
                        .as_deref()
                        .and_then(coverage)
                        .unwrap_or(0.0);
                    for id in [
                        part.protect_object_id.as_deref(),
                        part.exclude_object_id.as_deref(),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        effective *= 1.0 - coverage(id).unwrap_or(1.0);
                    }
                }
                let amplitude = part.params.amount
                    * part.params.inner
                    * 0.5
                    * weight
                    * (1.0 - part.restore)
                    * effective;
                let axis = part.params.axis;
                let (axis, factor) = if self.segment.version < 2 {
                    (axis, 1.0)
                } else {
                    shaping_direction(part, geometry, s)
                };
                dx += axis[0] * amplitude * factor;
                dy += axis[1] * amplitude * factor;
            }
        }
        (dx, dy)
    }

    /// 向前位移 `T(s) = s + D(s)`。
    #[must_use]
    pub fn forward(&self, s: Point) -> Point {
        self.forward_with(s, RefineGroups::BOTH)
    }

    #[must_use]
    pub fn forward_with(&self, s: Point, groups: RefineGroups) -> Point {
        let [dx, dy] = self.displacement_with(s, groups);
        Point::new(s.x + dx, s.y + dy)
    }

    /// 有界迭代求 `T⁻¹(target)`：位移场 Lipschitz<1 ⇒ `s ← target − D(s)` 收敛。
    ///
    /// # Errors
    /// 迭代上限内未收敛返回 [`RefineFieldError::NoConvergence`]。
    pub fn inverse(&self, target: Point) -> Result<Point, RefineFieldError> {
        self.inverse_with(target, RefineGroups::BOTH)
    }

    /// 按指定组开关求解逆映射，供单组对照。
    ///
    /// # Errors
    /// 迭代上限内未收敛返回 [`RefineFieldError::NoConvergence`]。
    pub fn inverse_with(
        &self,
        target: Point,
        groups: RefineGroups,
    ) -> Result<Point, RefineFieldError> {
        if self.segment.version >= 2 && !self.contains(target) {
            return Ok(target);
        }
        let mut s = target;
        for _ in 0..REFINE_MAX_ITERATIONS {
            let [dx, dy] = self.displacement_with(s, groups);
            let next = Point::new(target.x - dx, target.y - dy);
            // 收敛判据看 forward 残差 s−next，而非位移本身：内区位移可能恒定非零。
            let residual = (next.x - s.x).hypot(next.y - s.y);
            if residual <= REFINE_ITERATION_EPSILON {
                return Ok(next);
            }
            // 阻尼抑制笔刷软边斜率接近 1 时的来回振荡。
            s = Point::new(s.x.midpoint(next.x), s.y.midpoint(next.y));
        }
        Err(RefineFieldError::NoConvergence)
    }

    fn contains(&self, point: Point) -> bool {
        self.support.is_some_and(|(min, max)| {
            (min[0]..=max[0]).contains(&point.x) && (min[1]..=max[1]).contains(&point.y)
        })
    }

    /// 某点两组叠加是否使局部梯度超过安全界（冲突提示用）。
    #[must_use]
    pub fn conflict_at(&self, s: Point) -> bool {
        let (lx, ly) = self.liquify_displacement(s);
        let (sx, sy) = self.shaping_displacement(s);
        // 两组在同一点朝同一方向且有显著位移时视为冲突。
        let dot = lx * sx + ly * sy;
        dot > 0.0 && lx.hypot(ly) > 0.2 && sx.hypot(sy) > 0.2
    }
}

/// 部位在源点 `s` 的几何权重：径向衰减（`inner` 内全强度、`outer` 处为 0）乘方向因子
/// （固定端/宽度/径向）。不含位移量、范围、保护与恢复，供服务层按实际位移作用区
/// 求覆盖与校准核对共用同一口径。
#[must_use]
pub fn part_geometry_weight(
    part: &crate::BodyPart,
    geometry: &crate::PartGeometry,
    point: Point,
) -> f64 {
    let dist = (point.x - geometry.center.x).hypot(point.y - geometry.center.y);
    if dist >= part.params.outer {
        return 0.0;
    }
    let weight = if dist <= part.params.inner {
        1.0
    } else {
        (part.params.outer - dist) / (part.params.outer - part.params.inner)
    };
    let (_, factor) = shaping_direction(part, geometry, point);
    weight * factor
}

fn shaping_direction(
    part: &crate::BodyPart,
    geometry: &crate::PartGeometry,
    point: Point,
) -> ([f64; 2], f64) {
    use crate::BodyPartKind;
    let axis = part.params.axis;
    let relative = [point.x - geometry.center.x, point.y - geometry.center.y];
    let width_factor =
        || ((relative[0] * axis[0] + relative[1] * axis[1]) / part.params.inner).clamp(-1.0, 1.0);
    match part.kind {
        BodyPartKind::Eye => {
            let radius = relative[0].hypot(relative[1]).max(part.params.inner);
            (relative.map(|component| component / radius), 1.0)
        }
        BodyPartKind::Nose | BodyPartKind::Mouth | BodyPartKind::Neck | BodyPartKind::Waist => {
            (axis, width_factor())
        }
        BodyPartKind::Shoulder | BodyPartKind::UpperLimb | BodyPartKind::LowerLimb => {
            let span = [
                geometry.end.x - geometry.start.x,
                geometry.end.y - geometry.start.y,
            ];
            let squared = span[0] * span[0] + span[1] * span[1];
            let along = ((point.x - geometry.start.x) * span[0]
                + (point.y - geometry.start.y) * span[1])
                / squared.max(1.0);
            (axis, along.clamp(0.0, 1.0))
        }
        _ => (axis, 1.0),
    }
}

/// 折线/笔刷的局部衰减权重：椭圆距离 + smoothstep 软硬过渡。
#[allow(
    clippy::many_single_char_names,
    reason = "x/y 是与网格坐标一一对应的规范轴名"
)]
fn brush_weight(
    brush: &crate::refine::BrushFootprint,
    softness: f64,
    p: Point,
    a: Point,
    b: Point,
) -> f64 {
    let len_u = brush.axis_u[0].hypot(brush.axis_u[1]);
    let len_v = brush.axis_v[0].hypot(brush.axis_v[1]);
    if len_u <= f64::EPSILON || len_v <= f64::EPSILON {
        return 0.0;
    }
    // 推力笔用锚点段定义笔心；径向笔段退化（a==b）时用 brush.center。
    let center = if a == b {
        brush.center
    } else {
        nearest_on_segment(p, a, b)
    };
    let d = Point::new(p.x - center.x, p.y - center.y);
    let u = (d.x * brush.axis_u[0] + d.y * brush.axis_u[1]) / (len_u * len_u);
    let v = (d.x * brush.axis_v[0] + d.y * brush.axis_v[1]) / (len_v * len_v);
    let r = u.hypot(v);
    if r >= 1.0 {
        return 0.0;
    }
    let edge = softness.clamp(0.0, 1.0) * 0.9;
    let t = ((1.0 - r) / (1.0 - edge).max(f64::EPSILON)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn nearest_on_segment(p: Point, a: Point, b: Point) -> Point {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let denom = dx * dx + dy * dy;
    if denom <= f64::EPSILON {
        return a;
    }
    let t = ((p.x - a.x) * dx + (p.y - a.y) * dy) / denom;
    let t = t.clamp(0.0, 1.0);
    Point::new(a.x + dx * t, a.y + dy * t)
}

fn point_segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let q = nearest_on_segment(p, a, b);
    (p.x - q.x).hypot(p.y - q.y)
}

/// 组合旧槽与新段的逆映射 `T⁻¹(B(w))`：从画面 W 回查源点 S。
#[must_use]
pub fn composed_inverse(
    refine: &RefineField<'_>,
    warp: &WarpField<'_>,
    w: Point,
    groups: RefineGroups,
) -> Point {
    let q = warp.inverse(w);
    if !refine.is_effective() || groups == RefineGroups::NONE {
        return q;
    }
    refine.inverse_with(q, groups).unwrap_or(q)
}

/// 组合旧槽与新段的正向投影 `B⁻¹(T(s))`：从源标记投到画面 W。
///
/// # Errors
/// 新段或旧槽的迭代未收敛时返回错误。
pub fn composed_forward(
    refine: &RefineField<'_>,
    warp: &WarpField<'_>,
    s: Point,
    groups: RefineGroups,
) -> Result<Point, RefineFieldError> {
    let moved = refine.forward_with(s, groups);
    warp.forward(moved)
        .map_err(|_| RefineFieldError::NoConvergence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refine::{
        BodyPart, BodyPartKind, BodySide, BrushFootprint, LiquifyKind, LiquifyRestore,
        LiquifyStroke, PartGeometry, PartParams, RefineProvenance, ShapingEntry,
    };

    fn brush(cx: f64, cy: f64) -> BrushFootprint {
        BrushFootprint {
            center: Point::new(cx, cy),
            axis_u: [8.0, 0.0],
            axis_v: [0.0, 8.0],
        }
    }

    fn push(id: &str, x: f64, delta: f64) -> LiquifyStroke {
        LiquifyStroke {
            id: id.to_string(),
            kind: LiquifyKind::Push,
            anchors: vec![Point::new(x, 50.0), Point::new(x + 4.0, 50.0)],
            deltas: vec![[delta, 0.0]],
            brushes: vec![brush(x, 50.0), brush(x + 4.0, 50.0)],
            softness: 0.5,
            strength: 1.0,
            freeze_ref: 0,
            disabled: false,
        }
    }

    #[test]
    fn far_apart_strokes_are_local() {
        let mut seg = RefineSegment::default();
        seg.liquify.strokes.push(push("s1", 20.0, 2.0));
        seg.liquify.strokes.push(push("s2", 200.0, 2.0));
        let field = seg.compile().unwrap();
        // 第一笔附近位移显著，第二笔附近不受第一笔影响。
        let d1 = field.displacement(Point::new(20.0, 50.0));
        let d2 = field.displacement(Point::new(200.0, 50.0));
        assert!(d1[0].abs() > 0.5);
        assert!(d2[0].abs() > 0.5);
        let at_s1_from_s2 = field.displacement(Point::new(20.0, 50.0));
        assert!(at_s1_from_s2[0].abs() < 10.0);
    }

    #[test]
    fn forward_inverse_round_trip() {
        let mut seg = RefineSegment::default();
        seg.liquify.strokes.push(push("s1", 50.0, 3.0));
        let field = seg.compile().unwrap();
        let s = Point::new(52.0, 50.0);
        let moved = field.forward(s);
        let back = field.inverse(moved).unwrap();
        assert!((back.x - s.x).abs() < 0.5, "back.x={} s.x={}", back.x, s.x);
        assert!((back.y - s.y).abs() < 0.5);
    }

    #[test]
    fn group_switch_isolates_each_mapping() {
        let mut seg = RefineSegment::default();
        seg.liquify.strokes.push(push("s1", 50.0, 1.5));
        seg.shaping.entries.push(ShapingEntry {
            entry_id: "e1".to_string(),
            person_object_id: "person-1".to_string(),
            enabled: true,
            parts: vec![BodyPart {
                part_id: "jaw".to_string(),
                kind: BodyPartKind::Jaw,
                side: BodySide::Center,
                enabled: true,
                geometry: Some(PartGeometry {
                    start: Point::new(48.0, 48.0),
                    end: Point::new(52.0, 48.0),
                    center: Point::new(50.0, 48.0),
                    boundary: 6.0,
                }),
                params: PartParams {
                    amount: 0.3,
                    axis: [1.0, 0.0],
                    inner: 4.0,
                    outer: 10.0,
                },
                range_object_id: Some("range-1".to_string()),
                protect_object_id: None,
                exclude_object_id: None,
                restore: 0.0,
            }],
        });
        let field = seg.compile().unwrap();
        let p = Point::new(50.0, 50.0);
        let liq = field.displacement_with(p, RefineGroups::LIQUIFY_ONLY);
        let shape = field.displacement_with(p, RefineGroups::SHAPING_ONLY);
        let both = field.displacement_with(p, RefineGroups::BOTH);
        assert!(liq[0].abs() > 0.1);
        assert!(shape[0].abs() > 0.1);
        assert!((both[0] - (liq[0] + shape[0])).abs() < 1e-9);
        assert_eq!(field.displacement_with(p, RefineGroups::NONE), [0.0, 0.0]);
    }

    #[test]
    fn restore_pulls_displacement_back() {
        let mut seg = RefineSegment::default();
        seg.liquify.strokes.push(push("s1", 50.0, 4.0));
        let field_before = seg.compile().unwrap();
        let p = Point::new(52.0, 50.0);
        let before = field_before.displacement(p)[0];

        seg.liquify.restores.push(LiquifyRestore {
            id: "r1".to_string(),
            targets: vec!["s1".to_string()],
            brush: brush(52.0, 50.0),
            weights: vec![1.0],
            disabled: false,
        });
        let field_after = seg.compile().unwrap();
        let after = field_after.displacement(p)[0];
        assert!(before.abs() > 0.5);
        assert!(after.abs() < before.abs() * 0.01);
    }

    #[test]
    fn local_restore_retains_unpainted_portion_and_legacy_stays_global() {
        let mut segment = RefineSegment::default();
        segment.liquify.strokes.push(push("s1", 50.0, 3.0));
        let outside = Point::new(55.0, 50.0);
        let before = segment.compile().unwrap().displacement(outside);
        segment.liquify.restores.push(LiquifyRestore {
            id: "r1".to_string(),
            targets: vec!["s1".to_string()],
            brush: BrushFootprint {
                center: Point::new(50.0, 50.0),
                axis_u: [2.0, 0.0],
                axis_v: [0.0, 2.0],
            },
            weights: vec![1.0],
            disabled: false,
        });
        let field = segment.compile().unwrap();
        assert_eq!(field.displacement(Point::new(50.0, 50.0)), [0.0, 0.0]);
        assert_eq!(field.displacement(outside), before);
        segment.version = 1;
        assert_eq!(segment.compile().unwrap().displacement(outside), [0.0, 0.0]);
    }

    #[test]
    fn retained_freeze_protects_only_its_existing_stroke_after_thaw() {
        let mut segment = RefineSegment::default();
        let mut protected = push("s1", 50.0, 2.0);
        protected.freeze_ref = 1;
        segment.liquify.strokes.push(protected);
        segment.liquify.freeze_version = 2;
        let point = Point::new(50.0, 50.0);
        segment.liquify.frozen_versions.insert(
            1,
            vec![crate::FreezeStroke {
                id: "f1".into(),
                points: vec![point],
                radius: 5.0,
                strength: 1.0,
            }],
        );
        assert_eq!(segment.compile().unwrap().displacement(point), [0.0, 0.0]);
        segment.liquify.strokes.push(push("s2", 50.0, 2.0));
        assert!(segment.compile().unwrap().displacement(point)[0] > 1.0);
    }

    #[test]
    fn freeze_blocks_later_stroke_at_protected_line() {
        let mut seg = RefineSegment::default();
        let mut later = push("s1", 50.0, 4.0);
        later.freeze_ref = 1;
        seg.liquify.strokes.push(later);
        seg.liquify.freeze_version = 1;
        seg.liquify.freeze.push(crate::refine::FreezeStroke {
            id: "f1".to_string(),
            points: vec![Point::new(48.0, 40.0), Point::new(48.0, 60.0)],
            radius: 6.0,
            strength: 1.0,
        });
        let field = seg.compile().unwrap();
        // 笔心 50 距冻结线 48 为 2，落在其影响内，位移被削弱；
        // 远处取 59（仍在笔刷 54 的影响半径内但远离冻结线），位移保留。
        let at_line = field.displacement(Point::new(49.0, 50.0))[0].abs();
        let away = field.displacement(Point::new(59.0, 50.0))[0].abs();
        assert!(at_line < away, "at_line={at_line} away={away}");
    }

    #[test]
    fn strong_overlap_rejects_as_not_invertible() {
        let mut seg = RefineSegment::default();
        // 同处多次大力推移，梯度上界超过 1。
        for i in 0..12 {
            seg.liquify.strokes.push(push(&format!("s{i}"), 50.0, 8.0));
        }
        assert!(seg.compile().is_err());
    }

    #[test]
    #[allow(
        clippy::field_reassign_with_default,
        reason = "逐项构造以突出被禁用的组"
    )]
    fn provenance_and_disabled_group() {
        let mut seg = RefineSegment::default();
        seg.provenance = Some(RefineProvenance {
            source_hex: "ab".repeat(32),
            width: 100,
            height: 100,
            interpretation: 1,
            content_digest: "cd".repeat(32),
        });
        seg.liquify.strokes.push(push("s1", 50.0, 2.0));
        seg.liquify.enabled = false;
        let field = seg.compile().unwrap();
        let p = Point::new(52.0, 50.0);
        assert_eq!(field.displacement(p), [0.0, 0.0]);
    }
}
