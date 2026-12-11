//! C16 · 人像几何与液化的目标无关形变内核（T02 合成格 + T05/T06 算法）。
//!
//! 本模块只定义规范对象与确定性查询，**不读像素、不接存档、不接服务、不接 UI**：
//! - 规范对象存方向已校正未裁剪源网格 `S` 上的锚点、局部横轴、五个双向控制值与
//!   构图前形变网格 `W` 上的有界手动笔迹；不存平台对象、候选或整图位移图。
//! - 逆映射语义固定为「先手动、后自动」：`q = A(M(w))`，仅在 `q` 处取样一次源值。
//!   正向投影用有界迭代，供既有源坐标工具把指针从 `W` 回投 `S`。
//! - 构造时给出位移场的全域 Lipschitz 上界与容量校验；不满足则拒绝当前对象，
//!   不静默改旧值。真正的算子接线、足迹闭合与身份绑定由后续任务完成。

use crate::geometry::{Extent, Point};
use crate::grid::PixelRegion;
use crate::warp_metrics;
use serde::{Deserialize, Serialize};

/// 形变算子语义版本；语义变化递增。
pub const WARP_OPERATOR_VERSION: u32 = 1;
/// 独立双向控制数量：眼大小、鼻宽、嘴宽、下颌宽、腰身宽。
pub const WARP_FEATURE_COUNT: usize = 5;
/// 硬约束：锚点数上限。五官各一个可信锚点，眼睛按左右各一个（同一个控制值驱动），
/// 腰身一个：合计 6。控制值仍按 `WARP_FEATURE_COUNT` 个部位索引，两个眼锚共享眼大小值。
pub const WARP_MAX_ANCHORS: usize = WARP_FEATURE_COUNT + 1;
/// 硬约束：手动笔迹条数上限。
pub const WARP_MAX_STROKES: usize = 32;
/// 硬约束：单笔路径最大点数。
pub const WARP_MAX_STROKE_POINTS: usize = 512;
/// 硬约束：所有笔迹合计点数上限。
pub const WARP_MAX_TOTAL_POINTS: usize = 8192;
/// 逆位移场的全域 Lipschitz 上界须严格小于 1 才保证一一对应。
pub const WARP_LIPSCHITZ_LIMIT: f64 = 0.98;
/// 正向投影迭代上限。
pub const WARP_MAX_ITERATIONS: u32 = 64;
/// 正向投影收敛半径（源像素）；与 C16-02 的半像素误差预算相称。
pub const WARP_ITERATION_EPSILON: f64 = 0.125;

/// 五个部位控制的下标与顺序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WarpFeature {
    EyeSize = 0,
    NoseWidth = 1,
    MouthWidth = 2,
    JawWidth = 3,
    WaistWidth = 4,
}

impl WarpFeature {
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// 形变对象不合法或超容量。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarpError {
    /// 控制值、半径、坐标或轴含非有限值／越界。
    InvalidValue,
    /// 锚点／笔迹／点数超过硬约束。
    Capacity,
    /// 累积位移场的 Lipschitz 上界不小于 1，一一对应不可证。
    NotInvertible,
    /// 正向投影在迭代上限内未收敛。
    NoConvergence,
    /// 解释版本不受支持。
    UnsupportedInterpretation,
    /// 绑定与实际源／显影／上游人物对象不符。
    RefMismatch,
}

impl core::fmt::Display for WarpError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let s = match self {
            Self::InvalidValue => "warp.invalid_value",
            Self::Capacity => "warp.capacity",
            Self::NotInvertible => "warp.not_invertible",
            Self::NoConvergence => "warp.no_convergence",
            Self::UnsupportedInterpretation => "warp.unsupported_interpretation",
            Self::RefMismatch => "warp.ref_mismatch",
        };
        f.write_str(s)
    }
}

impl std::error::Error for WarpError {}

/// 一个可信部位的规范锚点（坐标在 `S`，左上原点、连续像素中心 `i+0.5`）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpAnchor {
    pub feature: WarpFeature,
    /// 部位中心（`S` 坐标）。
    pub center: Point,
    /// 局部横轴（单位向量）。
    pub axis: [f64; 2],
    /// 全强度位移区半径（`S` 像素）。
    pub inner: f64,
    /// 影响边界半径（`S` 像素，须大于 `inner`）；之外恒等。
    pub outer: f64,
    /// 该锚点对其部位控制值的分摊权重，(0,1]。缺省 1 表示独占控制值。
    /// 左右眼各一个锚点共享眼大小控制值时各取 0.5，使总位移／Lipschitz 上界
    /// 与单锚点等价；旧对象反序列化为 1，语义不变。
    #[serde(default = "full_weight")]
    pub weight: f64,
}

/// [`WarpAnchor::weight`] 的缺省值：旧对象与单锚点部位保持独占控制值。
#[must_use]
pub const fn full_weight() -> f64 {
    1.0
}

impl WarpAnchor {
    /// 形状校验：有限、半径正且有序、轴为单位向量、权重在 (0,1]。
    ///
    /// # Errors
    /// 见 [`WarpError`]。
    pub fn validate(&self) -> Result<(), WarpError> {
        let finite = self.center.x.is_finite()
            && self.center.y.is_finite()
            && self.axis[0].is_finite()
            && self.axis[1].is_finite()
            && self.inner.is_finite()
            && self.outer.is_finite()
            && self.weight.is_finite();
        if !finite
            || self.inner <= 0.0
            || self.outer <= self.inner
            || self.weight <= 0.0
            || self.weight > 1.0
        {
            return Err(WarpError::InvalidValue);
        }
        let norm = self.axis[0] * self.axis[0] + self.axis[1] * self.axis[1];
        if (norm - 1.0).abs() > 1e-3 {
            return Err(WarpError::InvalidValue);
        }
        Ok(())
    }
}

/// 一条手动推移笔迹。路径点在构图前网格 `W`，按确认次序有序叠加。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiquifyStroke {
    /// 影响半径（`W` 像素，>0）。
    pub radius: f64,
    /// 强度（0…1）；0 为无效笔。
    pub strength: f64,
    /// 定距重采样后的路径点（至少一点）。
    pub points: Vec<Point>,
}

impl LiquifyStroke {
    /// 每个非零线段的位移由距线段的 1-Lipschitz 距离控制。
    /// smoothstep 的最大斜率是 1.5，半径在函数值和求导中相消。
    #[must_use]
    #[allow(clippy::cast_precision_loss, reason = "笔迹点数有硬上限")]
    pub fn lipschitz_bound(&self) -> f64 {
        let segments = self.points.windows(2).filter(|p| p[0] != p[1]).count();
        1.5 * self.strength * segments as f64
    }

    /// 形状校验：有限、半径与强度合法、点数在界内。
    ///
    /// # Errors
    /// 见 [`WarpError`]。
    pub fn validate(&self) -> Result<(), WarpError> {
        if !self.radius.is_finite()
            || self.radius <= 0.0
            || !self.strength.is_finite()
            || !(0.0..=1.0).contains(&self.strength)
            || self.points.is_empty()
            || self.points.len() > WARP_MAX_STROKE_POINTS
        {
            return Err(WarpError::InvalidValue);
        }
        if self
            .points
            .iter()
            .any(|p| !p.x.is_finite() || !p.y.is_finite())
        {
            return Err(WarpError::InvalidValue);
        }
        Ok(())
    }
}

/// 规范形变对象：随确切方案保存，重开只读，不重新推理。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpObject {
    /// 解释版本，与当前分析／平台供应者版本分离。
    pub interpretation: u32,
    /// 已确认可信锚点（部位不可靠时不含该项）。
    pub anchors: Vec<WarpAnchor>,
    /// 五个双向控制值，范围 -100…100，0 中性。与 `anchors` 按下标对应，缺锚点处必须为 0。
    pub controls: [f64; WARP_FEATURE_COUNT],
    /// 手动笔迹，按确认次序。
    pub strokes: Vec<LiquifyStroke>,
}

impl Default for WarpObject {
    fn default() -> Self {
        Self::neutral()
    }
}

impl WarpObject {
    /// 全中性对象：无锚点、无笔迹、控制值全 0。
    #[must_use]
    pub fn neutral() -> Self {
        Self {
            interpretation: WARP_OPERATOR_VERSION,
            anchors: Vec::new(),
            controls: [0.0; WARP_FEATURE_COUNT],
            strokes: Vec::new(),
        }
    }

    /// 是否存在任何生效形变。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.controls.iter().any(|v| *v != 0.0) || !self.strokes.is_empty()
    }

    /// 规范串（供成像身份使用；本任务只产出，不接线）。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "warp".to_string(),
            format!("interpretation={}", self.interpretation),
            format!("operator={WARP_OPERATOR_VERSION}"),
        ];
        for anchor in &self.anchors {
            // weight==1 的旧对象沿用原规范串，保持既有存档 content_id 不变；
            // 只有分摊权重（双眼各 0.5）才追加字段，进新成像身份。
            let weight_part = if (anchor.weight - 1.0).abs() < 1e-9 {
                String::new()
            } else {
                format!(":{:.6}", anchor.weight)
            };
            parts.push(format!(
                "anchor={}:{:.6},{:.6}:{:.6},{:.6}:{:.6}:{:.6}{}",
                anchor.feature.index(),
                anchor.center.x,
                anchor.center.y,
                anchor.axis[0],
                anchor.axis[1],
                anchor.inner,
                anchor.outer,
                weight_part
            ));
        }
        for (index, value) in self.controls.iter().enumerate() {
            parts.push(format!("control={index}:{value}"));
        }
        for stroke in &self.strokes {
            parts.push(format!(
                "stroke={:.6}:{:.6}:{}",
                stroke.radius,
                stroke.strength,
                stroke.points.len()
            ));
            for point in &stroke.points {
                parts.push(format!("p:{:.6},{:.6}", point.x, point.y));
            }
        }
        parts
    }

    /// 校验对象并编译为可查询场。容量、有限性、一一对应上界一次性检查。
    ///
    /// # Errors
    /// 见 [`WarpError`]。
    pub fn compile(&self) -> Result<WarpField<'_>, WarpError> {
        if self.interpretation != WARP_OPERATOR_VERSION {
            return Err(WarpError::UnsupportedInterpretation);
        }
        if self.anchors.len() > WARP_MAX_ANCHORS || self.strokes.len() > WARP_MAX_STROKES {
            return Err(WarpError::Capacity);
        }
        let total_points: usize = self.strokes.iter().map(|s| s.points.len()).sum();
        if total_points > WARP_MAX_TOTAL_POINTS {
            return Err(WarpError::Capacity);
        }
        // 眼睛按左右各一个锚点、由同一个眼大小控制值驱动；其余部位至多一个。
        let mut seen = [0u8; WARP_FEATURE_COUNT];
        for anchor in &self.anchors {
            anchor.validate()?;
            let index = anchor.feature.index();
            let limit = if anchor.feature == WarpFeature::EyeSize {
                2
            } else {
                1
            };
            seen[index] = seen[index].saturating_add(1);
            if seen[index] > limit {
                return Err(WarpError::InvalidValue);
            }
            if self.controls[index].abs() > 100.0 || !self.controls[index].is_finite() {
                return Err(WarpError::InvalidValue);
            }
        }
        for (index, value) in self.controls.iter().enumerate() {
            if !value.is_finite() || value.abs() > 100.0 || (seen[index] == 0 && *value != 0.0) {
                return Err(WarpError::InvalidValue);
            }
        }
        for stroke in &self.strokes {
            stroke.validate()?;
        }
        let bound = self.lipschitz_bound();
        if !bound.is_finite() || bound >= WARP_LIPSCHITZ_LIMIT {
            return Err(WarpError::NotInvertible);
        }
        Ok(WarpField {
            object: self,
            bound,
        })
    }

    /// 复合位移 `D_m + D_a ∘ (Id + D_m)` 的保守 Lipschitz 上界。
    #[must_use]
    pub fn lipschitz_bound(&self) -> f64 {
        let automatic: f64 = self
            .anchors
            .iter()
            .map(|anchor| {
                // 过渡带中 |∇(along·weight)| ≤ weight + r/(outer-inner)。
                (self.controls[anchor.feature.index()] / 200.0).abs()
                    * anchor.weight
                    * (anchor.outer / (anchor.outer - anchor.inner))
                    * anchor.axis[0].hypot(anchor.axis[1]).powi(2)
            })
            .sum();
        let manual: f64 = self
            .strokes
            .iter()
            .map(LiquifyStroke::lipschitz_bound)
            .sum();
        automatic * (1.0 + manual) + manual
    }

    /// 逆位移场的保守最大位移上界（S 像素），供分块足迹外扩。
    ///
    /// 自动段取径向衰减后横向位移的峰值；手动段每段不超过
    /// `strength·radius`，取所有段的合计上界。由此得到的界覆盖任意 `W` 点，
    /// 执行侧据此把源足迹外扩，保证 `q=A(M(w))` 的 taps 都落在读集内。
    #[allow(
        clippy::cast_precision_loss,
        reason = "单笔点数受 WARP_MAX_TOTAL_POINTS 约束，远小于 2^52，f64 精确"
    )]
    #[must_use]
    pub fn max_displacement(&self) -> f64 {
        let mut bound = 0.0;
        for anchor in &self.anchors {
            bound +=
                anchor.weight * auto_displacement(anchor, self.controls[anchor.feature.index()]);
        }
        for stroke in &self.strokes {
            if stroke.strength == 0.0 {
                continue;
            }
            let segments = stroke.points.len().saturating_sub(1) as f64;
            bound += stroke.strength * stroke.radius * segments;
        }
        bound
    }
}

/// C16 D3：同一闭包用于源块准备、缓存等价判定与分配前额度。
/// 不物化位移图。先用 W 盒查有序手推线段，扩到 M(W) 的保守盒，再查自动锚点。
#[derive(Debug, Clone, Copy)]
pub(crate) struct WarpRead<'a> {
    object: &'a WarpObject,
    w: Bounds,
    moved: Bounds,
    displacement: f64,
}

#[derive(Debug, Clone, Copy)]
struct Bounds {
    min: Point,
    max: Point,
}

impl Bounds {
    fn touches(self, a: Point, b: Point, radius: f64) -> bool {
        a.x.min(b.x) - radius <= self.max.x
            && a.x.max(b.x) + radius >= self.min.x
            && a.y.min(b.y) - radius <= self.max.y
            && a.y.max(b.y) + radius >= self.min.y
    }

    fn expanded(self, pad: f64) -> Self {
        Self {
            min: Point::new(self.min.x - pad, self.min.y - pad),
            max: Point::new(self.max.x + pad, self.max.y + pad),
        }
    }
}

impl<'a> WarpRead<'a> {
    pub(crate) fn new(object: &'a WarpObject, w: PixelRegion) -> Self {
        let w = Bounds {
            min: Point::new(f64::from(w.x) + 0.5, f64::from(w.y) + 0.5),
            max: Point::new(
                f64::from(w.x + w.width) - 0.5,
                f64::from(w.y + w.height) - 0.5,
            ),
        };
        let manual: f64 = Self::manual_segments(object, w)
            .map(|(stroke, _, _)| stroke.strength * stroke.radius)
            .sum();
        // 不在 M 阶段夹边：被推到 W 外的点仍须执行 A，再按真正 S 域取样。
        let moved = w.expanded(manual);
        let automatic: f64 = Self::automatic_anchors(object, moved)
            .map(|(anchor, control)| anchor.weight * auto_displacement(anchor, control))
            .sum();
        Self {
            object,
            w,
            moved,
            displacement: manual + automatic,
        }
    }

    fn manual_segments(
        object: &WarpObject,
        w: Bounds,
    ) -> impl Iterator<Item = (&LiquifyStroke, Point, Point)> {
        object
            .strokes
            .iter()
            .filter(|s| s.strength != 0.0)
            .flat_map(move |s| {
                s.points.windows(2).filter_map(move |p| {
                    (p[0] != p[1] && w.touches(p[0], p[1], s.radius)).then_some((s, p[0], p[1]))
                })
            })
    }

    fn automatic_anchors(
        object: &WarpObject,
        moved: Bounds,
    ) -> impl Iterator<Item = (&WarpAnchor, f64)> {
        object.anchors.iter().filter_map(move |a| {
            let value = object.controls[a.feature.index()];
            (value != 0.0 && moved.touches(a.center, a.center, a.outer * 1.001))
                .then_some((a, value))
        })
    }

    /// 局部依赖是有序实际贡献的完整规范值，不比较摘要或全槽。编辑在块内新增或者
    /// 移除贡献，旧、新键都不同；仅移动块外线段不会逐出暖块。
    pub(crate) fn extend_key(&self, key: &mut Vec<String>) {
        let manual = Self::manual_segments(self.object, self.w);
        let automatic = Self::automatic_anchors(self.object, self.moved);
        if self.displacement == 0.0 {
            return;
        }
        key.push(format!("warp-discrete.2:{}", self.object.interpretation));
        for (stroke, a, b) in manual {
            key.push(format!(
                "warp-M:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
                stroke.radius.to_bits(),
                stroke.strength.to_bits(),
                a.x.to_bits(),
                a.y.to_bits(),
                b.x.to_bits(),
                b.y.to_bits()
            ));
        }
        for (a, value) in automatic {
            key.push(format!(
                "warp-A:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}:{:x}",
                a.center.x.to_bits(),
                a.center.y.to_bits(),
                a.axis[0].to_bits(),
                a.axis[1].to_bits(),
                a.inner.to_bits(),
                a.outer.to_bits(),
                a.weight.to_bits(),
                value.to_bits()
            ));
        }
    }

    pub(crate) fn source_region(self, w: PixelRegion, source: Extent) -> PixelRegion {
        // 离散 W 中心 (i+0.5) 的双线性 S taps，按位移向外 ceil 已足以覆盖两端。
        let pad = displacement_pad(self.displacement);
        let x = w.x.saturating_sub(pad);
        let y = w.y.saturating_sub(pad);
        PixelRegion {
            x,
            y,
            width: (w.x + w.width).saturating_add(pad).min(source.width) - x,
            height: (w.y + w.height).saturating_add(pad).min(source.height) - y,
        }
    }
}

fn auto_displacement(anchor: &WarpAnchor, control: f64) -> f64 {
    let peak = (anchor.outer * 0.5).max(anchor.inner);
    let weight = (anchor.outer - peak) / (anchor.outer - anchor.inner);
    (control / 200.0).abs() * peak * weight * anchor.axis[0].hypot(anchor.axis[1])
}

/// 把位移（S 像素）安全转成足迹外扩整数：向上取整、非负、夹到 u32 上限。
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "位移先确认有限且非负，再夹到 u32 可表达范围"
)]
#[must_use]
pub fn displacement_pad(value: f64) -> u32 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    let ceil = value.ceil();
    if ceil > f64::from(u32::MAX) {
        u32::MAX
    } else {
        ceil as u32
    }
}

/// 定距重采样：把任意路径按 `spacing` 变成定距点列，供手动笔迹入库。
#[must_use]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "路径长度与点距由有限像素坐标导出，远小于 2^52"
)]
pub fn resample_path(path: &[Point], spacing: f64) -> Vec<Point> {
    if path.is_empty() || !spacing.is_finite() || spacing <= 0.0 {
        return Vec::new();
    }
    let mut out = vec![path[0]];
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let length = dx.hypot(dy);
        if !length.is_finite() || length == 0.0 {
            continue;
        }
        let steps = (length / spacing).ceil() as usize;
        for i in 1..=steps {
            let t = (i as f64 * spacing).min(length) / length;
            out.push(Point::new(a.x + dx * t, a.y + dy * t));
        }
    }
    out
}

/// 编译后的查询场：持有规范对象引用与已验证的 Lipschitz 上界。
#[derive(Debug, Clone, PartialEq)]
pub struct WarpField<'a> {
    object: &'a WarpObject,
    bound: f64,
}

impl WarpField<'_> {
    #[must_use]
    pub const fn lipschitz_bound(&self) -> f64 {
        self.bound
    }

    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.object.is_effective()
    }

    pub(crate) fn read_set(&self, w: PixelRegion) -> WarpRead<'_> {
        WarpRead::new(self.object, w)
    }

    /// 逆位移的最大幅度（S 像素），供执行侧外扩足迹。
    #[must_use]
    pub fn max_displacement(&self) -> f64 {
        self.object.max_displacement()
    }

    /// 手动逆映射 `M(w)`：按确认次序累加局部推移，紧支撑衰减。
    #[allow(
        clippy::many_single_char_names,
        reason = "x/y 是与网格坐标一一对应的规范轴名"
    )]
    fn manual_inverse(&self, w: Point) -> Point {
        let mut x = w.x;
        let mut y = w.y;
        for stroke in &self.object.strokes {
            if stroke.strength == 0.0 || stroke.points.len() < 2 {
                continue;
            }
            for pair in stroke.points.windows(2) {
                let (a, b) = (pair[0], pair[1]);
                let dx = b.x - a.x;
                let dy = b.y - a.y;
                let seg_len = dx.hypot(dy);
                if seg_len == 0.0 {
                    continue;
                }
                // 点到线段的最近点（连续）。
                let t = ((w.x - a.x) * dx + (w.y - a.y) * dy) / (seg_len * seg_len);
                let t = t.clamp(0.0, 1.0);
                let qx = a.x + dx * t;
                let qy = a.y + dy * t;
                let dist = (w.x - qx).hypot(w.y - qy);
                if dist >= stroke.radius {
                    continue;
                }
                warp_metrics::record_stroke();
                let falloff = 1.0 - dist / stroke.radius;
                let falloff = falloff * falloff * (3.0 - 2.0 * falloff);
                // 逆映射把 W 点沿路径反向搬回源侧：位移 = -strength·radius·falloff·单位方向。
                let step = -stroke.strength * stroke.radius * falloff / seg_len;
                x += dx * step;
                y += dy * step;
            }
        }
        Point::new(x, y)
    }

    /// 自动逆映射 `A(p)`：沿每个可信部位的局部横轴做有限支持缩放，轴外恒等。
    #[allow(
        clippy::many_single_char_names,
        reason = "dx/dy 是与网格坐标一一对应的规范轴名"
    )]
    fn auto_inverse(&self, p: Point) -> Point {
        let mut x = p.x;
        let mut y = p.y;
        for anchor in &self.object.anchors {
            let value = self.object.controls[anchor.feature.index()] / 100.0;
            if value == 0.0 {
                continue;
            }
            let dx = p.x - anchor.center.x;
            let dy = p.y - anchor.center.y;
            let along = dx * anchor.axis[0] + dy * anchor.axis[1];
            let cross = -dx * anchor.axis[1] + dy * anchor.axis[0];
            let dist = along.hypot(cross);
            if dist >= anchor.outer {
                continue;
            }
            warp_metrics::record_anchor();
            // 内区全强度、外区线性衰减到 0。
            let weight = if dist <= anchor.inner {
                1.0
            } else {
                (anchor.outer - dist) / (anchor.outer - anchor.inner)
            };
            let amplitude = value * anchor.weight * anchor.inner * 0.5 * weight;
            x -= anchor.axis[0] * along * amplitude / anchor.inner;
            y -= anchor.axis[1] * along * amplitude / anchor.inner;
        }
        Point::new(x, y)
    }

    /// 复合逆映射 `q = A(M(w))`：离散 `W` 像素中心先手动、后自动，一次查询得 `S` 坐标。
    #[must_use]
    pub fn inverse(&self, w: Point) -> Point {
        warp_metrics::record_inverse();
        let m = self.manual_inverse(w);
        self.auto_inverse(m)
    }

    /// 受限正向投影：求 `w` 使 `inverse(w) ≈ s`，供源坐标工具回投。
    ///
    /// # Errors
    /// 迭代上限内未收敛返回 [`WarpError::NoConvergence`]。
    pub fn forward(&self, s: Point) -> Result<Point, WarpError> {
        let mut w = s;
        for _ in 0..WARP_MAX_ITERATIONS {
            let q = self.inverse(w);
            let err = (q.x - s.x).hypot(q.y - s.y);
            if err <= WARP_ITERATION_EPSILON {
                return Ok(w);
            }
            // 位移场 Lipschitz<1 ⇒ w ← w + (s − inverse(w)) 收敛。
            w = Point::new(w.x + (s.x - q.x), w.y + (s.y - q.y));
        }
        Err(WarpError::NoConvergence)
    }
}

/// 文档里的形变槽：按确切方案保存的引用、开关、五个控制值与有界手动笔迹。
///
/// 规范对象本体（锚点／支撑／保护）在档库，不内联在文档里；这里只有可编辑值与期望引用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpSlot {
    /// 确认对象 ID（档库对象）；同时是成像身份的一部分。
    pub object_id: String,
    /// 确认时冻结的解释版本；与当前分析供应者版本分离。
    pub interpretation: u32,
    /// 期望的上游 C14 人物对象；范围替换或停用都不自动改绑。
    pub person_object_id: String,
    pub enabled: bool,
    /// 五个双向控制值，范围 -100…100，0 中性。
    pub controls: [f64; WARP_FEATURE_COUNT],
    /// 按确认次序的手动笔迹。
    pub strokes: Vec<LiquifyStroke>,
}

impl WarpSlot {
    /// 不依赖分析的手推槽。两个空引用组成明确的无自动对象表示。
    #[must_use]
    pub fn manual(strokes: Vec<LiquifyStroke>) -> Self {
        Self {
            object_id: String::new(),
            interpretation: WARP_OPERATOR_VERSION,
            person_object_id: String::new(),
            enabled: false,
            controls: [0.0; WARP_FEATURE_COUNT],
            strokes,
        }
    }

    /// 自动附件仅在开关启用且实际存在非中性控制时参与成像。
    #[must_use]
    pub fn uses_automatic(&self) -> bool {
        self.enabled && self.controls.iter().any(|value| *value != 0.0)
    }

    /// 无有效自动值也无有效手推时不参与成像。
    #[must_use]
    pub fn neutral(&self) -> bool {
        !self.uses_automatic()
            && !self.strokes.iter().any(|stroke| {
                stroke.strength != 0.0 && stroke.points.windows(2).any(|pair| pair[0] != pair[1])
            })
    }

    /// 对象期望引用：从确切方案与上游绑定推导，不能由附件自证。
    #[must_use]
    pub fn expected_ref(&self, source_hex: &str, develop_key: &str) -> WarpRef {
        WarpRef {
            object_id: self.object_id.clone(),
            interpretation: self.interpretation,
            person_object_id: self.person_object_id.clone(),
            source_hex: source_hex.to_string(),
            develop_key: develop_key.to_string(),
        }
    }

    /// 身份规范串：禁用时仍保留引用，避免停用/启用串到同一身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "warp_slot".to_string(),
            self.object_id.clone(),
            self.interpretation.to_string(),
            self.person_object_id.clone(),
            self.enabled.to_string(),
        ];
        for (index, value) in self.controls.iter().enumerate() {
            parts.push(format!("control={index}:{value}"));
        }
        for stroke in &self.strokes {
            parts.push(format!(
                "stroke={:.6}:{:.6}:{}",
                stroke.radius,
                stroke.strength,
                stroke.points.len()
            ));
            for point in &stroke.points {
                parts.push(format!("p:{:.6},{:.6}", point.x, point.y));
            }
        }
        parts
    }
}

/// 期望引用：从方案推导，随配方核对附件，不由附件自证。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarpRef {
    pub object_id: String,
    pub interpretation: u32,
    pub person_object_id: String,
    pub source_hex: String,
    pub develop_key: String,
}

/// 随配方装配的已核对形变输入：对象本体 + 期望引用。
#[derive(Debug, Clone, PartialEq)]
pub struct WarpBinding {
    object: WarpObject,
    reference: WarpRef,
}

impl WarpBinding {
    #[must_use]
    pub const fn new(object: WarpObject, reference: WarpRef) -> Self {
        Self { object, reference }
    }

    #[must_use]
    pub const fn object(&self) -> &WarpObject {
        &self.object
    }

    #[must_use]
    pub const fn reference(&self) -> &WarpRef {
        &self.reference
    }

    /// 核对期望引用与实际源、显影前缀、上游人物对象一致。
    ///
    /// # Errors
    /// 引用不符返回 [`WarpError::RefMismatch`]。
    pub fn validate(
        &self,
        source_hex: &str,
        develop_key: &str,
        person_object_ids: &[&str],
    ) -> Result<(), WarpError> {
        let manual = self.reference.object_id.is_empty()
            && self.reference.person_object_id.is_empty()
            && self.object.anchors.is_empty()
            && self.object.controls.iter().all(|value| *value == 0.0);
        let automatic = !self.reference.object_id.is_empty()
            && !self.reference.person_object_id.is_empty()
            && person_object_ids.contains(&self.reference.person_object_id.as_str());
        if self.reference.source_hex != source_hex
            || self.reference.develop_key != develop_key
            || self.reference.interpretation != self.object.interpretation
            || !(manual || automatic)
        {
            return Err(WarpError::RefMismatch);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            WARP_OPERATOR_VERSION.to_string(),
            self.reference.object_id.clone(),
            self.reference.interpretation.to_string(),
            self.reference.person_object_id.clone(),
        ];
        parts.extend(self.object.canonical());
        parts
    }

    #[must_use]
    pub fn identity(&self) -> String {
        crate::plan::digest(&self.canonical())
    }
}

/// 把形变绑定内容追加到目标无关身份，供 `imaging_id` 与 `plan_id` 共用。
pub fn extend_warp_canonical(parts: &mut Vec<String>, binding: &WarpBinding) {
    parts.push("warp-discrete-sampling.2".to_string());
    parts.extend(binding.canonical());
}
