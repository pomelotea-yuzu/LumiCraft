//! 取样修复与消除（V3-12）：有序修复段、目标／保护覆盖、手动取样、自动选源与顺序合成。
//!
//! 设计分工（`openspec/changes/2026-12-18-add-sampled-repair-and-removal/design.md`）：
//! - 每项修复是**每张照片的编辑数据**，以版本内稳定、非零 ID 定位；替换不换序。
//! - 几何全部在方向校正后的源图网格 **S**；半径与羽化以源像素计。
//! - 所有项都从同一份「修复前线性工作图 B」按 `q = p + (s − t)` 取样，按列表顺序
//!   混入累计颜色。后项不会把前项修过的内容再复制到别处。
//! - 兼容：旧 `repair_spots` 在首次需要新段的编辑时按原顺序收进 `Legacy` 项，
//!   沿用原取样、羽化与合成规则；两份列表不得同时含数据。
//!
//! 本模块只描述数据与纯求值；文档 schema 段由 [`crate::document`] 持有，执行由
//! [`crate::neighborhood`] 在同一源阶段内调用，保证预览与导出共用一套语义。

use core::fmt::Write as _;
use serde::{Deserialize, Serialize};

pub mod eval;

pub use eval::{
    RangeLookup, SampledRepairResolver, SourceSuggestion, repair_protection_weight,
    repair_shape_weight, search_sampled_source,
};

use crate::document::{DocumentError, GradientEnd};
use crate::local::BrushStroke;
pub use crate::manual_mask::AutoCoverRef;
use crate::manual_mask::EdgeAdjust;
use crate::repair::{RepairSpot, validate_spots};

/// 取样修复段的文档 schema：含本段写 v18（V3-11 蒙版段为 v17）。
pub const SAMPLED_REPAIR_DOCUMENT_SCHEMA_VERSION: u32 = 18;
/// 取样修复的存档引擎标签：成像与显影身份仍按基础语义计算，段算子版本另行追加。
pub const SAMPLED_REPAIR_ENGINE_VERSION: &str = "0.19.0";
/// 段版本：未知版本按存档保护流程拒绝，不猜测。
pub const SAMPLED_REPAIR_SEGMENT_VERSION: u32 = 1;
/// 算子语义版本：融合／取样规则变化时递增，随段一起进身份。
/// V4-16：v2 固定来源锚点、单层保护扣权（借用权重为底 + 笔迹混合）。
pub const SAMPLED_REPAIR_OPERATOR_VERSION: u32 = 2;
/// 旧解释版本：Auto 动态找源、手绘与借用保护分别扣权。
pub const SAMPLED_REPAIR_OPERATOR_V1: u32 = 1;

/// 修复项稳定 ID：版本内唯一且非零，撤销后不复用。
pub type SampledRepairId = u32;
/// 单图修复项上限。
pub const MAX_SAMPLED_REPAIRS: usize = 32;
/// 区域轮廓的套索点上限。
pub const MAX_AREA_POINTS: usize = 512;
/// 强度、羽化等归一参数上限。
pub const STRENGTH_LIMIT: f32 = 1.0;
/// 点修圆形半径上限（源像素）：旧上限的 8 倍，编译期常量避免运行时 cast。
const MAX_CIRCLE_RADIUS: f32 = 512.0;

/// 修复工具类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RepairKind {
    /// 点修：圆形目标，默认就近选源。
    Point,
    /// 修复画笔：一笔共用偏移，按完整轨迹确认。
    Brush,
    /// 仿制图章：固定偏移直接复制来源颜色。
    Clone,
    /// 区域修补：套索或借用蒙版，可平移取样。
    Area,
}

impl RepairKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Brush => "brush",
            Self::Clone => "clone",
            Self::Area => "area",
        }
    }

    /// 是否做边界光色补偿（仿制直接复制，其余三种衔接光色）。
    #[must_use]
    pub const fn blends(self) -> bool {
        !matches!(self, Self::Clone)
    }
}

/// 来源方式：自动寻找邻近纹理，或用户指定的确定坐标。两者都存确定锚点。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceMode {
    Auto,
    Manual,
}

/// 目标／保护的可求值形状。借用蒙版时把当时生效的组合形状复制进来，
/// 之后原蒙版改名、重算或删除都不改变这里的数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RepairShape {
    /// 圆形（点修）：中心、源像素半径与相对羽化（0…1）。
    Circle {
        center: GradientEnd,
        radius: f32,
        feather: f32,
    },
    /// 画笔／仿制笔迹：一次或多次落笔的子路径。
    Brush { strokes: Vec<BrushStroke> },
    /// 区域：一组按序组合的形状与整区反选。范围对象本体在档库，按引用绑定。
    Area {
        components: Vec<crate::manual_mask::MaskComponent>,
        inverted: bool,
    },
}

impl RepairShape {
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Circle { .. } => "circle",
            Self::Brush { .. } => "brush",
            Self::Area { .. } => "area",
        }
    }

    /// 是否含可贡献覆盖的内容。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        match self {
            Self::Circle { radius, .. } => *radius > 0.0,
            Self::Brush { strokes } => !strokes.is_empty(),
            Self::Area { components, .. } => components
                .iter()
                .any(|c| c.enabled && c.geometry.is_effective()),
        }
    }
}

/// 一层覆盖的边缘调节与人工补擦。目标与保护各自独立持有一份。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CoverageRefine {
    /// 组合基础形状之后的边缘处理（源像素）。
    #[serde(default)]
    pub edge: EdgeAdjust,
    /// 边缘处理之后的人工补画／擦除；不随基础形状重算。
    #[serde(default)]
    pub strokes: Vec<BrushStroke>,
}

impl Default for CoverageRefine {
    fn default() -> Self {
        Self {
            edge: EdgeAdjust::NEUTRAL,
            strokes: Vec::new(),
        }
    }
}

/// 一处保护范围：形状、边缘补擦，以及相对初始位置的位移 `d`。
///
/// 借用来的反选区域可整体平移；位移只作用于目标／保护形状的取样反查，
/// 保护查询始终按照片实际坐标，不随形状移动（审阅 R2）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Protection {
    pub shape: RepairShape,
    #[serde(default)]
    pub refine: CoverageRefine,
}

/// 一处取样修复的持久数据。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SampledRepair {
    pub id: SampledRepairId,
    pub kind: RepairKind,
    pub enabled: bool,
    /// 整处覆盖强度 0…1；零强度仍可续修。
    pub strength: f32,
    /// 算法版本，随项保存；变化时按存档保护流程解释。
    pub algorithm_version: u32,
    /// 目标形状与边缘补擦。
    pub target: RepairShape,
    pub target_refine: CoverageRefine,
    /// 保护范围；`None` 表示没有保护。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection: Option<Protection>,
    /// V3-14：人物边界上限 P′ 的档库覆盖引用（借用自动蒙版时随范围复制）。
    /// 求值时以 `min(W, P′)` 限定目标，避免软边重复衰减（审阅 R2）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<AutoCoverRef>,
    /// V3-14：最终保护覆盖引用；整项作用之后乘 `1−protection`，全保护处原样。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protection_cover: Option<AutoCoverRef>,
    /// V3-15：人像修复的可用供体范围。全部有贡献的取样像素（含双线性足迹）都必须
    /// 落在本覆盖内，否则整项旁路（fail closed）；普通取样条目为 `None`，保留原行为。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub donor_cover: Option<AutoCoverRef>,
    /// 目标锚点 `t`（源坐标，像素中心口径）。
    pub target_anchor: GradientEnd,
    /// 取样锚点 `s`（源坐标，像素中心口径）。自动与手动都存确定坐标。
    pub source_anchor: GradientEnd,
    /// 来源方式。
    pub source_mode: SourceMode,
    /// 引用的固定范围对象 ID（借用的颜色／亮度范围）。
    #[serde(default)]
    pub range_refs: Vec<String>,
}

/// 段内一项：新修复或兼容的旧圆点。顺序即合成顺序。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "entry", rename_all = "snake_case")]
#[allow(
    clippy::large_enum_variant,
    reason = "修复项按值存于有序段，Legacy 圆点很小；拆 Box 会改动存档 schema 与全部构造点"
)]
pub enum RepairEntry {
    Sampled(SampledRepair),
    /// 旧圆点：保留原取样、羽化与合成规则，不参与新融合参数。
    Legacy(RepairSpot),
}

impl RepairEntry {
    #[must_use]
    pub const fn id(&self) -> u32 {
        match self {
            Self::Sampled(repair) => repair.id,
            Self::Legacy(spot) => spot.id,
        }
    }

    /// 是否对画面有贡献（启用且强度非零、形状有效）。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        match self {
            Self::Sampled(repair) => {
                repair.enabled
                    && (SAMPLED_REPAIR_OPERATOR_V1..=SAMPLED_REPAIR_OPERATOR_VERSION)
                        .contains(&repair.algorithm_version)
                    && repair.strength > 0.0
                    && repair.target.is_effective()
            }
            Self::Legacy(spot) => spot.is_effective(),
        }
    }
}

/// 文档里的取样修复段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SampledRepairSegment {
    pub version: u32,
    /// 有序修复项；空段归一为缺段。
    pub items: Vec<RepairEntry>,
}

impl Default for SampledRepairSegment {
    fn default() -> Self {
        Self {
            version: SAMPLED_REPAIR_SEGMENT_VERSION,
            items: Vec::new(),
        }
    }
}

impl SampledRepairSegment {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 段校验：版本、ID 唯一、类型与形状匹配、坐标有限、参数范围、路径与引用。
    ///
    /// # Errors
    ///
    /// 见 [`DocumentError`] 的修复分支。
    pub fn validate(&self) -> Result<(), DocumentError> {
        if self.version != SAMPLED_REPAIR_SEGMENT_VERSION {
            return Err(DocumentError::SampledRepairVersion);
        }
        if self.items.len() > MAX_SAMPLED_REPAIRS {
            return Err(DocumentError::SampledRepairCount);
        }
        let mut ids = std::collections::BTreeSet::new();
        let mut legacy = Vec::new();
        for entry in &self.items {
            let id = entry.id();
            if id == 0 || !ids.insert(id) {
                return Err(DocumentError::RepairSpotId);
            }
            match entry {
                RepairEntry::Legacy(spot) => legacy.push(*spot),
                RepairEntry::Sampled(repair) => validate_repair(repair)?,
            }
        }
        // 兼容项仍受旧圆点数量、半径校验；与新项共存是允许的（旧圆点在列表里原位）。
        validate_spots(&legacy, (u32::MAX, u32::MAX))
            .map_err(|_| DocumentError::RepairSpotCount)?;
        Ok(())
    }

    /// 成像身份用的规范文本：只含生效项（停用、零强度、未知算法版本不进成像身份），
    /// 但生效项的 ID、类型、锚点、形状、覆盖、强度与引用全部参与，顺序参与。
    #[must_use]
    pub fn imaging_canonical(&self) -> String {
        let mut text = format!("v{};", self.version);
        for entry in &self.items {
            if !entry.is_effective() {
                continue;
            }
            text.push_str(&canonical_entry(entry));
        }
        text
    }

    /// 内容身份用的规范文本。ID、类型、锚点、形状、覆盖、强度与引用全部参与；
    /// 顺序参与（列表顺序就是合成顺序）。停用项保留参数但按内容身份仍需区分。
    #[must_use]
    pub fn canonical(&self) -> String {
        let mut text = format!("v{};", self.version);
        for entry in &self.items {
            text.push_str(&canonical_entry(entry));
        }
        text
    }
}

/// 单个修复项的规范文本片段。
fn canonical_entry(entry: &RepairEntry) -> String {
    let mut text = String::new();
    match entry {
        RepairEntry::Legacy(spot) => {
            let _ = write!(
                text,
                "legacy:{}:{}:{}:{};",
                spot.id,
                canonical_f32(spot.center.x),
                canonical_f32(spot.center.y),
                spot.radius
            );
        }
        RepairEntry::Sampled(repair) => {
            let protection_text = repair.protection.as_ref().map_or_else(
                || "none".to_string(),
                |p| {
                    format!(
                        "{}|{}",
                        canonical_shape(&p.shape),
                        canonical_refine(&p.refine)
                    )
                },
            );
            let target_anchor = format!(
                "{},{}",
                canonical_f32(repair.target_anchor.x),
                canonical_f32(repair.target_anchor.y)
            );
            let source_anchor = format!(
                "{},{}",
                canonical_f32(repair.source_anchor.x),
                canonical_f32(repair.source_anchor.y)
            );
            let _ = write!(
                text,
                "sampled:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{};",
                repair.id,
                repair.kind.as_str(),
                u8::from(repair.enabled),
                canonical_f32(repair.strength),
                repair.algorithm_version,
                canonical_shape(&repair.target),
                canonical_refine(&repair.target_refine),
                protection_text,
                target_anchor,
                source_anchor,
                match repair.source_mode {
                    SourceMode::Auto => "a",
                    SourceMode::Manual => "m",
                },
            );
            // V3-14：边界与最终保护覆盖随内容身份区分（对象变化须换成像身份）。
            if let Some(cover) = &repair.boundary {
                let _ = write!(text, "bd:{}:{};", repair.id, cover.object_id);
            }
            if let Some(cover) = &repair.protection_cover {
                let _ = write!(text, "pc:{}:{};", repair.id, cover.object_id);
            }
            // V3-15：人像供体范围随内容身份区分。
            if let Some(cover) = &repair.donor_cover {
                let _ = write!(text, "dc:{}:{};", repair.id, cover.object_id);
            }
            for reference in &repair.range_refs {
                let _ = write!(text, "ref:{}:{};", repair.id, reference);
            }
        }
    }
    text
}

fn validate_repair(repair: &SampledRepair) -> Result<(), DocumentError> {
    if !repair.strength.is_finite() || !(0.0..=STRENGTH_LIMIT).contains(&repair.strength) {
        return Err(DocumentError::SampledRepairRange);
    }
    if repair.algorithm_version == 0 || repair.algorithm_version > SAMPLED_REPAIR_OPERATOR_VERSION {
        return Err(DocumentError::SampledRepairVersion);
    }
    for point in [repair.target_anchor, repair.source_anchor] {
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(DocumentError::RepairNotFinite);
        }
    }
    validate_shape(&repair.target)?;
    validate_refine(&repair.target_refine)?;
    if let Some(protection) = &repair.protection {
        validate_shape(&protection.shape)?;
        validate_refine(&protection.refine)?;
    }
    // V3-14/15：边界、保护与人像供体覆盖引用须带非空对象 ID，否则 fail closed。
    for cover in [
        &repair.boundary,
        &repair.protection_cover,
        &repair.donor_cover,
    ]
    .into_iter()
    .flatten()
    {
        if !cover.is_effective() {
            return Err(DocumentError::SampledRepairRange);
        }
    }
    // 类型与形状匹配：点修用圆，画笔／仿制用笔迹，区域用组合。
    let matches = match repair.kind {
        RepairKind::Point => matches!(repair.target, RepairShape::Circle { .. }),
        RepairKind::Brush | RepairKind::Clone => matches!(repair.target, RepairShape::Brush { .. }),
        RepairKind::Area => matches!(repair.target, RepairShape::Area { .. }),
    };
    if !matches {
        return Err(DocumentError::SampledRepairShape);
    }
    if repair.range_refs.len() > crate::manual_mask::MAX_MANUAL_MASKS
        || repair.range_refs.iter().any(String::is_empty)
    {
        return Err(DocumentError::SampledRepairRange);
    }
    Ok(())
}

fn validate_shape(shape: &RepairShape) -> Result<(), DocumentError> {
    match shape {
        RepairShape::Circle {
            center,
            radius,
            feather,
        } => {
            if !center.x.is_finite()
                || !center.y.is_finite()
                || !radius.is_finite()
                || !feather.is_finite()
                || *radius <= 0.0
                || *radius > MAX_CIRCLE_RADIUS
                || !(0.0..=1.0).contains(feather)
            {
                return Err(DocumentError::SampledRepairRange);
            }
        }
        RepairShape::Brush { strokes } => validate_strokes(strokes)?,
        RepairShape::Area { components, .. } => {
            if components.len() > crate::manual_mask::MAX_MASK_COMPONENTS {
                return Err(DocumentError::SampledRepairRange);
            }
            for component in components {
                if component.id == 0 {
                    return Err(DocumentError::SampledRepairRange);
                }
                match &component.geometry {
                    crate::manual_mask::ComponentGeometry::Linear { start, end } => {
                        if !start.x.is_finite()
                            || !start.y.is_finite()
                            || !end.x.is_finite()
                            || !end.y.is_finite()
                        {
                            return Err(DocumentError::RepairNotFinite);
                        }
                    }
                    crate::manual_mask::ComponentGeometry::Radial {
                        center,
                        radius_x,
                        radius_y,
                        feather,
                    } => {
                        if !center.x.is_finite()
                            || !radius_x.is_finite()
                            || !radius_y.is_finite()
                            || !feather.is_finite()
                            || *radius_x <= 0.0
                            || *radius_y <= 0.0
                            || !(0.0..=1.0).contains(feather)
                        {
                            return Err(DocumentError::SampledRepairRange);
                        }
                    }
                    crate::manual_mask::ComponentGeometry::Lasso { points, feather } => {
                        if points.len() > MAX_AREA_POINTS
                            || points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite())
                            || !feather.is_finite()
                            || !(0.0..=1.0).contains(feather)
                        {
                            return Err(DocumentError::SampledRepairRange);
                        }
                    }
                    crate::manual_mask::ComponentGeometry::Brush { strokes } => {
                        validate_strokes(strokes)?;
                    }
                    crate::manual_mask::ComponentGeometry::ColorRange { object_id, .. }
                    | crate::manual_mask::ComponentGeometry::LuminanceRange { object_id, .. }
                    | crate::manual_mask::ComponentGeometry::Automatic { object_id, .. } => {
                        if object_id.is_empty() {
                            return Err(DocumentError::SampledRepairRange);
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn validate_refine(refine: &CoverageRefine) -> Result<(), DocumentError> {
    if refine.edge.smooth > 1024
        || refine.edge.feather > 1024
        || refine.edge.inset.unsigned_abs() > 1024
    {
        return Err(DocumentError::SampledRepairRange);
    }
    validate_strokes(&refine.strokes)
}

fn validate_strokes(strokes: &[BrushStroke]) -> Result<(), DocumentError> {
    if strokes.len() > crate::local::MAX_LOCAL_STROKES {
        return Err(DocumentError::SampledRepairRange);
    }
    let mut total = 0usize;
    for stroke in strokes {
        stroke.validate()?;
        total += stroke.point_count();
    }
    if total > crate::local::MAX_LOCAL_POINTS {
        return Err(DocumentError::SampledRepairRange);
    }
    Ok(())
}

fn canonical_f32(value: f32) -> u32 {
    if value == 0.0 {
        0.0f32.to_bits()
    } else {
        value.to_bits()
    }
}

fn canonical_shape(shape: &RepairShape) -> String {
    let mut text = String::from(shape.kind());
    match shape {
        RepairShape::Circle {
            center,
            radius,
            feather,
        } => {
            let _ = write!(
                text,
                ":{}:{}:{}:{}",
                canonical_f32(center.x),
                canonical_f32(center.y),
                canonical_f32(*radius),
                canonical_f32(*feather)
            );
        }
        RepairShape::Brush { strokes } => {
            for stroke in strokes {
                let _ = write!(
                    text,
                    ":{}:{}:{}:{}",
                    u8::from(stroke.erase),
                    canonical_f32(stroke.radius),
                    canonical_f32(stroke.feather),
                    stroke.point_count()
                );
                for path in &stroke.paths {
                    for point in path {
                        let _ = write!(
                            text,
                            ",{}:{}",
                            canonical_f32(point.x),
                            canonical_f32(point.y)
                        );
                    }
                    text.push('|');
                }
            }
        }
        RepairShape::Area {
            components,
            inverted,
        } => {
            let _ = write!(text, ":{}", u8::from(*inverted));
            for component in components {
                let _ = write!(
                    text,
                    ":{}:{}:{}:{}",
                    component.id,
                    u8::from(component.enabled),
                    component.blend.as_str(),
                    u8::from(component.inverted)
                );
            }
        }
    }
    text
}

fn canonical_refine(refine: &CoverageRefine) -> String {
    let mut text = format!(
        "e{}:{}:{}",
        refine.edge.inset, refine.edge.smooth, refine.edge.feather
    );
    for stroke in &refine.strokes {
        let _ = write!(
            text,
            "|{}:{}:{}:{}",
            u8::from(stroke.erase),
            canonical_f32(stroke.radius),
            canonical_f32(stroke.feather),
            stroke.point_count()
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_SAMPLED_REPAIRS, RepairEntry, RepairKind, RepairShape, SAMPLED_REPAIR_OPERATOR_VERSION,
        SAMPLED_REPAIR_SEGMENT_VERSION, SampledRepair, SampledRepairSegment, SourceMode,
    };
    use crate::document::{DocumentError, GradientEnd};
    use crate::local::BrushStroke;
    use crate::manual_mask::EdgeAdjust;

    fn circle(id: u32, x: f32, y: f32) -> SampledRepair {
        SampledRepair {
            id,
            kind: RepairKind::Point,
            enabled: true,
            strength: 1.0,
            algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
            target: RepairShape::Circle {
                center: GradientEnd { x, y },
                radius: 8.0,
                feather: 0.4,
            },
            target_refine: super::CoverageRefine::default(),
            protection: None,
            boundary: None,
            protection_cover: None,
            donor_cover: None,
            target_anchor: GradientEnd { x, y },
            source_anchor: GradientEnd { x: x + 24.0, y },
            source_mode: SourceMode::Auto,
            range_refs: Vec::new(),
        }
    }

    fn segment(items: Vec<RepairEntry>) -> SampledRepairSegment {
        SampledRepairSegment {
            version: SAMPLED_REPAIR_SEGMENT_VERSION,
            items,
        }
    }

    #[test]
    fn empty_segment_is_valid_and_canonical_is_stable() {
        let empty = segment(Vec::new());
        assert!(empty.is_empty());
        assert!(empty.validate().is_ok());
        assert_eq!(empty.canonical(), empty.canonical());
    }

    #[test]
    fn repairs_keep_order_and_canonical_reflects_it() {
        let a = RepairEntry::Sampled(circle(1, 10.5, 10.5));
        let b = RepairEntry::Sampled(circle(2, 20.5, 20.5));
        let ab = segment(vec![a.clone(), b.clone()]);
        let ba = segment(vec![b, a]);
        assert!(ab.validate().is_ok());
        assert_ne!(ab.canonical(), ba.canonical(), "合成顺序参与身份");
    }

    #[test]
    fn duplicate_or_zero_ids_are_refused() {
        let a = RepairEntry::Sampled(circle(1, 10.5, 10.5));
        assert_eq!(
            segment(vec![a.clone(), a]).validate(),
            Err(DocumentError::RepairSpotId)
        );
        assert_eq!(
            segment(vec![RepairEntry::Sampled(circle(0, 10.5, 10.5))]).validate(),
            Err(DocumentError::RepairSpotId)
        );
    }

    #[test]
    fn kind_must_match_shape() {
        let mut repair = circle(1, 10.5, 10.5);
        repair.kind = RepairKind::Brush;
        assert_eq!(
            segment(vec![RepairEntry::Sampled(repair)]).validate(),
            Err(DocumentError::SampledRepairShape)
        );
    }

    #[test]
    fn strength_and_version_are_bounded() {
        let mut repair = circle(1, 10.5, 10.5);
        repair.strength = 1.5;
        assert_eq!(
            segment(vec![RepairEntry::Sampled(repair)]).validate(),
            Err(DocumentError::SampledRepairRange)
        );
        let mut repair = circle(1, 10.5, 10.5);
        repair.algorithm_version = SAMPLED_REPAIR_OPERATOR_VERSION + 1;
        assert_eq!(
            segment(vec![RepairEntry::Sampled(repair)]).validate(),
            Err(DocumentError::SampledRepairVersion)
        );
    }

    #[test]
    fn unknown_segment_version_is_refused() {
        let mut seg = segment(Vec::new());
        seg.version = SAMPLED_REPAIR_SEGMENT_VERSION + 1;
        assert_eq!(seg.validate(), Err(DocumentError::SampledRepairVersion));
    }

    #[test]
    fn brush_and_protection_validate() {
        let mut repair = circle(1, 10.5, 10.5);
        repair.kind = RepairKind::Brush;
        repair.target = RepairShape::Brush {
            strokes: vec![BrushStroke {
                erase: false,
                radius: 6.0,
                feather: 0.5,
                paths: vec![vec![
                    GradientEnd { x: 10.0, y: 10.0 },
                    GradientEnd { x: 30.0, y: 12.0 },
                ]],
            }],
        };
        repair.protection = Some(super::Protection {
            shape: RepairShape::Brush {
                strokes: vec![BrushStroke {
                    erase: false,
                    radius: 4.0,
                    feather: 0.5,
                    paths: vec![vec![GradientEnd { x: 12.0, y: 12.0 }]],
                }],
            },
            refine: super::CoverageRefine {
                edge: EdgeAdjust {
                    inset: 2,
                    smooth: 1,
                    feather: 3,
                },
                strokes: Vec::new(),
            },
        });
        assert!(
            segment(vec![RepairEntry::Sampled(repair)])
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn count_limit_is_enforced() {
        let items: Vec<RepairEntry> = (1..=u32::try_from(MAX_SAMPLED_REPAIRS).unwrap())
            .map(|id| RepairEntry::Sampled(circle(id, 10.5, 10.5)))
            .collect();
        assert!(segment(items).validate().is_ok());
    }
}
