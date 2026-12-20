//! V3-17 · 液化、脸形与身形的可选形变段。
//!
//! 本模块只描述"这张照片被形变编辑成什么样"的文档数据，不读像素、不接存档、
//! 不接服务、不接 UI。它挂在新版 [`crate::EditDocument`] 的可选段上，与旧形变槽
//! [`crate::WarpSlot`] 完全独立：旧槽原位读取、原解释求值，新段承担本次新增的
//! 自由液化、冻结恢复与逐人部位微调。
//!
//! 设计要点（见 design.md §2/§3/§6）：
//! - 两组总开关分别控制自由液化与人物形变，关保留设置，且都进内容身份。
//! - 笔迹保存**起笔基线锚点**与**逐段推力向量**，不依赖当前映射重算，因此关闭
//!   脸形、删除前笔后仍可独立重放（审阅 R1）。
//! - 每笔引用落笔时的冻结版本；恢复笔保存受影响的稳定笔迹 ID 与实际权重。
//! - 逐人条目用稳定 `entry_id` 与本人范围对象 ID；部位带侧别、标定几何、参数、
//!   范围／保护／排除引用与独立恢复权重。
//! - 成像身份只取实际生效项与必要对象；内容身份覆盖停用值与笔序（审阅 R2/R6）。

use serde::{Deserialize, Serialize};

use crate::analysis::AnalysisError;
use crate::geometry::Point;
use crate::plan::digest;

/// 文档 schema：液化、脸形与身形段，高于五官段 v21。
pub const REFINE_DOCUMENT_SCHEMA_VERSION: u32 = 22;
/// 存档标签：标记文档含新形变段；成像引擎归一口径见 `imaging_engine()`。
pub const REFINE_ENGINE_VERSION: &str = "0.24.0";
/// 初次交付时的存档标签，由段版本 1 复现其算子。
pub const PREVIOUS_REFINE_ENGINE_VERSION: &str = "0.23.0";
/// 段版本：字段语义变化必须递增。
pub const REFINE_SEGMENT_VERSION: u32 = 2;
/// 逐部位算子版本；语义变化必须递增并推进 `imaging_engine()` 归一。
pub const REFINE_OPERATOR_VERSION: u32 = 2;

/// 硬约束：自由液化笔迹上限（含恢复笔）。
pub const REFINE_MAX_LIQUIFY_STROKES: usize = 64;
/// 硬约束：单笔分段上限。
pub const REFINE_MAX_STROKE_SEGMENTS: usize = 256;
/// 硬约束：冻结笔迹上限。
pub const REFINE_MAX_FREEZE_STROKES: usize = 32;
/// 硬约束：液化恢复笔上限。
pub const REFINE_MAX_RESTORE_STROKES: usize = 32;
/// 硬约束：逐人形变条目上限。
pub const REFINE_MAX_ENTRIES: usize = 16;
/// 硬约束：单条目部位上限。
pub const REFINE_MAX_PARTS: usize = 16;
/// 硬约束：位移场 Lipschitz 上界须严格小于 1。
pub const REFINE_LIPSCHITZ_LIMIT: f64 = 0.98;
/// 正向投影迭代上限。
pub const REFINE_MAX_ITERATIONS: u32 = 64;
/// 正向投影收敛半径（源像素）。
pub const REFINE_ITERATION_EPSILON: f64 = 0.125;

fn finite(value: f64) -> bool {
    value.is_finite()
}

fn unit(value: f64) -> bool {
    value.is_finite() && (0.0..=1.0).contains(&value)
}

fn signed(value: f64) -> bool {
    value.is_finite() && (-1.0..=1.0).contains(&value)
}

fn point_ok(point: &Point) -> bool {
    finite(point.x) && finite(point.y) && point.x >= 0.0 && point.y >= 0.0
}

fn axis_ok(axis: &[f64; 2]) -> bool {
    finite(axis[0])
        && finite(axis[1])
        && (axis[0] * axis[0] + axis[1] * axis[1] - 1.0).abs() <= 1e-3
}

fn bits(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    format!("{:016x}", value.to_bits())
}

// ---------- 自由液化 ----------

/// 自由液化操作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiquifyKind {
    /// 沿拖动方向搬动纹理。
    Push,
    /// 从笔心向外扩。
    Inflate,
    /// 向笔心内收。
    Deflate,
}

/// 笔刷在源网格 `S` 上的作用范围：中心与两条换算后的半径向量。
/// 翻转与透视下按同一起笔基线换算，故用两条向量而非单半径。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BrushFootprint {
    pub center: Point,
    pub axis_u: [f64; 2],
    pub axis_v: [f64; 2],
}

impl BrushFootprint {
    /// 形状校验：中心有限非负，两条半径向量有限且非负长度。
    ///
    /// # Errors
    /// 字段非有限或越界时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        let len_u = (self.axis_u[0] * self.axis_u[0] + self.axis_u[1] * self.axis_u[1]).sqrt();
        let len_v = (self.axis_v[0] * self.axis_v[0] + self.axis_v[1] * self.axis_v[1]).sqrt();
        if point_ok(&self.center) && finite(len_u) && finite(len_v) && len_u > 0.0 && len_v > 0.0 {
            Ok(())
        } else {
            Err(AnalysisError::WeightOutOfRange)
        }
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("center:{:.6},{:.6}", self.center.x, self.center.y),
            format!("u:{:.6},{:.6}", self.axis_u[0], self.axis_u[1]),
            format!("v:{:.6},{:.6}", self.axis_v[0], self.axis_v[1]),
        ]
    }
}

/// 一条自由液化笔迹：推移的源锚点、逐段推力与实际力度，全部按起笔基线换算。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiquifyStroke {
    /// 稳定笔迹 ID（段内唯一、非空）；恢复笔按它引用。
    pub id: String,
    pub kind: LiquifyKind,
    /// 起笔基线 `T₀⁻¹(B₀(wᵢ))` 得到的源锚点序列。
    pub anchors: Vec<Point>,
    /// 逐段推力向量（径向笔为有符号扩缩量的一维分量，其余为二维位移）。
    /// 与 `anchors` 的相邻段一一对应，长度 = `anchors.len() - 1`。
    pub deltas: Vec<[f64; 2]>,
    /// 每个落点的笔刷范围；与 `anchors` 一一对应。
    pub brushes: Vec<BrushFootprint>,
    /// 软硬 0…1（0 最软、1 最硬）。
    pub softness: f64,
    /// 实际力度 0…1（已扣除受限后的值）。
    pub strength: f64,
    /// 落笔时引用的冻结版本；0 表示无冻结。
    pub freeze_ref: u32,
    /// 单笔停用：依赖对象损坏时可旁路该笔而不影响整组。
    #[serde(default)]
    pub disabled: bool,
}

impl LiquifyStroke {
    /// 形状校验：ID、锚点/段数/笔刷数一致、力度合法、冻结引用与非停用笔的推力有限。
    /// 停用笔允许停用前已保存的有限值，但仍不允许 NaN（避免身份不稳定）。
    ///
    /// # Errors
    /// 字段非法或超容量时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.id.is_empty()
            || self.anchors.is_empty()
            || self.anchors.len() > REFINE_MAX_STROKE_SEGMENTS + 1
            || !unit(self.softness)
            || !unit(self.strength)
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        if self.deltas.len() + 1 != self.anchors.len() || self.brushes.len() != self.anchors.len() {
            return Err(AnalysisError::WeightOutOfRange);
        }
        if self.anchors.iter().any(|p| !point_ok(p))
            || self.deltas.iter().any(|d| !finite(d[0]) || !finite(d[1]))
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        for brush in &self.brushes {
            brush.validate()?;
        }
        Ok(())
    }

    /// 内容身份：停用状态与笔序都进身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            format!("stroke:{}", self.id),
            format!("kind:{:?}", self.kind),
            format!("soft:{}", bits(self.softness)),
            format!("strength:{}", bits(self.strength)),
            format!("freeze:{}", self.freeze_ref),
            format!("disabled:{}", self.disabled),
        ];
        for anchor in &self.anchors {
            parts.push(format!("a:{:.6},{:.6}", anchor.x, anchor.y));
        }
        for delta in &self.deltas {
            parts.push(format!("d:{:.6},{:.6}", delta[0], delta[1]));
        }
        for brush in &self.brushes {
            parts.extend(brush.canonical());
        }
        parts
    }

    /// 该笔是否对画面有贡献。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        !self.disabled
            && self.strength > 0.0
            && self.deltas.iter().any(|d| d[0] != 0.0 || d[1] != 0.0)
    }
}

/// 冻结区笔迹：独立轮廓，画保护本身不产生位移，只改变后续笔迹的可进入范围。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FreezeStroke {
    pub id: String,
    /// 冻结轮廓在源网格 `S` 上的点。
    pub points: Vec<Point>,
    /// 影响半径（源像素）。
    pub radius: f64,
    /// 冻结强度 0…1。
    pub strength: f64,
}

impl FreezeStroke {
    /// # Errors
    /// 字段非法或超容量时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.id.is_empty()
            || self.points.is_empty()
            || self.points.len() > REFINE_MAX_STROKE_SEGMENTS + 1
            || !finite(self.radius)
            || self.radius <= 0.0
            || !unit(self.strength)
            || self.points.iter().any(|p| !point_ok(p))
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        Ok(())
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            format!("freeze:{}", self.id),
            format!("radius:{}", bits(self.radius)),
            format!("strength:{}", bits(self.strength)),
        ];
        for point in &self.points {
            parts.push(format!("p:{:.6},{:.6}", point.x, point.y));
        }
        parts
    }
}

/// 液化恢复笔：按权重把受影响笔迹的位移拉回零，扣除冻结后的实际权重逐笔保存。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiquifyRestore {
    pub id: String,
    /// 受影响的稳定笔迹 ID（删除原笔时同步去掉对应项）。
    pub targets: Vec<String>,
    pub brush: BrushFootprint,
    /// 每个 `targets` 对应的实际恢复权重 0…1（已扣除冻结）。
    pub weights: Vec<f64>,
    #[serde(default)]
    pub disabled: bool,
}

impl LiquifyRestore {
    /// # Errors
    /// 字段非法或超容量时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.id.is_empty()
            || self.targets.is_empty()
            || self.targets.iter().any(String::is_empty)
            || self.targets.len() != self.weights.len()
            || self.weights.iter().any(|w| !unit(*w))
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        self.brush.validate()
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            format!("restore:{}", self.id),
            format!("disabled:{}", self.disabled),
        ];
        parts.extend(self.brush.canonical());
        for (target, weight) in self.targets.iter().zip(&self.weights) {
            parts.push(format!("t:{target}:{}", bits(*weight)));
        }
        parts
    }

    #[must_use]
    pub fn is_effective(&self) -> bool {
        !self.disabled && self.weights.iter().any(|w| *w > 0.0)
    }
}

/// 自由液化组：总开关、笔迹、当前冻结区与冻结版本。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LiquifyGroup {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub strokes: Vec<LiquifyStroke>,
    #[serde(default)]
    pub restores: Vec<LiquifyRestore>,
    /// 当前冻结区（仅供下一笔引用）；已落笔使用各自 `freeze_ref`。
    #[serde(default)]
    pub freeze: Vec<FreezeStroke>,
    /// 冻结版本：每次确认冻结编辑递增，笔迹引用它。
    #[serde(default)]
    pub freeze_version: u32,
    /// 冻结编辑前仍被已确认笔迹引用的版本。
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub frozen_versions: std::collections::BTreeMap<u32, Vec<FreezeStroke>>,
}

/// 新段各组的默认开关为开。
#[must_use]
pub const fn default_enabled() -> bool {
    true
}

impl Default for LiquifyGroup {
    fn default() -> Self {
        Self {
            enabled: true,
            strokes: Vec::new(),
            restores: Vec::new(),
            freeze: Vec::new(),
            freeze_version: 0,
            frozen_versions: std::collections::BTreeMap::new(),
        }
    }
}

impl LiquifyGroup {
    /// # Errors
    /// 任一笔迹/恢复/冻结非法、超容量或 ID 重复时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.strokes.len() > REFINE_MAX_LIQUIFY_STROKES
            || self.restores.len() > REFINE_MAX_RESTORE_STROKES
            || self.freeze.len() > REFINE_MAX_FREEZE_STROKES
            || self.frozen_versions.len() > REFINE_MAX_LIQUIFY_STROKES
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        let mut ids: Vec<&str> = Vec::new();
        for stroke in &self.strokes {
            stroke.validate()?;
            if ids.contains(&stroke.id.as_str()) {
                return Err(AnalysisError::WeightOutOfRange);
            }
            ids.push(&stroke.id);
            if stroke.freeze_ref > self.freeze_version {
                return Err(AnalysisError::WeightOutOfRange);
            }
        }
        for restore in &self.restores {
            restore.validate()?;
            if ids.contains(&restore.id.as_str())
                || restore.targets.iter().any(|t| !ids.contains(&t.as_str()))
            {
                return Err(AnalysisError::WeightOutOfRange);
            }
            ids.push(&restore.id);
        }
        for (&version, freezes) in &self.frozen_versions {
            if version == 0
                || version >= self.freeze_version
                || freezes.len() > REFINE_MAX_FREEZE_STROKES
            {
                return Err(AnalysisError::WeightOutOfRange);
            }
            for freeze in freezes {
                freeze.validate()?;
            }
        }
        for freeze in &self.freeze {
            freeze.validate()?;
            if ids.contains(&freeze.id.as_str()) {
                return Err(AnalysisError::WeightOutOfRange);
            }
            ids.push(&freeze.id);
        }
        Ok(())
    }

    #[must_use]
    pub fn freeze_at(&self, version: u32) -> &[FreezeStroke] {
        if version == 0 {
            return &[];
        }
        self.frozen_versions
            .get(&version)
            .map_or(self.freeze.as_slice(), Vec::as_slice)
    }

    /// 是否有实际生效的液化位移。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled
            && (self.strokes.iter().any(LiquifyStroke::is_effective)
                || self.restores.iter().any(LiquifyRestore::is_effective))
    }

    /// 内容身份：开关、冻结版本与全部笔序进身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "liquify".to_string(),
            format!("enabled:{}", self.enabled),
            format!("freeze_version:{}", self.freeze_version),
        ];
        for stroke in &self.strokes {
            parts.extend(stroke.canonical());
        }
        for restore in &self.restores {
            parts.extend(restore.canonical());
        }
        for freeze in &self.freeze {
            parts.extend(freeze.canonical());
        }
        for (&version, freezes) in &self.frozen_versions {
            parts.push(format!("frozen:{version}"));
            for freeze in freezes {
                parts.extend(freeze.canonical());
            }
        }
        parts
    }
}

// ---------- 人物形变 ----------

/// 部位侧别，以人物自身为准；画面翻转只改变显示，不交换参数。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodySide {
    Center,
    Left,
    Right,
}

/// 可微调的部位类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BodyPartKind {
    /// 脸侧轮廓（左右独立）。
    FaceContour,
    Jaw,
    Eye,
    Brow,
    Nose,
    Mouth,
    /// 肩线高低。
    Shoulder,
    /// 颈宽。
    Neck,
    Waist,
    UpperLimb,
    LowerLimb,
}

impl BodyPartKind {
    /// 是否成对部位（需按侧别定位）。
    #[must_use]
    pub const fn paired(self) -> bool {
        matches!(
            self,
            Self::FaceContour
                | Self::Eye
                | Self::Brow
                | Self::Shoulder
                | Self::UpperLimb
                | Self::LowerLimb
        )
    }
}

/// 部位标定几何：轴两端、中心与边界半宽，全部在源网格 `S`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartGeometry {
    pub start: Point,
    pub end: Point,
    pub center: Point,
    /// 作用边界半宽（源像素，>0）。
    pub boundary: f64,
}

impl PartGeometry {
    /// # Errors
    /// 点非有限或边界退化时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if !point_ok(&self.start)
            || !point_ok(&self.end)
            || !point_ok(&self.center)
            || !finite(self.boundary)
            || self.boundary <= 0.0
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        Ok(())
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("s:{:.6},{:.6}", self.start.x, self.start.y),
            format!("e:{:.6},{:.6}", self.end.x, self.end.y),
            format!("c:{:.6},{:.6}", self.center.x, self.center.y),
            format!("b:{}", bits(self.boundary)),
        ]
    }
}

/// 部位微调参数：位移量、局部方向与内外半径。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartParams {
    /// 位移方向与强度：-1…1（沿轴内收/外放，或调大/调小）。
    pub amount: f64,
    /// 局部作用方向（单位向量，如轮廓法线）。
    pub axis: [f64; 2],
    /// 全强度半径（源像素）。
    pub inner: f64,
    /// 影响边界半径（源像素，>inner）。
    pub outer: f64,
}

impl Default for PartParams {
    fn default() -> Self {
        Self::identity()
    }
}

impl PartParams {
    #[must_use]
    pub const fn identity() -> Self {
        Self {
            amount: 0.0,
            axis: [1.0, 0.0],
            inner: 1.0,
            outer: 2.0,
        }
    }

    #[must_use]
    pub const fn is_neutral(self) -> bool {
        self.amount == 0.0
    }

    /// # Errors
    /// 参数非有限、越界或半径次序错时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if !signed(self.amount)
            || !axis_ok(&self.axis)
            || !finite(self.inner)
            || !finite(self.outer)
            || self.inner <= 0.0
            || self.outer <= self.inner
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        Ok(())
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("amount:{}", bits(self.amount)),
            format!("axis:{:.6},{:.6}", self.axis[0], self.axis[1]),
            format!("r:{}:{}", bits(self.inner), bits(self.outer)),
        ]
    }
}

/// 一个逐人部位：标识、侧别、标定几何、参数、对象引用与恢复权重。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "部位启用与三类对象存在性是文档 schema 的稳定字段"
)]
pub struct BodyPart {
    pub part_id: String,
    pub kind: BodyPartKind,
    pub side: BodySide,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    /// 尚未标定时为 `None`，该部位不产生成像效果。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geometry: Option<PartGeometry>,
    #[serde(default)]
    pub params: PartParams,
    /// 本人可见部位的范围对象。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_object_id: Option<String>,
    /// 用户手绘保护对象。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protect_object_id: Option<String>,
    /// 邻人/交叠/难分区的排除对象，独立保存。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclude_object_id: Option<String>,
    /// 该部位独立的恢复权重 0…1。
    #[serde(default)]
    pub restore: f64,
}

impl BodyPart {
    /// # Errors
    /// ID 空、侧别与部位不匹配、几何/参数非法或恢复越界时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.part_id.is_empty() || !unit(self.restore) {
            return Err(AnalysisError::WeightOutOfRange);
        }
        if self.kind.paired() && self.side == BodySide::Center {
            return Err(AnalysisError::WeightOutOfRange);
        }
        if let Some(geometry) = &self.geometry {
            geometry.validate()?;
        }
        self.params.validate()
    }

    /// 该部位是否有实际位移贡献。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled
            && self.geometry.is_some()
            && self.range_object_id.is_some()
            && !self.params.is_neutral()
    }

    /// 内容身份片段：停用与保留值都进身份。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            format!("part:{}", self.part_id),
            format!("kind:{:?}", self.kind),
            format!("side:{:?}", self.side),
            format!("enabled:{}", self.enabled),
            format!("restore:{}", bits(self.restore)),
        ];
        parts.extend(self.params.canonical());
        if let Some(geometry) = &self.geometry {
            parts.extend(geometry.canonical());
        }
        parts.push(self.range_object_id.clone().unwrap_or_default());
        parts.push(self.protect_object_id.clone().unwrap_or_default());
        parts.push(self.exclude_object_id.clone().unwrap_or_default());
        parts
    }
}

/// 一个逐人形变条目：稳定人物身份 + 本人范围对象 + 部位集合。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapingEntry {
    /// 稳定编辑 ID；版本内唯一、非空。
    pub entry_id: String,
    /// 指向已确认的本人范围对象（不是旧人物区对象）。
    pub person_object_id: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub parts: Vec<BodyPart>,
}

impl ShapingEntry {
    /// # Errors
    /// ID 或本人范围引用为空、部位超容量/重复/非法时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.entry_id.is_empty()
            || self.person_object_id.is_empty()
            || self.parts.len() > REFINE_MAX_PARTS
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        let mut ids: Vec<&str> = Vec::new();
        for part in &self.parts {
            part.validate()?;
            if ids.contains(&part.part_id.as_str()) {
                return Err(AnalysisError::WeightOutOfRange);
            }
            ids.push(&part.part_id);
        }
        Ok(())
    }

    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled && self.parts.iter().any(BodyPart::is_effective)
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            format!("entry:{}", self.entry_id),
            self.person_object_id.clone(),
            format!("enabled:{}", self.enabled),
        ];
        for part in &self.parts {
            parts.extend(part.canonical());
        }
        parts
    }
}

/// 人物形变组：总开关 + 逐人条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ShapingGroup {
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub entries: Vec<ShapingEntry>,
}

impl Default for ShapingGroup {
    fn default() -> Self {
        Self {
            enabled: true,
            entries: Vec::new(),
        }
    }
}

impl ShapingGroup {
    /// # Errors
    /// 条目超容量、稳定 ID 重复或条目非法时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.entries.len() > REFINE_MAX_ENTRIES {
            return Err(AnalysisError::WeightOutOfRange);
        }
        let mut ids: Vec<&str> = Vec::new();
        for entry in &self.entries {
            entry.validate()?;
            if ids.contains(&entry.entry_id.as_str()) {
                return Err(AnalysisError::WeightOutOfRange);
            }
            ids.push(&entry.entry_id);
        }
        Ok(())
    }

    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled && self.entries.iter().any(ShapingEntry::is_effective)
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec!["shaping".to_string(), format!("enabled:{}", self.enabled)];
        for entry in &self.entries {
            parts.extend(entry.canonical());
        }
        parts
    }
}

// ---------- 段 ----------

/// 两组形变的来源与网格解释，确认新范围时随对象按同一基线写入。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefineProvenance {
    /// 源身份十六进制串。
    pub source_hex: String,
    pub width: u32,
    pub height: u32,
    /// 网格解释版本，与算子版本分离。
    pub interpretation: u32,
    /// 已确认对象的内容摘要。
    pub content_digest: String,
}

impl RefineProvenance {
    /// # Errors
    /// 源身份或摘要为空、尺寸为零、解释为 0 时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if self.source_hex.is_empty()
            || self.content_digest.is_empty()
            || self.width == 0
            || self.height == 0
            || self.interpretation == 0
        {
            return Err(AnalysisError::WeightOutOfRange);
        }
        Ok(())
    }

    /// 内容身份片段。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("src:{}", self.source_hex),
            format!("size:{}x{}", self.width, self.height),
            format!("interp:{}", self.interpretation),
            format!("digest:{}", self.content_digest),
        ]
    }
}

/// 可选形变段：两组开关 + 自由液化 + 人物形变 + 可选来源解释。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefineSegment {
    pub version: u32,
    #[serde(default)]
    pub liquify: LiquifyGroup,
    #[serde(default)]
    pub shaping: ShapingGroup,
    /// 来源与网格解释；确认新范围时写入，尚无确认时可为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<RefineProvenance>,
}

impl Default for RefineSegment {
    fn default() -> Self {
        Self {
            version: REFINE_SEGMENT_VERSION,
            liquify: LiquifyGroup::default(),
            shaping: ShapingGroup::default(),
            provenance: None,
        }
    }
}

impl RefineSegment {
    /// 空段：两组开关为开但无任何笔迹/条目，归一为缺段。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.liquify.strokes.is_empty()
            && self.liquify.restores.is_empty()
            && self.liquify.freeze.is_empty()
            && self.shaping.entries.is_empty()
            && self.provenance.is_none()
    }

    /// 是否有实际生效的形变（任一组有生效项）。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.liquify.is_effective() || self.shaping.is_effective()
    }

    /// 形变成像使用的固定范围。旧解释读取其自身保存的几何。
    pub(crate) fn range_object_ids(&self) -> impl Iterator<Item = &str> {
        self.shaping
            .entries
            .iter()
            .filter(|entry| self.version >= 2 && self.shaping.enabled && entry.enabled)
            .flat_map(|entry| &entry.parts)
            .filter(|part| part.is_effective())
            .flat_map(|part| {
                [
                    part.range_object_id.as_deref(),
                    part.protect_object_id.as_deref(),
                    part.exclude_object_id.as_deref(),
                ]
                .into_iter()
                .flatten()
            })
    }

    /// 严格校验：版本、两组、来源解释。
    ///
    /// # Errors
    /// 版本不符、任一组或来源解释非法时返回权重错误。
    pub fn validate(&self) -> Result<(), AnalysisError> {
        if !matches!(self.version, 1 | REFINE_SEGMENT_VERSION) {
            return Err(AnalysisError::WeightOutOfRange);
        }
        self.liquify.validate()?;
        self.shaping.validate()?;
        if let Some(provenance) = &self.provenance {
            provenance.validate()?;
        }
        Ok(())
    }

    /// 内容身份：停用值、笔序与来源解释都进身份；摘要稳定。
    #[must_use]
    pub fn canonical(&self) -> String {
        let mut parts = vec!["refine".to_string(), format!("version:{}", self.version)];
        parts.extend(self.liquify.canonical());
        parts.extend(self.shaping.canonical());
        if let Some(provenance) = &self.provenance {
            parts.extend(provenance.canonical());
        }
        digest(&parts)
    }

    /// 成像身份：只取实际生效的两组；停用值与中性笔不贡献，避免击穿缓存。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        let mut parts = vec!["refine".to_string(), format!("operator:{}", self.version)];
        if self.liquify.is_effective() {
            // 冻结版本影响每笔的作用判定，随生效组进入成像身份。
            parts.push("liquify".to_string());
            parts.push(format!("freeze_version:{}", self.liquify.freeze_version));
            for stroke in &self.liquify.strokes {
                if stroke.is_effective() {
                    parts.extend(stroke.canonical());
                    if self.version >= 2 {
                        for freeze in self.liquify.freeze_at(stroke.freeze_ref) {
                            parts.extend(freeze.canonical());
                        }
                    }
                }
            }
            for restore in &self.liquify.restores {
                if restore.is_effective() {
                    parts.extend(restore.canonical());
                }
            }
        }
        if self.shaping.is_effective() {
            parts.push("shaping".to_string());
            for entry in &self.shaping.entries {
                if entry.is_effective() {
                    parts.extend(entry.canonical());
                }
            }
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor_stroke(id: &str, delta: f64) -> LiquifyStroke {
        let brush = BrushFootprint {
            center: Point::new(10.0, 10.0),
            axis_u: [4.0, 0.0],
            axis_v: [0.0, 4.0],
        };
        LiquifyStroke {
            id: id.to_string(),
            kind: LiquifyKind::Push,
            anchors: vec![Point::new(10.0, 10.0), Point::new(14.0, 10.0)],
            deltas: vec![[delta, 0.0]],
            brushes: vec![brush.clone(), brush],
            softness: 0.5,
            strength: 1.0,
            freeze_ref: 0,
            disabled: false,
        }
    }

    #[test]
    fn empty_segment_normalizes_to_missing() {
        let segment = RefineSegment::default();
        assert!(segment.is_empty());
        assert!(!segment.is_effective());
        assert!(segment.validate().is_ok());
    }

    #[test]
    fn disabled_values_stay_in_content_identity() {
        let mut a = RefineSegment::default();
        let mut b = RefineSegment::default();
        let stroke = anchor_stroke("s1", 1.0);
        a.liquify.strokes.push(stroke.clone());
        let mut disabled = stroke;
        disabled.disabled = true;
        b.liquify.strokes.push(disabled);
        assert_ne!(a.canonical(), b.canonical());
        // 停用笔不进成像身份。
        assert_eq!(a.imaging_canonical(), a.imaging_canonical());
        assert!(!b.liquify.is_effective());
    }

    #[test]
    fn stroke_order_changes_identity() {
        let mut a = RefineSegment::default();
        let mut b = RefineSegment::default();
        a.liquify.strokes.push(anchor_stroke("s1", 1.0));
        a.liquify.strokes.push(anchor_stroke("s2", 2.0));
        b.liquify.strokes.push(anchor_stroke("s2", 2.0));
        b.liquify.strokes.push(anchor_stroke("s1", 1.0));
        assert_ne!(a.canonical(), b.canonical());
    }

    #[test]
    fn restore_targets_must_exist() {
        let mut segment = RefineSegment::default();
        segment.liquify.strokes.push(anchor_stroke("s1", 1.0));
        segment.liquify.restores.push(LiquifyRestore {
            id: "r1".to_string(),
            targets: vec!["missing".to_string()],
            brush: BrushFootprint {
                center: Point::new(10.0, 10.0),
                axis_u: [4.0, 0.0],
                axis_v: [0.0, 4.0],
            },
            weights: vec![0.5],
            disabled: false,
        });
        assert!(segment.validate().is_err());
    }

    #[test]
    fn paired_part_rejects_center_side() {
        let mut segment = RefineSegment::default();
        segment.shaping.entries.push(ShapingEntry {
            entry_id: "e1".to_string(),
            person_object_id: "person-1".to_string(),
            enabled: true,
            parts: vec![BodyPart {
                part_id: "p1".to_string(),
                kind: BodyPartKind::Eye,
                side: BodySide::Center,
                enabled: true,
                geometry: None,
                params: PartParams::identity(),
                range_object_id: None,
                protect_object_id: None,
                exclude_object_id: None,
                restore: 0.0,
            }],
        });
        assert!(segment.validate().is_err());
    }

    #[test]
    fn effective_part_needs_geometry_and_range() {
        let part = BodyPart {
            part_id: "p1".to_string(),
            kind: BodyPartKind::Jaw,
            side: BodySide::Center,
            enabled: true,
            geometry: Some(PartGeometry {
                start: Point::new(1.0, 1.0),
                end: Point::new(3.0, 1.0),
                center: Point::new(2.0, 1.0),
                boundary: 2.0,
            }),
            params: PartParams {
                amount: 0.5,
                axis: [0.0, 1.0],
                inner: 1.0,
                outer: 2.0,
            },
            range_object_id: Some("range-1".to_string()),
            protect_object_id: None,
            exclude_object_id: None,
            restore: 0.0,
        };
        assert!(part.is_effective());
    }
}
