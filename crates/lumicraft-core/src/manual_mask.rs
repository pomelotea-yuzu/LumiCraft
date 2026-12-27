//! V3-11 · 手动蒙版段：命名的组合蒙版、源坐标组件、边缘调节与人工修边。
//!
//! 设计分工（`openspec/changes/2026-12-18-build-manual-masks-and-local-adjustments/design.md` §1–§2）：
//! - 蒙版是**每张照片编辑数据的可选新段**，以不随列表位置变化的稳定 ID 定位；
//!   旧文档（无该段）逐字节按原语义读取，旧的 `local_regions` 路径完全不变。
//! - 一个蒙版由有序组件从空范围求值，加/减/相交分别用 `a + (1−a)b`、`a(1−b)`、`ab`；
//!   组件可反选、启停。组合结果再经边缘内缩/外扩、平滑、羽化，合入独立人工修边，
//!   最后按整蒙版反选。所有权重在方向校正后的源网格 S 上、取值 [0,1]。
//! - **空蒙版恒空**：没有已确认且启用的组件、也没有人工笔画时，权重恒为 0，
//!   即使整蒙版反选也不铺满（审阅 R5）。有效组件求值恰为零时反选可得补集。
//!
//! 身份分两路：内容身份（[`ManualMaskSegment::canonical`]）含名称、停用组件与全部参数；
//! 成像身份（[`ManualMaskSegment::imaging_canonical`]）只写实际影响像素的部分。
//! 蒙版段不进显影键——它作用于显影之后的成像链。

// validate 的错误语义由变体名自明；边缘调节的三个开关按设计固定为数值字段。
// 规范身份构造里的 unwrap 只作用于刚 push 的 Vec 末元素，不会 panic。
#![allow(
    clippy::missing_errors_doc,
    clippy::struct_excessive_bools,
    clippy::cast_precision_loss,
    clippy::doc_markdown,
    clippy::must_use_candidate,
    clippy::missing_panics_doc
)]

use core::fmt::Write as _;

use serde::{Deserialize, Serialize};

use crate::analysis::CoverageMap;
use crate::document::GradientEnd;
use crate::local::{BrushStroke, MAX_LOCAL_POINTS, MAX_LOCAL_STROKES};
use crate::manual_mask_range::{AutoSelectKind, RangeRecipe};
use crate::param::{ParamSet, SourceKind, spec_for_str};

/// V3-11 写出的存档 schema：带合法 `manual_masks` 段时写 v17。
pub const MANUAL_MASK_DOCUMENT_SCHEMA_VERSION: u32 = 17;
/// V3-11 的存档引擎标签。只标"文档带手动蒙版段"；成像语义仍归一到基础版本，
/// 新增算子的解释版本由段自身在成像身份里追加。
pub const MANUAL_MASK_ENGINE_VERSION: &str = "0.18.0";
/// V3-14 写出的存档 schema：手动蒙版段含自动组成区／人物边界／保护时写 v19。
/// 旧程序只认 ≤18，遇到含新语义的文档明确拒绝，不按旧结构误读。
pub const AUTO_SELECT_DOCUMENT_SCHEMA_VERSION: u32 = 19;
/// V3-14 存档引擎标签：只标"文档含自动选区语义"；成像语义仍归一到基础版本，
/// 覆盖内容与算子版本由段自身在成像身份里追加。
pub const AUTO_SELECT_ENGINE_VERSION: &str = "0.20.0";
/// 段版本。未知版本先校验后拒绝，不"尽力解释"。
pub const MANUAL_MASK_SEGMENT_VERSION: u32 = 1;
/// 新增算子的解释版本，进实际使用阶段的成像身份。
pub const MANUAL_MASK_OPERATOR_VERSION: u32 = 1;

/// 单图蒙版数上限（与旧局部区同量级）。
pub const MAX_MANUAL_MASKS: usize = 8;
/// 单蒙版组件数上限。
pub const MAX_MASK_COMPONENTS: usize = 16;
/// 套索顶点上限。
pub const MAX_LASSO_POINTS: usize = 512;
/// 蒙版名称长度上限（字符）。
pub const MAX_MASK_NAME_LEN: usize = 64;

/// 局部六项白名单：旧三项（明暗）+ 新增色温、色调、饱和度（设计 §4）。
/// 顺序固定，面板与身份共用；发布后不改名，语义变化走 `engine_version`。
pub const MANUAL_MASK_PARAM_KEYS: [&str; 6] = [
    "exposure.ev",
    "tone.highlights",
    "tone.shadows",
    "color.temperature",
    "color.tint",
    "color.saturation",
];

/// 蒙版稳定 ID：创建时固定，方案内唯一且非零。
pub type MaskId = u32;
/// 组件稳定 ID：蒙版内唯一且非零。
pub type ComponentId = u32;

/// 组件几何的校验/求值错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ManualMaskError {
    SchemaVersion,
    MaskCount,
    ComponentCount,
    DuplicateMaskId,
    DuplicateComponentId,
    ZeroMaskId,
    ZeroComponentId,
    EmptyName,
    NameTooLong,
    LassoPoints,
    LassoNotFinite,
    RangeObjectId,
    DevelopPrefix,
    ParamKey,
    ParamValue,
    NonFiniteEdge,
    EdgeRange,
    MissingRangeObject,
    RangeSourceSize,
    /// 人物／部位组成区缺少稳定人物标识。
    MissingPersonId,
    /// 自动组成区的规则解释版本为 0。
    AutoRuleVersion,
    /// 边界／保护引用为空对象 ID。
    EmptyAutoCover,
    /// 固定范围随附规则非法或与组件种类不符。
    RangeRecipe,
}

impl core::fmt::Display for ManualMaskError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        let code = match self {
            Self::SchemaVersion => "manual_mask.schema",
            Self::MaskCount => "manual_mask.mask_count",
            Self::ComponentCount => "manual_mask.component_count",
            Self::DuplicateMaskId => "manual_mask.duplicate_mask",
            Self::DuplicateComponentId => "manual_mask.duplicate_component",
            Self::ZeroMaskId => "manual_mask.zero_mask_id",
            Self::ZeroComponentId => "manual_mask.zero_component_id",
            Self::EmptyName => "manual_mask.empty_name",
            Self::NameTooLong => "manual_mask.name_too_long",
            Self::LassoPoints => "manual_mask.lasso_points",
            Self::LassoNotFinite => "manual_mask.lasso_not_finite",
            Self::RangeObjectId => "manual_mask.range_object_id",
            Self::DevelopPrefix => "manual_mask.develop_prefix",
            Self::ParamKey => "manual_mask.param_key",
            Self::ParamValue => "manual_mask.param_value",
            Self::NonFiniteEdge => "manual_mask.edge_not_finite",
            Self::EdgeRange => "manual_mask.edge_range",
            Self::MissingRangeObject => "manual_mask.missing_range_object",
            Self::RangeSourceSize => "manual_mask.range_source_size",
            Self::MissingPersonId => "manual_mask.missing_person_id",
            Self::AutoRuleVersion => "manual_mask.auto_rule_version",
            Self::EmptyAutoCover => "manual_mask.empty_auto_cover",
            Self::RangeRecipe => "manual_mask.range_recipe",
        };
        f.write_str(code)
    }
}

impl std::error::Error for ManualMaskError {}

/// 组件的组合运算。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlendOp {
    Add,
    Subtract,
    Intersect,
}

impl BlendOp {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Intersect => "intersect",
        }
    }
}

/// 组件几何。线性/径向/画笔沿用旧核；套索为新增；颜色/亮度范围引用档库固定覆盖对象。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ComponentGeometry {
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
    Lasso {
        points: Vec<GradientEnd>,
        feather: f32,
    },
    Brush {
        strokes: Vec<BrushStroke>,
    },
    /// 固定颜色范围：文档存选择规则与生成时的显影前缀，覆盖本体在档库。
    ColorRange {
        object_id: String,
        develop_prefix: String,
        /// V4-16：随组成区保存的规则、取样位置与样本（旧文档缺省 `None`）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recipe: Option<RangeRecipe>,
    },
    /// 固定亮度范围。
    LuminanceRange {
        object_id: String,
        develop_prefix: String,
        /// V4-16：随组成区保存的规则（旧文档缺省 `None`）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recipe: Option<RangeRecipe>,
    },
    /// V3-14 自动选区组成区：主体／背景／天空／点选／深度／人物及部位。
    /// 覆盖本体是档库固定范围对象；这里只存稳定 ID、选择种类、必要的规则摘要、
    /// 人物归属与生成依据。选区不重做识别，个人覆盖与部位由各识别器提供。
    Automatic {
        object_id: String,
        develop_prefix: String,
        selection: AutoSelectKind,
        /// 本片内稳定的人物标识（人物／部位区必填，其它区为空）。
        person_id: String,
        /// 选择规则摘要（落点／深度区间／生成依据），仅用于内容身份与追溯。
        rule: String,
        /// 规则解释版本，语义变化时递增。
        rule_version: u32,
    },
}

impl ComponentGeometry {
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Linear { .. } => "linear",
            Self::Radial { .. } => "radial",
            Self::Lasso { .. } => "lasso",
            Self::Brush { .. } => "brush",
            Self::ColorRange { .. } => "color_range",
            Self::LuminanceRange { .. } => "luminance_range",
            Self::Automatic { .. } => "automatic",
        }
    }

    /// 是否含可生效的形状。范围组件只要引用了对象就算有形状（绑定在求值时校验）。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        match self {
            Self::Linear { .. } | Self::Radial { .. } => true,
            Self::Lasso { points, .. } => points.len() >= 3,
            Self::Brush { strokes } => !strokes.is_empty(),
            Self::ColorRange { object_id, .. } | Self::LuminanceRange { object_id, .. } => {
                !object_id.is_empty()
            }
            Self::Automatic { object_id, .. } => !object_id.is_empty(),
        }
    }
}

/// 对档库固定覆盖对象的引用（V3-14 人物边界上限与保护覆盖共用）。
/// 覆盖本体在档库，文档只存稳定 ID 与生成时的显影前缀（追溯，不进读取校验）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AutoCoverRef {
    pub object_id: String,
    pub develop_prefix: String,
}

impl AutoCoverRef {
    #[must_use]
    pub fn is_effective(&self) -> bool {
        !self.object_id.is_empty()
    }
}

/// 一个组成区：启停、组合运算、反选与几何。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaskComponent {
    pub id: ComponentId,
    pub enabled: bool,
    pub blend: BlendOp,
    pub inverted: bool,
    pub geometry: ComponentGeometry,
}

/// 边缘调节：全部以源图像素为单位，零值表示不做该项处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeAdjust {
    /// 内缩（正）/外扩（负）的源像素数。
    #[serde(default)]
    pub inset: i16,
    /// 平滑半径（源像素）。
    #[serde(default)]
    pub smooth: u16,
    /// 羽化半径（源像素）。
    #[serde(default)]
    pub feather: u16,
}

impl EdgeAdjust {
    pub const NEUTRAL: Self = Self {
        inset: 0,
        smooth: 0,
        feather: 0,
    };

    #[must_use]
    pub const fn is_neutral(&self) -> bool {
        self.inset == 0 && self.smooth == 0 && self.feather == 0
    }
}

impl Default for EdgeAdjust {
    fn default() -> Self {
        Self::NEUTRAL
    }
}

/// 一张手动蒙版。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualMask {
    pub id: MaskId,
    pub name: String,
    pub enabled: bool,
    /// 有序组成区；从空范围按列表顺序组合。
    pub components: Vec<MaskComponent>,
    /// 组合基础范围后的边缘处理。
    #[serde(default)]
    pub edge: EdgeAdjust,
    /// 边缘处理之后、整蒙版反选之前的人工补画/擦除；不随基础范围重算。
    #[serde(default)]
    pub refine: Vec<BrushStroke>,
    /// 整蒙版反选。无有效组件且无人工笔画时恒空，反选不生效。
    #[serde(default)]
    pub inverted: bool,
    /// 局部六项参数。零值规范为缺席。
    #[serde(default)]
    pub params: ParamSet,
    /// V3-14 人物边界上限 P′：自动人物/部位蒙版默认限定到本人。
    /// 求值时取 `min(W, P′)`，不与部位权重相乘（审阅 R2：软边只衰减一次）。
    #[serde(default)]
    pub boundary: Option<AutoCoverRef>,
    /// V3-14 最终保护覆盖：整蒙版反选之后乘 `1 − protection`，全保护处保持原样。
    #[serde(default)]
    pub protection: Option<AutoCoverRef>,
}

impl ManualMask {
    /// 是否存在任何可贡献覆盖的来源（有效且启用的组件，或人工笔画）。
    #[must_use]
    pub fn has_source(&self) -> bool {
        self.components
            .iter()
            .any(|c| c.enabled && c.geometry.is_effective())
            || !self.refine.is_empty()
    }

    /// 局部六项是否全为默认值。
    #[must_use]
    pub fn params_are_neutral(&self) -> bool {
        MANUAL_MASK_PARAM_KEYS
            .iter()
            .all(|key| self.param(key) == 0.0)
    }

    /// 取一项局部参数；缺席返回 0。
    #[must_use]
    pub fn param(&self, key: &str) -> f32 {
        spec_for_str(key).map_or(0.0, |spec| self.params.f32(&spec.key))
    }

    /// 该蒙版是否影响画面：启用、有来源，且（参数非中性或被 LUT 绑定）。
    /// `lut_scope` 由消费方判断，故此处只判前两项。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.enabled && self.has_source()
    }

    #[allow(
        clippy::too_many_lines,
        reason = "组成区校验按类型展开，自动选区与旧类型共用一处顺序校验"
    )]
    fn validate_shape(
        &self,
        extent: (u32, u32),
        source: SourceKind,
    ) -> Result<(), ManualMaskError> {
        if self.id == 0 {
            return Err(ManualMaskError::ZeroMaskId);
        }
        if self.name.is_empty() {
            return Err(ManualMaskError::EmptyName);
        }
        if self.name.chars().count() > MAX_MASK_NAME_LEN {
            return Err(ManualMaskError::NameTooLong);
        }
        if self.components.len() > MAX_MASK_COMPONENTS {
            return Err(ManualMaskError::ComponentCount);
        }
        let mut ids = std::collections::HashSet::new();
        for component in &self.components {
            if component.id == 0 {
                return Err(ManualMaskError::ZeroComponentId);
            }
            if !ids.insert(component.id) {
                return Err(ManualMaskError::DuplicateComponentId);
            }
            match &component.geometry {
                ComponentGeometry::Linear { start, end } => {
                    if !start.x.is_finite()
                        || !start.y.is_finite()
                        || !end.x.is_finite()
                        || !end.y.is_finite()
                    {
                        return Err(ManualMaskError::LassoNotFinite);
                    }
                }
                ComponentGeometry::Radial {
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
                        return Err(ManualMaskError::LassoNotFinite);
                    }
                    let (w, h) = (extent.0 as f32, extent.1 as f32);
                    if !(1.0..=w.max(1.0)).contains(radius_x)
                        || !(1.0..=h.max(1.0)).contains(radius_y)
                        || !(0.0..=1.0).contains(feather)
                    {
                        return Err(ManualMaskError::EdgeRange);
                    }
                }
                ComponentGeometry::Lasso { points, feather } => {
                    if points.len() < 3
                        || points.len() > MAX_LASSO_POINTS
                        || !feather.is_finite()
                        || !(0.0..=1.0).contains(feather)
                    {
                        return Err(ManualMaskError::LassoPoints);
                    }
                    if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
                        return Err(ManualMaskError::LassoNotFinite);
                    }
                }
                ComponentGeometry::Brush { strokes } => validate_strokes(strokes)?,
                ComponentGeometry::ColorRange {
                    object_id,
                    develop_prefix,
                    recipe,
                }
                | ComponentGeometry::LuminanceRange {
                    object_id,
                    develop_prefix,
                    recipe,
                } => {
                    if object_id.is_empty() {
                        return Err(ManualMaskError::RangeObjectId);
                    }
                    if develop_prefix.is_empty() {
                        return Err(ManualMaskError::DevelopPrefix);
                    }
                    if let Some(recipe) = recipe
                        && recipe.validate().is_err()
                    {
                        return Err(ManualMaskError::RangeRecipe);
                    }
                }
                ComponentGeometry::Automatic {
                    object_id,
                    develop_prefix,
                    selection,
                    person_id,
                    rule_version,
                    ..
                } => {
                    if object_id.is_empty() {
                        return Err(ManualMaskError::RangeObjectId);
                    }
                    if develop_prefix.is_empty() {
                        return Err(ManualMaskError::DevelopPrefix);
                    }
                    if *rule_version == 0 {
                        return Err(ManualMaskError::AutoRuleVersion);
                    }
                    if selection.is_person_part() && person_id.is_empty() {
                        return Err(ManualMaskError::MissingPersonId);
                    }
                }
            }
        }
        for cover in [&self.boundary, &self.protection].into_iter().flatten() {
            if !cover.is_effective() {
                return Err(ManualMaskError::EmptyAutoCover);
            }
        }
        validate_strokes(&self.refine)?;
        if self.edge.smooth > 1024
            || self.edge.feather > 1024
            || self.edge.inset.unsigned_abs() > 1024
        {
            return Err(ManualMaskError::EdgeRange);
        }
        for (key, value) in self.params.iter() {
            if !MANUAL_MASK_PARAM_KEYS.contains(&key) {
                return Err(ManualMaskError::ParamKey);
            }
            let spec = spec_for_str(key).ok_or(ManualMaskError::ParamKey)?;
            spec.validate(value, source)
                .map_err(|_| ManualMaskError::ParamValue)?;
        }
        Ok(())
    }
}

fn validate_strokes(strokes: &[BrushStroke]) -> Result<(), ManualMaskError> {
    if strokes.len() > MAX_LOCAL_STROKES {
        return Err(ManualMaskError::ComponentCount);
    }
    let mut total = 0usize;
    for stroke in strokes {
        stroke
            .validate()
            .map_err(|_| ManualMaskError::LassoPoints)?;
        total += stroke.point_count();
    }
    if total > MAX_LOCAL_POINTS {
        return Err(ManualMaskError::LassoPoints);
    }
    Ok(())
}

/// 文档里的手动蒙版段：版本化、可整段归一为缺段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManualMaskSegment {
    pub version: u32,
    /// 有序蒙版表；顺序即叠加顺序。
    pub masks: Vec<ManualMask>,
}

impl Default for ManualMaskSegment {
    fn default() -> Self {
        Self {
            version: MANUAL_MASK_SEGMENT_VERSION,
            masks: Vec::new(),
        }
    }
}

impl ManualMaskSegment {
    #[must_use]
    pub fn new(masks: Vec<ManualMask>) -> Self {
        Self {
            version: MANUAL_MASK_SEGMENT_VERSION,
            masks,
        }
    }

    /// 段是否为空：只看有没有蒙版。新建的空蒙版可继续补画，必须保留，
    /// 不能因暂时没有来源就被归一掉（设计 §1）。只有 masks 数组为空才是缺段。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.masks.is_empty()
    }

    /// 段是否含 V3-14 自动选区语义（自动组成区／人物边界／保护）。
    /// 含任一项时文档须派生到 [`AUTO_SELECT_DOCUMENT_SCHEMA_VERSION`]。
    #[must_use]
    pub fn has_auto_select(&self) -> bool {
        self.masks.iter().any(|mask| {
            mask.boundary.is_some()
                || mask.protection.is_some()
                || mask.components.iter().any(|component| {
                    matches!(component.geometry, ComponentGeometry::Automatic { .. })
                })
        })
    }

    pub fn validate(&self, extent: (u32, u32), source: SourceKind) -> Result<(), ManualMaskError> {
        if self.version != MANUAL_MASK_SEGMENT_VERSION {
            return Err(ManualMaskError::SchemaVersion);
        }
        if self.masks.len() > MAX_MANUAL_MASKS {
            return Err(ManualMaskError::MaskCount);
        }
        let mut ids = std::collections::HashSet::new();
        for mask in &self.masks {
            if !ids.insert(mask.id) {
                return Err(ManualMaskError::DuplicateMaskId);
            }
            mask.validate_shape(extent, source)?;
        }
        Ok(())
    }

    /// 内容身份：名称、停用组件、人工笔画、整蒙版反选与全部参数都计入。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut out = vec!["manual_masks".to_string(), format!("v{}", self.version)];
        for mask in &self.masks {
            out.push(format!(
                "mask:{}:{}:en{}:inv{}",
                mask.id,
                escape(&mask.name),
                u8::from(mask.enabled),
                u8::from(mask.inverted)
            ));
            out.push(format!(
                "edge:{},{},{}",
                mask.edge.inset, mask.edge.smooth, mask.edge.feather
            ));
            for component in &mask.components {
                out.push(format!(
                    "c:{}:{}:{}:inv{}",
                    component.id,
                    component.blend.as_str(),
                    component.geometry.kind(),
                    u8::from(component.inverted)
                ));
                canonical_geometry(&mut out, &component.geometry);
                out.push(format!("c_en{}", u8::from(component.enabled)));
            }
            out.push(format!("refine:{}", mask.refine.len()));
            for stroke in &mask.refine {
                out.push(format!(
                    "rs:{}:{}:{}",
                    u8::from(stroke.erase),
                    canonical_f32(stroke.radius),
                    canonical_f32(stroke.feather)
                ));
                for path in &stroke.paths {
                    for point in path {
                        let _ = write!(
                            out.last_mut().unwrap(),
                            "/{},{}",
                            canonical_f32(point.x),
                            canonical_f32(point.y)
                        );
                    }
                    out.push(";".to_string());
                }
            }
            for (key, value) in mask.params.iter() {
                out.push(format!("p:{}={}", key, crate::plan::canonical_value(value)));
            }
            if let Some(boundary) = &mask.boundary {
                out.push(format!(
                    "bd:{}:{}",
                    boundary.object_id, boundary.develop_prefix
                ));
            }
            if let Some(protection) = &mask.protection {
                out.push(format!(
                    "pt:{}:{}",
                    protection.object_id, protection.develop_prefix
                ));
            }
        }
        out
    }

    /// 成像身份：只写实际影响像素的部分。停用蒙版、停用组件、中性参数不贡献。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        let mut out = vec![
            "manual_masks".to_string(),
            format!("op{}", MANUAL_MASK_OPERATOR_VERSION),
        ];
        for mask in &self.masks {
            if !mask.is_effective() {
                continue;
            }
            out.push(format!("m:{}:inv{}", mask.id, u8::from(mask.inverted)));
            if mask.param("color.saturation") != 0.0 {
                out.push("local_saturation:2".to_string());
            }
            if !mask.edge.is_neutral() {
                out.push(format!(
                    "e:{},{},{}",
                    mask.edge.inset, mask.edge.smooth, mask.edge.feather
                ));
            }
            for component in &mask.components {
                if !component.enabled || !component.geometry.is_effective() {
                    continue;
                }
                out.push(format!(
                    "ic:{}:{}:{}:inv{}",
                    component.id,
                    component.blend.as_str(),
                    component.geometry.kind(),
                    u8::from(component.inverted)
                ));
                match &component.geometry {
                    ComponentGeometry::Linear { start, end } => out.push(format!(
                        "l:{},{},{},{}",
                        canonical_f32(start.x),
                        canonical_f32(start.y),
                        canonical_f32(end.x),
                        canonical_f32(end.y)
                    )),
                    ComponentGeometry::Radial {
                        center,
                        radius_x,
                        radius_y,
                        feather,
                    } => out.push(format!(
                        "r:{},{},{},{},{}",
                        canonical_f32(center.x),
                        canonical_f32(center.y),
                        canonical_f32(*radius_x),
                        canonical_f32(*radius_y),
                        canonical_f32(*feather)
                    )),
                    ComponentGeometry::Lasso { points, feather } => {
                        out.push(format!("s:{}", canonical_f32(*feather)));
                        for point in points {
                            out.push(format!(
                                "{},{}",
                                canonical_f32(point.x),
                                canonical_f32(point.y)
                            ));
                        }
                    }
                    ComponentGeometry::Brush { strokes } => canonical_strokes(&mut out, strokes),
                    ComponentGeometry::ColorRange { object_id, .. } => {
                        out.push(format!("cr:{object_id}"));
                    }
                    ComponentGeometry::LuminanceRange { object_id, .. } => {
                        out.push(format!("lr:{object_id}"));
                    }
                    ComponentGeometry::Automatic {
                        object_id,
                        rule_version,
                        ..
                    } => {
                        // 覆盖内容由 range_binding.canonical 提供；这里只写解释版本与对象 ID。
                        out.push(format!("au:{object_id}:{rule_version}"));
                    }
                }
            }
            if !mask.refine.is_empty() {
                canonical_strokes(&mut out, &mask.refine);
            }
            if let Some(boundary) = &mask.boundary {
                out.push(format!("bd:{}", boundary.object_id));
            }
            if let Some(protection) = &mask.protection {
                out.push(format!("pt:{}", protection.object_id));
            }
            for key in MANUAL_MASK_PARAM_KEYS {
                let value = mask.param(key);
                if value != 0.0 {
                    out.push(format!("ip:{}={}", key, canonical_f32(value)));
                }
            }
        }
        out
    }
}

fn canonical_geometry(out: &mut Vec<String>, geometry: &ComponentGeometry) {
    match geometry {
        ComponentGeometry::Linear { start, end } => out.push(format!(
            "g:l:{},{},{},{}",
            canonical_f32(start.x),
            canonical_f32(start.y),
            canonical_f32(end.x),
            canonical_f32(end.y)
        )),
        ComponentGeometry::Radial {
            center,
            radius_x,
            radius_y,
            feather,
        } => out.push(format!(
            "g:r:{},{},{},{},{}",
            canonical_f32(center.x),
            canonical_f32(center.y),
            canonical_f32(*radius_x),
            canonical_f32(*radius_y),
            canonical_f32(*feather)
        )),
        ComponentGeometry::Lasso { points, feather } => {
            let mut s = format!("g:s:{}", canonical_f32(*feather));
            for p in points {
                let _ = write!(s, "/{},{}", canonical_f32(p.x), canonical_f32(p.y));
            }
            out.push(s);
        }
        ComponentGeometry::Brush { strokes } => canonical_strokes(out, strokes),
        ComponentGeometry::ColorRange {
            object_id,
            develop_prefix,
            recipe,
        }
        | ComponentGeometry::LuminanceRange {
            object_id,
            develop_prefix,
            recipe,
        } => {
            out.push(format!("g:range:{object_id}:{develop_prefix}"));
            if let Some(recipe) = recipe {
                out.push(format!("g:recipe:{}", recipe.canonical()));
            }
        }
        ComponentGeometry::Automatic {
            object_id,
            develop_prefix,
            selection,
            person_id,
            rule,
            rule_version,
        } => {
            out.push(format!(
                "g:auto:{object_id}:{develop_prefix}:{}:{person_id}:{rule}:{rule_version}",
                selection.as_str()
            ));
        }
    }
}

fn canonical_strokes(out: &mut Vec<String>, strokes: &[BrushStroke]) {
    for stroke in strokes {
        let mut s = format!(
            "b:{}:{}:{}",
            u8::from(stroke.erase),
            canonical_f32(stroke.radius),
            canonical_f32(stroke.feather)
        );
        for path in &stroke.paths {
            s.push('/');
            for (i, p) in path.iter().enumerate() {
                if i > 0 {
                    s.push(';');
                }
                let _ = write!(s, "{},{}", canonical_f32(p.x), canonical_f32(p.y));
            }
        }
        out.push(s);
    }
}

fn escape(text: &str) -> String {
    text.replace(':', "%3A").replace('|', "%7C")
}

pub(crate) fn canonical_f32(v: f32) -> u32 {
    // 与 local.rs 同一口径：负零并正零，非有限归零。
    if !v.is_finite() {
        return 0;
    }
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

/// 求值时要绑定的固定范围覆盖对象。服务层从档库加载并校验后传入。
#[derive(Debug, Clone, PartialEq)]
pub struct RangeBinding {
    pub object_id: String,
    pub coverage: CoverageMap,
}

// ---------- 求值器 ----------
// 所有执行路径（适窗分带、视口、原尺寸、导出）都调用同一个 CompiledMasks::weight_at，
// 再在各自的重采样之前叠加局部参数，保证预览与导出是同一套 S 网格语义（审阅 R6）。

/// 边缘调节的 8 方向 + 中心采样方向（单位向量，确定性可复现）。
const EDGE_SAMPLES: [(f32, f32); 8] = {
    let d = core::f32::consts::FRAC_1_SQRT_2;
    [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (d, d),
        (-d, d),
        (d, -d),
        (-d, -d),
    ]
};

/// 一次执行内编译好的手动蒙版表。空表没有任何贡献。
///
/// `ranges` 是编译入口绑定的固定覆盖对象，顺序与范围组件的 `object_index` 对应；
/// 服务层加载时已核对源身份/尺寸/版本/内容摘要，坏对象在编译期把对应蒙版标为 broken。
#[derive(Debug, Clone, Default)]
pub struct CompiledMasks {
    masks: Vec<CompiledMask>,
    ranges: Vec<CoverageMap>,
}

#[derive(Debug, Clone)]
pub struct CompiledMask {
    id: MaskId,
    components: Vec<CompiledComponent>,
    edge: EdgeAdjust,
    refine: Vec<BrushStroke>,
    inverted: bool,
    params: ParamSet,
    /// 人物边界上限 P′ 在 ranges 中的索引；缺对象时整张蒙版旁路。
    boundary: Option<usize>,
    /// 最终保护覆盖在 ranges 中的索引；缺对象时整张蒙版旁路。
    protection: Option<usize>,
    /// 有启用且有效的组成区（有效结果恰为零也算有来源，可反选得补集）。
    has_base_source: bool,
    /// 绑定缺失或校验失败时整张蒙版旁路；消费者（局部光色／LUT）一起旁路（审阅 R3）。
    broken: bool,
}

#[derive(Debug, Clone)]
struct CompiledComponent {
    id: ComponentId,
    blend: BlendOp,
    inverted: bool,
    geometry: CompiledComponentGeometry,
}

#[derive(Debug, Clone)]
enum CompiledComponentGeometry {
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
    Lasso {
        points: Vec<GradientEnd>,
        feather: f32,
    },
    /// 画笔组成区：按源坐标顺序合成的加画/擦除笔画。
    Brush(Vec<BrushStroke>),
    /// 固定覆盖对象：求值时从 CompiledMasks.ranges 按索引取值。
    Range(usize),
    /// V3-14 自动选区覆盖：与 Range 同语义，仅种类不同（边界/保护在蒙版级另处理）。
    Automatic(usize),
}

impl CompiledComponentGeometry {
    fn weight(&self, x: f32, y: f32, ranges: &[CoverageMap]) -> f32 {
        match self {
            Self::Linear { start, end } => crate::local::linear_weight(*start, *end, x, y),
            Self::Radial {
                center,
                radius_x,
                radius_y,
                feather,
            } => crate::local::radial_weight(*center, *radius_x, *radius_y, *feather, x, y),
            Self::Lasso { points, feather } => lasso_weight(points, *feather, x, y),
            Self::Brush(strokes) => crate::local::compose_strokes(strokes, x, y),
            Self::Range(index) | Self::Automatic(index) => ranges
                .get(*index)
                .map_or(0.0, |coverage| coverage.weight_at(x, y)),
        }
    }
}

impl CompiledMasks {
    /// 从文档段编译；`ranges` 已按 object_id 对应、且已核对源尺寸。
    /// 缺失对象不静默当成空范围，而是把该蒙版标为 broken 旁路（fail closed，审阅 R3）。
    #[must_use]
    pub fn compile(segment: Option<&ManualMaskSegment>, ranges: &[RangeBinding]) -> Self {
        let Some(segment) = segment else {
            return Self::default();
        };
        let coverage: Vec<CoverageMap> = ranges.iter().map(|r| r.coverage.clone()).collect();
        let masks = segment
            .masks
            .iter()
            .map(|mask| compile_mask(mask, ranges))
            .collect();
        Self {
            masks,
            ranges: coverage,
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.masks.iter().all(|m| m.broken || !m.has_any_source())
    }

    /// 显示用：所有有效蒙版在 S 浮点坐标上的最终叠加覆盖（各蒙版权重相加后钳到 0..1）。
    /// 只走与成像同一份 [`CompiledMask::weight_at`] 求值器，不引入第二套覆盖语义；
    /// 供「黑白蒙版／彩色叠加」检查软边，绝不参与成像或导出。
    #[must_use]
    pub fn final_weight_at(&self, x: f32, y: f32) -> f32 {
        let mut total = 0.0f32;
        for mask in &self.masks {
            if mask.broken || !mask.has_any_source() {
                continue;
            }
            total += mask.weight_at(x, y, &self.ranges);
        }
        total.clamp(0.0, 1.0)
    }

    /// 有效蒙版数（未被旁路且有来源）。
    #[must_use]
    pub fn effective_count(&self) -> usize {
        self.masks
            .iter()
            .filter(|m| !m.broken && m.has_any_source())
            .count()
    }

    pub fn iter(&self) -> impl Iterator<Item = &CompiledMask> {
        self.masks.iter()
    }

    /// 指定蒙版在 S 浮点坐标上的最终覆盖权重（含组合、边缘、修边与整蒙版反选）。
    #[must_use]
    pub fn weight_at(&self, index: usize, x: f32, y: f32) -> f32 {
        self.masks
            .get(index)
            .map_or(0.0, |mask| mask.weight_at(x, y, &self.ranges))
    }

    /// V4-16：单个组成区在 S 浮点坐标上的自身覆盖权重（含该组件反选；
    /// 不含与其他组件的组合、蒙版边缘、补擦、整蒙版反选与保护）。
    #[must_use]
    pub fn component_weight_at(
        &self,
        mask_index: usize,
        component_id: ComponentId,
        x: f32,
        y: f32,
    ) -> f32 {
        let Some(mask) = self.masks.get(mask_index) else {
            return 0.0;
        };
        if mask.broken {
            return 0.0;
        }
        let Some(component) = mask
            .components
            .iter()
            .find(|component| component.id == component_id)
        else {
            return 0.0;
        };
        let mut w = component.geometry.weight(x, y, &self.ranges);
        if component.inverted {
            w = 1.0 - w;
        }
        w.clamp(0.0, 1.0)
    }

    /// 累计所有有效蒙版在第 `index` 个 S 像素上的指数贡献（明暗三项）与颜色增益，
    /// 供成像内核在重采样之前统一叠加。返回 `(exponent, [r,g,b] 颜色乘子)`。
    ///
    /// `luma` 是进入局部步骤的线性亮度；`monochrome` 为全局黑白开关——开启时旁路
    /// 局部色温/色调/饱和度（保留值），明暗仍生效（设计 §4）。
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn local_at(&self, x: f32, y: f32, luma: f32, monochrome: bool) -> (f32, [f32; 3]) {
        let (exponent, color, _) = self.local_effect_at(x, y, luma, monochrome);
        (exponent, color)
    }

    pub(crate) fn local_effect_at(
        &self,
        x: f32,
        y: f32,
        luma: f32,
        monochrome: bool,
    ) -> (f32, [f32; 3], f32) {
        let mut exponent = 0.0f32;
        let mut color = [1.0f32; 3];
        let mut chroma = 1.0f32;
        for mask in &self.masks {
            if mask.broken || !mask.has_any_source() {
                continue;
            }
            let w = mask.weight_at(x, y, &self.ranges);
            if w <= 0.0 {
                continue;
            }
            // 明暗三项：与旧局部区共用同一指数响应（曝光 + 高光 + 阴影）。
            let ev = mask.param("exposure.ev");
            let highlights = mask.param("tone.highlights");
            let shadows = mask.param("tone.shadows");
            let mut exp = ev;
            if highlights != 0.0 {
                exp += 0.50 * highlights * local_smoothstep(0.45, 0.80, luma);
            }
            if shadows != 0.0 {
                exp += 0.55 * shadows * (1.0 - local_smoothstep(0.08, 0.35, luma));
            }
            exponent += w * exp;
            if monochrome {
                continue;
            }
            // 色温/色调/饱和度：V3-08 同向同单位的工作色彩算子，按权重混合。
            let temperature = mask.param("color.temperature") * w;
            let tint = mask.param("color.tint") * w;
            let saturation = mask.param("color.saturation") * w;
            let warm = temperature;
            let cool = -temperature;
            color[0] *= 1.0 + 0.10 * warm.max(0.0) + 0.05 * tint.max(0.0);
            color[1] *= 1.0 + 0.02 * tint.min(0.0);
            color[2] *= 1.0 + 0.10 * cool.max(0.0) + 0.05 * tint.min(0.0).abs();
            chroma *= 1.0 + saturation;
        }
        (exponent, color, chroma)
    }
}

impl CompiledMask {
    #[must_use]
    pub fn id(&self) -> MaskId {
        self.id
    }

    #[must_use]
    pub const fn is_broken(&self) -> bool {
        self.broken
    }

    #[must_use]
    pub fn param(&self, key: &str) -> f32 {
        spec_for_str(key).map_or(0.0, |spec| self.params.f32(&spec.key))
    }

    #[must_use]
    fn has_any_source(&self) -> bool {
        self.has_base_source || !self.refine.is_empty()
    }

    #[must_use]
    fn weight_at(&self, x: f32, y: f32, ranges: &[CoverageMap]) -> f32 {
        // 空蒙版恒空：无有效组成区、也无人工笔画时，即使反选也不铺满（审阅 R5）。
        if self.broken || !self.has_any_source() {
            return 0.0;
        }
        let base = self.base_weight(x, y, ranges);
        let edged = self.apply_edge(base, x, y, ranges);
        let refined = crate::local::compose_strokes_from(edged, &self.refine, x, y);
        // V3-14：人物边界 P′ 用 min 而非相乘，避免半透明软边被重复衰减
        // （审阅 R2：人物边缘与部位均为 0.5 时仍得 0.5）。
        let limited = match self.boundary.and_then(|i| ranges.get(i)) {
            Some(coverage) => refined.min(coverage.weight_at(x, y)),
            None => refined,
        };
        let final_weight = limited.clamp(0.0, 1.0);
        let weighed = if self.inverted {
            1.0 - final_weight
        } else {
            final_weight
        };
        // V3-14：最终保护在反选之后乘 (1−protection)，全保护处恒为 0。
        match self.protection.and_then(|i| ranges.get(i)) {
            Some(coverage) => weighed * (1.0 - coverage.weight_at(x, y)),
            None => weighed,
        }
    }

    /// 组成区按列表顺序从空范围求值（审阅 R5）。
    fn base_weight(&self, x: f32, y: f32, ranges: &[CoverageMap]) -> f32 {
        let mut accum = 0.0f32;
        for component in &self.components {
            let mut w = component.geometry.weight(x, y, ranges);
            if component.inverted {
                w = 1.0 - w;
            }
            let w = w.clamp(0.0, 1.0);
            accum = match component.blend {
                BlendOp::Add => accum + (1.0 - accum) * w,
                BlendOp::Subtract => accum * (1.0 - w),
                BlendOp::Intersect => accum * w,
            };
        }
        accum.clamp(0.0, 1.0)
    }

    /// 边缘调节：内缩/外扩用围绕 0.5 的仿射，平滑/羽化用 8 方向 + 中心邻域采样。
    /// 全部为零时原权重逐位不变（设计 §2）。采样算子在预览与导出两条路径共享。
    #[allow(
        clippy::cast_precision_loss,
        reason = "边缘尺度是有界小整数，转 f32 精确"
    )]
    fn apply_edge(&self, base: f32, x: f32, y: f32, ranges: &[CoverageMap]) -> f32 {
        if self.edge.is_neutral() {
            return base;
        }
        let inset = f32::from(self.edge.inset);
        let smooth = f32::from(self.edge.smooth);
        let feather = f32::from(self.edge.feather);
        let mut w = (base - 0.5) * (1.0 + inset / 128.0) + 0.5;
        let blend = ((smooth + feather) / (smooth + feather + 8.0)).clamp(0.0, 0.9);
        if blend > 0.0 {
            let radius = (smooth.max(feather) / 4.0).max(1.0);
            let mut neighbor_sum = 0.0f32;
            for (dx, dy) in EDGE_SAMPLES {
                neighbor_sum += self.base_weight(x + dx * radius, y + dy * radius, ranges);
            }
            let avg = neighbor_sum / EDGE_SAMPLES.len() as f32;
            w = w * (1.0 - blend) + avg * blend;
        }
        w.clamp(0.0, 1.0)
    }
}

fn local_smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 套索权重：偶奇规则判内外，feather 控制边界软过渡（feather=0 为硬边）。
fn lasso_weight(points: &[GradientEnd], feather: f32, x: f32, y: f32) -> f32 {
    if points.len() < 3 {
        return 0.0;
    }
    let mut inside = false;
    let mut j = points.len() - 1;
    for i in 0..points.len() {
        let (pi, pj) = (points[i], points[j]);
        if (pi.y > y) != (pj.y > y) && x < (pj.x - pi.x) * (y - pi.y) / (pj.y - pi.y) + pi.x {
            inside = !inside;
        }
        j = i;
    }
    if feather <= 0.0 {
        return f32::from(u8::from(inside));
    }
    let mut nearest = f32::INFINITY;
    for pair in points.windows(2) {
        nearest = nearest.min(distance_to_segment(x, y, pair[0], pair[1]));
    }
    nearest = nearest.min(distance_to_segment(
        x,
        y,
        *points.last().unwrap(),
        points[0],
    ));
    let signed = if inside { nearest } else { -nearest };
    (0.5 + signed / (2.0 * feather)).clamp(0.0, 1.0)
}

fn distance_to_segment(px: f32, py: f32, a: GradientEnd, b: GradientEnd) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let denom = dx * dx + dy * dy;
    if denom == 0.0 {
        return ((px - a.x) * (px - a.x) + (py - a.y) * (py - a.y)).sqrt();
    }
    let t = (((px - a.x) * dx + (py - a.y) * dy) / denom).clamp(0.0, 1.0);
    ((px - a.x - t * dx) * (px - a.x - t * dx) + (py - a.y - t * dy) * (py - a.y - t * dy)).sqrt()
}

fn compile_mask(mask: &ManualMask, ranges: &[RangeBinding]) -> CompiledMask {
    let mut components = Vec::new();
    let mut broken = false;
    // FIX09 T01：顶层蒙版开关此前未参与编译，停用的蒙版仍被 local_at 计入曝光，
    // 适窗路径尤其明显。停用时不收集任何组成区来源，使 has_any_source() 为 false，
    // 三条路径一致跳过其贡献；参数与绑定随编辑保留供重新启用。
    let mask_enabled = mask.enabled;
    let mut has_base_source = false;
    for component in &mask.components {
        if !mask_enabled || !component.enabled || !component.geometry.is_effective() {
            continue;
        }
        has_base_source = true;
        let geometry = match &component.geometry {
            ComponentGeometry::Linear { start, end } => CompiledComponentGeometry::Linear {
                start: *start,
                end: *end,
            },
            ComponentGeometry::Radial {
                center,
                radius_x,
                radius_y,
                feather,
            } => CompiledComponentGeometry::Radial {
                center: *center,
                radius_x: *radius_x,
                radius_y: *radius_y,
                feather: *feather,
            },
            ComponentGeometry::Lasso { points, feather } => CompiledComponentGeometry::Lasso {
                points: points.clone(),
                feather: *feather,
            },
            ComponentGeometry::Brush { strokes } => {
                CompiledComponentGeometry::Brush(strokes.clone())
            }
            ComponentGeometry::ColorRange { object_id, .. }
            | ComponentGeometry::LuminanceRange { object_id, .. } => {
                if let Some(index) = ranges.iter().position(|r| r.object_id == *object_id) {
                    CompiledComponentGeometry::Range(index)
                } else {
                    broken = true;
                    CompiledComponentGeometry::Range(usize::MAX)
                }
            }
            ComponentGeometry::Automatic { object_id, .. } => {
                if let Some(index) = ranges.iter().position(|r| r.object_id == *object_id) {
                    CompiledComponentGeometry::Automatic(index)
                } else {
                    broken = true;
                    CompiledComponentGeometry::Automatic(usize::MAX)
                }
            }
        };
        components.push(CompiledComponent {
            id: component.id,
            blend: component.blend,
            inverted: component.inverted,
            geometry,
        });
    }
    let mut resolve_cover = |cover: &Option<AutoCoverRef>| -> Option<usize> {
        let reference = cover.as_ref()?;
        if let Some(index) = ranges
            .iter()
            .position(|r| r.object_id == reference.object_id)
        {
            Some(index)
        } else {
            broken = true;
            Some(usize::MAX)
        }
    };
    let boundary = if mask_enabled {
        resolve_cover(&mask.boundary)
    } else {
        None
    };
    let protection = if mask_enabled {
        resolve_cover(&mask.protection)
    } else {
        None
    };
    CompiledMask {
        id: mask.id,
        components,
        edge: mask.edge,
        refine: if mask_enabled {
            mask.refine.clone()
        } else {
            Vec::new()
        },
        inverted: mask.inverted,
        params: mask.params.clone(),
        boundary,
        protection,
        has_base_source,
        broken,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manual_mask_range::RangeKind;
    use crate::param::{ParamValue, SourceKind};

    fn point(x: f32, y: f32) -> GradientEnd {
        GradientEnd { x, y }
    }

    fn linear_component(id: u32) -> MaskComponent {
        MaskComponent {
            id,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Linear {
                start: point(0.0, 0.0),
                end: point(10.0, 0.0),
            },
        }
    }

    fn mask(id: u32, components: Vec<MaskComponent>) -> ManualMask {
        ManualMask {
            id,
            name: format!("蒙版{id}"),
            enabled: true,
            components,
            edge: EdgeAdjust::NEUTRAL,
            refine: Vec::new(),
            inverted: false,
            params: ParamSet::new(),
            boundary: None,
            protection: None,
        }
    }

    #[test]
    fn old_shape_document_has_no_manual_masks_effect() {
        // 空段不贡献内容身份之外的字节；归一后应被过滤为缺段。
        let seg = ManualMaskSegment::default();
        assert!(seg.is_empty());
        assert_eq!(seg.version, MANUAL_MASK_SEGMENT_VERSION);
    }

    #[test]
    fn empty_mask_stays_empty_even_when_inverted() {
        let mut m = mask(1, Vec::new());
        m.inverted = true;
        assert!(!m.has_source());
        // 求值时由 has_source 门控，反选不把空蒙版铺满（R5）。
    }

    #[test]
    fn validate_rejects_duplicate_ids_and_empty_name() {
        let mut seg = ManualMaskSegment::new(vec![
            mask(1, vec![linear_component(1)]),
            mask(1, vec![linear_component(2)]),
        ]);
        assert_eq!(
            seg.validate((100, 100), SourceKind::Ordinary),
            Err(ManualMaskError::DuplicateMaskId)
        );
        seg.masks[1].id = 2;
        seg.masks[0].name.clear();
        assert_eq!(
            seg.validate((100, 100), SourceKind::Ordinary),
            Err(ManualMaskError::EmptyName)
        );
    }

    #[test]
    fn validate_rejects_unknown_param_key_and_bad_range() {
        let mut m = mask(1, vec![linear_component(1)]);
        let _ = m.params.insert(
            &spec_for_str("tone.contrast").unwrap().key,
            ParamValue::F32(0.5),
            SourceKind::Ordinary,
        );
        assert_eq!(
            m.validate_shape((100, 100), SourceKind::Ordinary),
            Err(ManualMaskError::ParamKey)
        );
        let mut m2 = mask(2, vec![linear_component(1)]);
        m2.edge.feather = 2000;
        assert_eq!(
            m2.validate_shape((100, 100), SourceKind::Ordinary),
            Err(ManualMaskError::EdgeRange)
        );
    }

    #[test]
    fn canonical_is_stable_and_separates_content_from_imaging() {
        let mut m = mask(1, vec![linear_component(1)]);
        m.name = "天空".to_string();
        let seg = ManualMaskSegment::new(vec![m]);
        let a = seg.canonical();
        let b = seg.canonical();
        assert_eq!(a, b, "内容身份稳定");
        // 改名只改内容身份，不改成像身份。
        let imaging_before = seg.imaging_canonical();
        let mut renamed = seg.clone();
        renamed.masks[0].name = "改名".to_string();
        assert_eq!(imaging_before, renamed.imaging_canonical(), "改名不改成像");
        assert_ne!(a, renamed.canonical(), "改名改内容身份");
    }

    #[test]
    fn imaging_canonical_skips_disabled_component_and_neutral_param() {
        let mut m = mask(1, vec![linear_component(1), linear_component(2)]);
        m.components[1].enabled = false;
        let seg = ManualMaskSegment::new(vec![m]);
        let imaging = seg.imaging_canonical();
        assert_eq!(imaging.iter().filter(|s| s.starts_with("ic:")).count(), 1);
    }

    fn compiled(segment: &ManualMaskSegment) -> CompiledMasks {
        CompiledMasks::compile(Some(segment), &[])
    }

    #[test]
    fn blend_composition_follows_order() {
        // 两个线性渐变相加：a+(1-a)b；在 x=5 处各 0.5，合成 0.75。
        let seg = ManualMaskSegment::new(vec![mask(
            1,
            vec![linear_component(1), linear_component(2)],
        )]);
        let masks = compiled(&seg);
        assert_eq!(masks.effective_count(), 1);
        let w = masks.weight_at(0, 5.0, 0.0);
        assert!((w - 0.75).abs() < 1e-5, "相加 {w}");

        // 第二项减去：a(1-b)，5 处 0.5*(1-0.5)=0.25。
        let mut subtract = linear_component(2);
        subtract.blend = BlendOp::Subtract;
        let seg = ManualMaskSegment::new(vec![mask(1, vec![linear_component(1), subtract])]);
        let w = compiled(&seg).weight_at(0, 5.0, 0.0);
        assert!((w - 0.25).abs() < 1e-5, "相减 {w}");

        // 第二项相交：ab，0.25。
        let mut intersect = linear_component(2);
        intersect.blend = BlendOp::Intersect;
        let seg = ManualMaskSegment::new(vec![mask(1, vec![linear_component(1), intersect])]);
        let w = compiled(&seg).weight_at(0, 5.0, 0.0);
        assert!((w - 0.25).abs() < 1e-5, "相交 {w}");
    }

    #[test]
    fn invert_of_effective_zero_gives_complement_but_empty_stays_empty() {
        // 有效线性区在起点侧为 0，反选得到补集 1。
        let mut m = mask(1, vec![linear_component(1)]);
        m.inverted = true;
        let seg = ManualMaskSegment::new(vec![m]);
        let w = compiled(&seg).weight_at(0, 0.0, 0.0);
        assert!((w - 1.0).abs() < 1e-5, "有效零反选得补集 {w}");

        // 无来源的蒙版反选仍恒空（R5）。
        let mut empty = mask(2, Vec::new());
        empty.inverted = true;
        let seg = ManualMaskSegment::new(vec![empty]);
        assert_eq!(compiled(&seg).weight_at(0, 5.0, 0.0), 0.0);
    }

    #[test]
    fn component_invert_and_disabled_first_recompute() {
        // 组件反选：线性 0.5 → 0.5（中点），在 x=0 处 0→1。
        let mut c = linear_component(1);
        c.inverted = true;
        let seg = ManualMaskSegment::new(vec![mask(1, vec![c])]);
        assert!((compiled(&seg).weight_at(0, 0.0, 0.0) - 1.0).abs() < 1e-5);

        // 停用首项后从剩余项重算：第二项单独成为首项，add 从空范围得 b。
        let mut first = linear_component(1);
        first.enabled = false;
        let seg = ManualMaskSegment::new(vec![mask(1, vec![first, linear_component(2)])]);
        assert!((compiled(&seg).weight_at(0, 5.0, 0.0) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn broken_range_mask_is_bypassed() {
        let component = MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::ColorRange {
                object_id: "missing".to_string(),
                develop_prefix: "p1".to_string(),
                recipe: None,
            },
        };
        let seg = ManualMaskSegment::new(vec![mask(1, vec![component])]);
        let masks = compiled(&seg);
        assert!(masks.iter().next().unwrap().is_broken());
        assert_eq!(masks.weight_at(0, 5.0, 0.0), 0.0, "坏蒙版旁路");
        assert_eq!(masks.effective_count(), 0);
    }

    #[test]
    fn lasso_odd_even_and_ids() {
        let lasso = MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Lasso {
                points: vec![
                    point(0.0, 0.0),
                    point(10.0, 0.0),
                    point(10.0, 10.0),
                    point(0.0, 10.0),
                ],
                feather: 0.0,
            },
        };
        let m = mask(7, vec![lasso]);
        assert_eq!(m.id, 7);
        let seg = ManualMaskSegment::new(vec![m]);
        let masks = compiled(&seg);
        assert_eq!(masks.iter().next().unwrap().id(), 7);
        assert_eq!(masks.weight_at(0, 5.0, 5.0), 1.0, "内部");
        assert_eq!(masks.weight_at(0, 15.0, 5.0), 0.0, "外部");
    }

    #[test]
    fn edge_neutral_preserves_weight() {
        let mut m = mask(1, vec![linear_component(1)]);
        m.edge = EdgeAdjust::NEUTRAL;
        let seg = ManualMaskSegment::new(vec![m]);
        let w_neutral = compiled(&seg).weight_at(0, 5.0, 0.0);
        assert!((w_neutral - 0.5).abs() < 1e-5);
    }

    fn coverage_binding(object_id: &str, samples: Vec<f32>) -> RangeBinding {
        let reference = crate::manual_mask_range::RangeObjectRef {
            object_id: object_id.to_string(),
            kind: RangeKind::Auto(crate::manual_mask_range::AutoSelectKind::Hair),
            schema: crate::RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "ab".to_string(),
            source_size: (2, 1),
            rect: crate::analysis::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 2,
                y1: 1,
            },
            width: 2,
            height: 1,
            content_id: String::new(),
            geometry_interpretation: crate::RANGE_GEOMETRY_VERSION,
            object_version: crate::AUTO_REGION_RULE_VERSION,
        };
        let coverage =
            crate::manual_mask_range::build_range_coverage(&reference, 2, 1, samples.into())
                .unwrap();
        RangeBinding {
            object_id: object_id.to_string(),
            coverage,
        }
    }

    fn automatic_component(object_id: &str, person_id: &str) -> MaskComponent {
        MaskComponent {
            id: 1,
            enabled: true,
            blend: BlendOp::Add,
            inverted: false,
            geometry: ComponentGeometry::Automatic {
                object_id: object_id.to_string(),
                develop_prefix: "dev".to_string(),
                selection: crate::AutoSelectKind::Hair,
                person_id: person_id.to_string(),
                rule: "hair-v1".to_string(),
                rule_version: crate::AUTO_REGION_RULE_VERSION,
            },
        }
    }

    #[test]
    fn automatic_mask_reads_coverage_from_binding() {
        // 自动区覆盖来自注入的 range binding；两处入口共用同一求值器。
        let seg = ManualMaskSegment::new(vec![mask(1, vec![automatic_component("hair", "p1")])]);
        let ranges = vec![coverage_binding("hair", vec![0.25, 0.75])];
        let masks = CompiledMasks::compile(Some(&seg), &ranges);
        // 源像素中心采样（0.5 与 1.5）对应两列样点。
        assert_eq!(masks.weight_at(0, 0.5, 0.0), 0.25);
        assert_eq!(masks.weight_at(0, 1.5, 0.0), 0.75);
        // 显示用汇总走同一求值器。
        assert_eq!(masks.final_weight_at(0.5, 0.0), 0.25);
    }

    #[test]
    fn automatic_mask_missing_binding_bypasses_whole_mask() {
        let seg = ManualMaskSegment::new(vec![mask(1, vec![automatic_component("hair", "p1")])]);
        let masks = CompiledMasks::compile(Some(&seg), &[]);
        assert!(masks.iter().next().unwrap().is_broken());
        assert_eq!(masks.weight_at(0, 0.0, 0.0), 0.0);
    }

    #[test]
    fn boundary_uses_min_not_multiply_for_half_coverage() {
        // 审阅 R2：人物边界与部位均为 0.5，未修边时结果仍为 0.5（min），不是 0.25。
        let mut m = mask(1, vec![automatic_component("hair", "p1")]);
        m.boundary = Some(AutoCoverRef {
            object_id: "boundary".to_string(),
            develop_prefix: "dev".to_string(),
        });
        let seg = ManualMaskSegment::new(vec![m]);
        let ranges = vec![
            coverage_binding("hair", vec![0.5, 0.5]),
            coverage_binding("boundary", vec![0.5, 0.5]),
        ];
        let masks = CompiledMasks::compile(Some(&seg), &ranges);
        assert_eq!(masks.weight_at(0, 0.0, 0.0), 0.5, "半覆盖软边只衰减一次");
    }

    #[test]
    fn boundary_limits_outside_weight() {
        let mut m = mask(1, vec![automatic_component("hair", "p1")]);
        m.boundary = Some(AutoCoverRef {
            object_id: "boundary".to_string(),
            develop_prefix: "dev".to_string(),
        });
        let seg = ManualMaskSegment::new(vec![m]);
        // 部位覆盖 0.9，人物边界 0.2 → min 得 0.2。
        let ranges = vec![
            coverage_binding("hair", vec![0.9, 0.9]),
            coverage_binding("boundary", vec![0.2, 0.2]),
        ];
        let masks = CompiledMasks::compile(Some(&seg), &ranges);
        assert_eq!(masks.weight_at(0, 0.0, 0.0), 0.2);
    }

    #[test]
    fn protection_applies_after_invert_at_half() {
        // spec：半透明发丝点反选后 0.5，一半保护 → 0.5*(1−0.5)=0.25。
        let mut m = mask(1, vec![automatic_component("hair", "p1")]);
        m.inverted = true;
        m.protection = Some(AutoCoverRef {
            object_id: "protect".to_string(),
            develop_prefix: "dev".to_string(),
        });
        let seg = ManualMaskSegment::new(vec![m]);
        let ranges = vec![
            coverage_binding("hair", vec![0.5, 0.5]),
            coverage_binding("protect", vec![0.5, 0.5]),
        ];
        let masks = CompiledMasks::compile(Some(&seg), &ranges);
        assert_eq!(masks.weight_at(0, 0.0, 0.0), 0.25, "反选后保护相乘");
    }

    #[test]
    fn full_protection_zeroes_weight() {
        let mut m = mask(1, vec![automatic_component("hair", "p1")]);
        m.protection = Some(AutoCoverRef {
            object_id: "protect".to_string(),
            develop_prefix: "dev".to_string(),
        });
        let seg = ManualMaskSegment::new(vec![m]);
        let ranges = vec![
            coverage_binding("hair", vec![0.9, 0.9]),
            coverage_binding("protect", vec![1.0, 1.0]),
        ];
        let masks = CompiledMasks::compile(Some(&seg), &ranges);
        assert_eq!(masks.weight_at(0, 0.0, 0.0), 0.0, "全保护处保持原样");
    }

    #[test]
    fn missing_boundary_or_protection_bypasses_mask() {
        let mut m = mask(1, vec![automatic_component("hair", "p1")]);
        m.boundary = Some(AutoCoverRef {
            object_id: "missing-boundary".to_string(),
            develop_prefix: "dev".to_string(),
        });
        let seg = ManualMaskSegment::new(vec![m]);
        let ranges = vec![coverage_binding("hair", vec![0.9, 0.9])];
        let masks = CompiledMasks::compile(Some(&seg), &ranges);
        assert!(masks.iter().next().unwrap().is_broken(), "坏边界整张旁路");
    }

    #[test]
    fn automatic_component_requires_person_id() {
        let component = automatic_component("hair", "");
        let mut m = mask(1, vec![component]);
        m.components[0].geometry = ComponentGeometry::Automatic {
            object_id: "hair".to_string(),
            develop_prefix: "dev".to_string(),
            selection: crate::AutoSelectKind::Hair,
            person_id: String::new(),
            rule: "hair-v1".to_string(),
            rule_version: crate::AUTO_REGION_RULE_VERSION,
        };
        assert_eq!(
            m.validate_shape((100, 100), SourceKind::Ordinary),
            Err(ManualMaskError::MissingPersonId)
        );
    }

    #[test]
    fn has_auto_select_detects_automatic_semantics() {
        let manual = ManualMaskSegment::new(vec![mask(1, vec![linear_component(1)])]);
        assert!(!manual.has_auto_select());
        let automatic =
            ManualMaskSegment::new(vec![mask(1, vec![automatic_component("hair", "p1")])]);
        assert!(automatic.has_auto_select());
        let mut with_boundary = ManualMaskSegment::new(vec![mask(1, vec![linear_component(1)])]);
        with_boundary.masks[0].boundary = Some(AutoCoverRef {
            object_id: "b".to_string(),
            develop_prefix: "d".to_string(),
        });
        assert!(with_boundary.has_auto_select());
    }
}
