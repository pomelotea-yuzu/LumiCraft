//! V3-21 · 景深与动态模糊：一段一个景深、一个动态模糊，焦点/修正/保护存源图 S。
//!
//! 分工：本模块只定义「一段模糊是什么、怎样严格校验、怎样进身份、深度新解释怎样编码」。
//! 不打开文件、不调用模型、不读源路径、不做像素求值（算子见 `photo_blur_ops`）。
//!
//! 坐标口径（设计 §3）：
//! - 焦点、深度区间、前后景修正、作用范围与保护都存方向校正后的源图 S；
//! - 动态模糊的方向角与径向中心存构图后、照片层放置前的完整照片，中心归一化。
//!
//! 深度新解释（设计 §3）：`0` 码仅表示无效，有效的最远端写 `1`，最近端写 `65535`；
//! 与旧 `lens_blur` 的"归一化 0 写成无效码"不同，靠解释版本区分，旧对象原样保留。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    clippy::missing_errors_doc,
    clippy::struct_excessive_bools,
    reason = "坐标/百分比/定点深度换算与逐份校验集中在纯数据模块，改写反而降低可读性"
)]

use serde::{Deserialize, Serialize};

use crate::plan::digest;

/// V3-21 文档 schema：带合法 `photo_blur` 段时写 v25（当前最高，高于创意风格 v24）。
pub const PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION: u32 = 25;
/// V3-21 存档引擎标签。成像语义按基础计算，两步骤由配方在下游追加算子版本。
pub const PHOTO_BLUR_ENGINE_VERSION: &str = "0.27.0";
/// V4-15 修正解释的文档 schema：段版本 2 时写 v31（高于创意风格 v2 的 v30）。
pub const PHOTO_BLUR_V2_DOCUMENT_SCHEMA_VERSION: u32 = 31;
/// V4-15 修正解释的存档引擎标签：旧镜头虚化先于拖影、采用新版景深才替换旧槽。
pub const PHOTO_BLUR_V2_ENGINE_VERSION: &str = "0.35.0";
/// 段版本：未知版本在归一前先拒绝，不伪装成空段。
pub const PHOTO_BLUR_SEGMENT_VERSION: u32 = 1;
/// V4-15：修正后的段版本（源图映射覆盖、清晰修正替代自动权重、共用执行顺序）。
pub const PHOTO_BLUR_V2_SEGMENT_VERSION: u32 = 2;
/// 景深与动态模糊算子的持久版本，进成像身份。语义变化必须升此版本。
pub const PHOTO_BLUR_OPERATOR_VERSION: u32 = 1;
/// V4-15：修正解释的算子版本，进成像身份。
pub const PHOTO_BLUR_V2_OPERATOR_VERSION: u32 = 2;
/// 新深度对象格式版本：解释、栅格布局或编码变化都要递增。
pub const DEPTH_OBJECT_VERSION_V2: u32 = 2;
/// 新深度解释版本（模型 + 预处理 + 归一化 + 有效标志的整体版本）。
pub const DEPTH_INTERPRETATION_V2: u32 = 2;

/// 强度上限，整数百分比 0…100。
pub const BLUR_STRENGTH_MAX: u8 = 100;
/// 首次启用的默认强度。
pub const DEFAULT_BLUR_STRENGTH: u8 = 50;
/// 位置/长度/衰减的千分刻度（0…1000）。
pub const BLUR_TICKS: u16 = 1000;
/// 单段最多有序修正笔数。
pub const MAX_DOF_CORRECTIONS: usize = 256;

/// 段或对象的校验失败原因，只作稳定诊断码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhotoBlurError {
    /// 段版本未知。
    UnsupportedSegmentVersion(u32),
    /// 深度对象版本未知（只接受新解释 v2）。
    UnsupportedDepthObjectVersion(u32),
    /// 深度解释版本未知。
    UnsupportedInterpretation(u32),
    /// 强度越出 0…100。
    StrengthOutOfRange,
    /// 坐标非有限或越出 [0,1]。
    CoordOutOfRange,
    /// 焦深越出 [0,1]。
    FocusDepthOutOfRange,
    /// 清晰宽度越出 [0,1]。
    WidthOutOfRange,
    /// 过渡越出 [0,1]。
    TransitionOutOfRange,
    /// 千分刻度越出 0…1000。
    TickOutOfRange,
    /// 角度非有限或越出 −360…360。
    AngleOutOfRange,
    /// 笔迹为空或含非有限坐标/非法半径。
    InvalidCorrection,
    /// 修正笔数超过上限。
    TooManyCorrections,
    /// 深度对象栅格尺寸为 0 或超上限、有效矩形非法。
    BadRaster,
    /// 新旧景深同时存在（旧 `lens_blur` 与新景深段冲突）。
    DepthOfFieldConflict,
    /// V4-15/13：调用方取消（分段检查命中）。
    Cancelled,
}

impl core::fmt::Display for PhotoBlurError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedSegmentVersion(v) => write!(f, "photo_blur.segment_version ({v})"),
            Self::UnsupportedDepthObjectVersion(v) => write!(f, "photo_blur.object_version ({v})"),
            Self::UnsupportedInterpretation(v) => write!(f, "photo_blur.interpretation ({v})"),
            Self::StrengthOutOfRange => f.write_str("photo_blur.strength"),
            Self::CoordOutOfRange => f.write_str("photo_blur.coord"),
            Self::FocusDepthOutOfRange => f.write_str("photo_blur.focus_depth"),
            Self::WidthOutOfRange => f.write_str("photo_blur.width"),
            Self::TransitionOutOfRange => f.write_str("photo_blur.transition"),
            Self::TickOutOfRange => f.write_str("photo_blur.tick"),
            Self::AngleOutOfRange => f.write_str("photo_blur.angle"),
            Self::InvalidCorrection => f.write_str("photo_blur.correction"),
            Self::TooManyCorrections => f.write_str("photo_blur.correction_count"),
            Self::BadRaster => f.write_str("photo_blur.raster"),
            Self::DepthOfFieldConflict => f.write_str("photo_blur.dof_conflict"),
            Self::Cancelled => f.write_str("photo_blur.cancelled"),
        }
    }
}

impl std::error::Error for PhotoBlurError {}

/// 景深来源：自动围绕焦深判断远近，手工从全清晰开始直接指定前后景。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DepthSource {
    Auto,
    Manual,
}

/// 散景形状：同一外接半径内按光圈区域采样。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BokehShape {
    Circle,
    Hexagon,
}

/// 动态模糊模式：方向沿固定轴，径向沿中心射线（变焦拖影）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionMode {
    Directional,
    Radial,
}

/// 一处前后景修正的目标：前景、背景、清晰或擦回当前基础判断。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CorrectionKind {
    Foreground,
    Background,
    Clear,
    Erase,
}

/// 作用范围是全图还是局部画入。局部空范围权重为零，切回全图须明确选择。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageMode {
    Whole,
    Local,
}

/// 一层覆盖：不可变蒙版副本 + 反选 + 边缘补擦（复用取样修复的副本方式）。
///
/// 复制后两边独立，原蒙版重算、同步替换或删除不改动这里。`cover` 引用不可变覆盖对象，
/// 不带局部光色；`refine` 的软边只算一次。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlurCoverage {
    pub mode: CoverageMode,
    /// 借用的不可变覆盖对象；`None` 表示没有从蒙版复制基础覆盖。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<crate::AutoCoverRef>,
    /// 复制组成顺序时是否反选。
    #[serde(default)]
    pub invert: bool,
    /// 边缘调节与人工补画/擦除。
    #[serde(default)]
    pub refine: crate::CoverageRefine,
}

impl Default for BlurCoverage {
    fn default() -> Self {
        Self {
            mode: CoverageMode::Whole,
            cover: None,
            invert: false,
            refine: crate::CoverageRefine::default(),
        }
    }
}

impl BlurCoverage {
    /// 全图作用、无副本补擦的初值。
    #[must_use]
    pub fn whole() -> Self {
        Self {
            mode: CoverageMode::Whole,
            cover: None,
            invert: false,
            refine: crate::CoverageRefine::default(),
        }
    }

    fn validate(&self) -> Result<(), PhotoBlurError> {
        for stroke in &self.refine.strokes {
            validate_stroke(stroke)?;
        }
        Ok(())
    }

    /// 对画面是否有任何约束（局部范围、覆盖副本或补擦）。全图无补擦为 `false`。
    #[must_use]
    pub fn is_constrained(&self) -> bool {
        self.mode == CoverageMode::Local
            || self.cover.is_some()
            || self.invert
            || !self.refine.strokes.is_empty()
            || self.refine.edge != crate::EdgeAdjust::NEUTRAL
    }

    /// V4-15：是否有实际覆盖内容（覆盖副本、反选、补擦或边缘调节）；空局部范围不算。
    #[must_use]
    pub fn has_content(&self) -> bool {
        self.cover.is_some()
            || self.invert
            || !self.refine.strokes.is_empty()
            || self.refine.edge != crate::EdgeAdjust::NEUTRAL
    }

    /// 从一张命名蒙版复制出不可变覆盖副本（设计 §3）。
    ///
    /// 只复制组成顺序、反选、边缘与补擦，引用不可变覆盖对象，不带局部光色。
    /// 复制后两边独立：原蒙版重算、同步替换或删除不改动这里。
    #[must_use]
    pub fn from_mask(
        mask: &crate::ManualMask,
        cover_object_id: String,
        develop_prefix: String,
    ) -> Self {
        Self {
            mode: CoverageMode::Local,
            cover: Some(crate::AutoCoverRef {
                object_id: cover_object_id,
                develop_prefix,
            }),
            invert: mask.inverted,
            refine: crate::CoverageRefine {
                edge: mask.edge,
                strokes: mask.refine.clone(),
            },
        }
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            format!("mode:{:?}", self.mode),
            format!(
                "cover:{}",
                self.cover
                    .as_ref()
                    .map(|c| format!("{}/{}", c.object_id, c.develop_prefix))
                    .unwrap_or_default()
            ),
            format!("invert:{}", u8::from(self.invert)),
            format!(
                "edge:{},{},{}",
                self.refine.edge.inset, self.refine.edge.smooth, self.refine.edge.feather
            ),
            format!("strokes:{}", canonical_strokes(&self.refine.strokes)),
        ]
    }
}

/// 景深里按落笔顺序排列的一处前后景修正（笔迹或冻结的蒙版覆盖副本）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DofCorrection {
    pub kind: CorrectionKind,
    /// 笔迹修正（旧字段继续可读）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<crate::BrushStroke>,
    /// V4-15：从同版本命名蒙版冻结的独立覆盖副本（含反选、软边与补擦）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coverage: Option<BlurCoverage>,
}

/// 新解释的确认深度对象引用（不可变，栅格本体在档库不内联）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthObjectRefV2 {
    pub object_id: String,
    pub version: u32,
    /// 冻结的解释版本（模型 + 预处理 + 归一化 + 有效标志）。
    pub interpretation: u32,
    /// 模型/权重/配置签名，随解释冻结、进身份。
    pub model_signature: String,
    /// 规范源内容摘要与显影键（分析输入身份）。
    pub source_hex: String,
    pub develop_key: String,
    /// 规范深度栅格尺寸；`rect` 在此坐标系内。
    pub source_width: u32,
    pub source_height: u32,
    /// 有效格映射矩形（铺边区不在其中）。
    pub rect: crate::CoverageRect,
    /// 规范栅格字节摘要（有效区）。
    pub content_hex: String,
}

impl DepthObjectRefV2 {
    pub fn validate(&self) -> Result<(), PhotoBlurError> {
        if self.version != DEPTH_OBJECT_VERSION_V2 {
            return Err(PhotoBlurError::UnsupportedDepthObjectVersion(self.version));
        }
        if self.interpretation != DEPTH_INTERPRETATION_V2 {
            return Err(PhotoBlurError::UnsupportedInterpretation(
                self.interpretation,
            ));
        }
        if self.source_width == 0
            || self.source_height == 0
            || self.rect.x0 >= self.rect.x1
            || self.rect.y0 >= self.rect.y1
            || self.rect.x1 > self.source_width
            || self.rect.y1 > self.source_height
        {
            return Err(PhotoBlurError::BadRaster);
        }
        Ok(())
    }

    /// 每格字节数：u16 深度码 + u8 引导亮度，与旧对象一致。
    pub const BYTES_PER_CELL: u64 = 3;

    #[must_use]
    pub fn byte_len(&self) -> Option<u64> {
        u64::from(self.rect.width())
            .checked_mul(u64::from(self.rect.height()))
            .and_then(|n| n.checked_mul(Self::BYTES_PER_CELL))
    }

    /// 转成档库存储用的同构引用（字段一致，version/解释标记为 v2）。
    /// 档库表按整数存版本，v1/v2 对象同表不同版本；读取按解释版本区分。
    #[must_use]
    pub fn to_stored_ref(&self) -> crate::DepthObjectRef {
        crate::DepthObjectRef {
            object_id: self.object_id.clone(),
            version: DEPTH_OBJECT_VERSION_V2,
            interpretation: self.interpretation,
            model_signature: self.model_signature.clone(),
            source_hex: self.source_hex.clone(),
            develop_key: self.develop_key.clone(),
            source_width: self.source_width,
            source_height: self.source_height,
            rect: self.rect,
            content_hex: self.content_hex.clone(),
        }
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        vec![
            "depth-object-v2".to_string(),
            self.object_id.clone(),
            self.version.to_string(),
            self.interpretation.to_string(),
            self.model_signature.clone(),
            self.source_hex.clone(),
            self.develop_key.clone(),
            format!("{}x{}", self.source_width, self.source_height),
            self.rect.canonical(),
            self.content_hex.clone(),
        ]
    }
}

/// 景深子项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepthOfFieldItem {
    pub enabled: bool,
    pub source: DepthSource,
    /// 焦点在方向校正源图 S 的归一化坐标。
    pub focus_x: f32,
    pub focus_y: f32,
    /// 焦点处相对逆深度 [0,1]；手工来源时无实际意义但保留合法值。
    pub focus_depth: f32,
    /// 远侧清晰宽度与近侧清晰宽度（相对逆深度差，[0,1]）。
    pub far_width: f32,
    pub near_width: f32,
    /// 到达全量虚化所需的深度差；0 用明确内外判定。
    pub transition: f32,
    pub foreground_strength: u8,
    pub background_strength: u8,
    pub bokeh_shape: BokehShape,
    /// 有序前后景/清晰/擦除修正；自动与手工来源都可持有。
    #[serde(default)]
    pub corrections: Vec<DofCorrection>,
    /// 自动来源的确认深度对象；手工来源为 `None`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth_ref: Option<DepthObjectRefV2>,
    /// 作用范围（全图或局部画入/擦出）。
    pub range: BlurCoverage,
    /// 独立清晰保护。
    pub protection: BlurCoverage,
}

impl DepthOfFieldItem {
    /// 手工起步初值：全清晰、零强度、全图作用、无保护。
    #[must_use]
    pub fn manual_initial() -> Self {
        Self {
            enabled: false,
            source: DepthSource::Manual,
            focus_x: 0.5,
            focus_y: 0.5,
            focus_depth: 0.5,
            far_width: 0.15,
            near_width: 0.15,
            transition: 0.10,
            foreground_strength: DEFAULT_BLUR_STRENGTH,
            background_strength: DEFAULT_BLUR_STRENGTH,
            bokeh_shape: BokehShape::Circle,
            corrections: Vec::new(),
            depth_ref: None,
            range: BlurCoverage::whole(),
            protection: BlurCoverage::whole(),
        }
    }

    fn validate(&self) -> Result<(), PhotoBlurError> {
        if self.foreground_strength > BLUR_STRENGTH_MAX
            || self.background_strength > BLUR_STRENGTH_MAX
        {
            return Err(PhotoBlurError::StrengthOutOfRange);
        }
        if !in_unit(self.focus_x) || !in_unit(self.focus_y) {
            return Err(PhotoBlurError::CoordOutOfRange);
        }
        if !self.focus_depth.is_finite() || !(0.0..=1.0).contains(&self.focus_depth) {
            return Err(PhotoBlurError::FocusDepthOutOfRange);
        }
        if !in_unit(self.far_width) || !in_unit(self.near_width) {
            return Err(PhotoBlurError::WidthOutOfRange);
        }
        if !in_unit(self.transition) {
            return Err(PhotoBlurError::TransitionOutOfRange);
        }
        if self.corrections.len() > MAX_DOF_CORRECTIONS {
            return Err(PhotoBlurError::TooManyCorrections);
        }
        for correction in &self.corrections {
            match (&correction.stroke, &correction.coverage) {
                (Some(stroke), _) => validate_stroke(stroke)?,
                (None, Some(coverage)) => coverage.validate()?,
                (None, None) => return Err(PhotoBlurError::InvalidCorrection),
            }
        }
        self.range.validate()?;
        self.protection.validate()?;
        if let Some(depth) = self.depth_ref.as_ref() {
            depth.validate()?;
        }
        // 自动来源必须有确认深度对象；手工来源不得内联深度。
        match self.source {
            DepthSource::Auto if self.depth_ref.is_none() => Err(PhotoBlurError::BadRaster),
            DepthSource::Manual if self.depth_ref.is_some() => Err(PhotoBlurError::BadRaster),
            _ => Ok(()),
        }
    }

    /// 生效且需要像素求值：启用、至少一侧强度非零。
    /// 局部空范围在求值时掩码为零，这里只按参数判断。
    #[must_use]
    pub const fn is_effective(&self) -> bool {
        self.enabled && (self.foreground_strength > 0 || self.background_strength > 0)
    }

    /// V4-15：手工景深是否有实际内容（修正或有内容的范围/保护）；空手工范围不算。
    #[must_use]
    pub fn has_manual_content(&self) -> bool {
        !self.corrections.is_empty() || self.range.has_content() || self.protection.has_content()
    }

    /// 是否需要深度对象：自动来源且至少一侧强度非零。
    #[must_use]
    pub fn needs_depth(&self) -> bool {
        self.enabled
            && self.source == DepthSource::Auto
            && (self.foreground_strength > 0 || self.background_strength > 0)
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "dof".to_string(),
            format!("enabled:{}", u8::from(self.enabled)),
            format!("source:{:?}", self.source),
            format!("f:{:.6},{:.6}", self.focus_x, self.focus_y),
            format!("fd:{:.6}", self.focus_depth),
            format!("fw:{:.6}", self.far_width),
            format!("nw:{:.6}", self.near_width),
            format!("tr:{:.6}", self.transition),
            format!("fg:{:03}", self.foreground_strength),
            format!("bg:{:03}", self.background_strength),
            format!("shape:{:?}", self.bokeh_shape),
        ];
        for correction in &self.corrections {
            parts.push(format!("corr:{:?}", correction.kind));
            if let Some(stroke) = correction.stroke.as_ref() {
                parts.push(canonical_stroke(stroke));
            }
            if let Some(coverage) = correction.coverage.as_ref() {
                parts.push("cov".to_string());
                parts.extend(coverage.canonical());
            }
        }
        if let Some(depth) = self.depth_ref.as_ref() {
            parts.extend(depth.canonical());
        }
        parts.push("range".to_string());
        parts.extend(self.range.canonical());
        parts.push("protect".to_string());
        parts.extend(self.protection.canonical());
        parts
    }

    /// 成像身份：只有启用且至少一侧强度非零时贡献；停用保留值不击穿缓存。
    #[must_use]
    pub fn imaging_canonical(&self, operator_version: u32) -> Vec<String> {
        if !self.is_effective() {
            return Vec::new();
        }
        let mut parts = vec![
            "dof".to_string(),
            format!("op:{operator_version}"),
            format!("source:{:?}", self.source),
        ];
        if self.source == DepthSource::Auto {
            if let Some(depth) = self.depth_ref.as_ref() {
                parts.extend(depth.canonical());
            }
            parts.push(format!("f:{:.6},{:.6}", self.focus_x, self.focus_y));
            parts.push(format!("fd:{:.6}", self.focus_depth));
            parts.push(format!("fw:{:.6}", self.far_width));
            parts.push(format!("nw:{:.6}", self.near_width));
            parts.push(format!("tr:{:.6}", self.transition));
        }
        parts.push(format!("fg:{:03}", self.foreground_strength));
        parts.push(format!("bg:{:03}", self.background_strength));
        parts.push(format!("shape:{:?}", self.bokeh_shape));
        for correction in &self.corrections {
            parts.push(format!("corr:{:?}", correction.kind));
            if let Some(stroke) = correction.stroke.as_ref() {
                parts.push(canonical_stroke(stroke));
            }
            if let Some(coverage) = correction.coverage.as_ref() {
                parts.push("cov".to_string());
                parts.extend(coverage.canonical());
            }
        }
        // 作用范围与保护即使生效也进身份：它们改变观感。
        parts.push("range".to_string());
        parts.extend(self.range.canonical());
        parts.push("protect".to_string());
        parts.extend(self.protection.canonical());
        parts
    }
}

/// 动态模糊子项。方向角与径向中心存构图后、照片层放置前的完整照片。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MotionBlurItem {
    pub enabled: bool,
    pub mode: MotionMode,
    /// 方向模式角度：水平向右 0°、顺时针为正（−360…360）。
    pub angle_degrees: f32,
    /// 径向中心在构图后完整照片上的归一化坐标。
    pub center_x: f32,
    pub center_y: f32,
    /// 拖影两端总距离，按照片短边千分比存储（0…1000）。
    pub length: u16,
    /// 衰减：0 等权，越大越偏重原位置（0…1000）。
    pub falloff: u16,
    pub range: BlurCoverage,
    pub protection: BlurCoverage,
}

impl MotionBlurItem {
    /// 初次开启的初值：全图方向模式、水平、零长度。
    #[must_use]
    pub fn initial() -> Self {
        Self {
            enabled: false,
            mode: MotionMode::Directional,
            angle_degrees: 0.0,
            center_x: 0.5,
            center_y: 0.5,
            length: 0,
            falloff: 0,
            range: BlurCoverage::whole(),
            protection: BlurCoverage::whole(),
        }
    }

    fn validate(&self) -> Result<(), PhotoBlurError> {
        if !self.angle_degrees.is_finite() || !(-360.0..=360.0).contains(&self.angle_degrees) {
            return Err(PhotoBlurError::AngleOutOfRange);
        }
        if !in_unit(self.center_x) || !in_unit(self.center_y) {
            return Err(PhotoBlurError::CoordOutOfRange);
        }
        if self.length > BLUR_TICKS || self.falloff > BLUR_TICKS {
            return Err(PhotoBlurError::TickOutOfRange);
        }
        self.range.validate()?;
        self.protection.validate()?;
        Ok(())
    }

    /// 生效且需要像素求值：启用、长度非零。局部空范围由范围掩码在求值时清零。
    #[must_use]
    pub const fn is_effective(&self) -> bool {
        self.enabled && self.length > 0
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "motion".to_string(),
            format!("enabled:{}", u8::from(self.enabled)),
            format!("mode:{:?}", self.mode),
            format!("angle:{:.4}", self.angle_degrees),
            format!("c:{:.6},{:.6}", self.center_x, self.center_y),
            format!("len:{}", self.length),
            format!("falloff:{}", self.falloff),
        ];
        parts.push("range".to_string());
        parts.extend(self.range.canonical());
        parts.push("protect".to_string());
        parts.extend(self.protection.canonical());
        parts
    }

    #[must_use]
    pub fn imaging_canonical(&self, operator_version: u32) -> Vec<String> {
        if !self.is_effective() {
            return Vec::new();
        }
        let mut parts = vec![
            "motion".to_string(),
            format!("op:{operator_version}"),
            format!("mode:{:?}", self.mode),
            format!("angle:{:.4}", self.angle_degrees),
            format!("c:{:.6},{:.6}", self.center_x, self.center_y),
            format!("len:{}", self.length),
            format!("falloff:{}", self.falloff),
        ];
        parts.push("range".to_string());
        parts.extend(self.range.canonical());
        parts.push("protect".to_string());
        parts.extend(self.protection.canonical());
        parts
    }
}

/// 文档里的景深与动态模糊段。空段归一为缺段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PhotoBlurSegment {
    pub version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<DepthOfFieldItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion: Option<MotionBlurItem>,
}

impl Default for PhotoBlurSegment {
    fn default() -> Self {
        Self {
            version: PHOTO_BLUR_SEGMENT_VERSION,
            depth: None,
            motion: None,
        }
    }
}

impl PhotoBlurSegment {
    /// 严格校验：版本、两子项字段、坐标、笔迹、引用。先于任何归一执行。
    pub fn validate(&self) -> Result<(), PhotoBlurError> {
        if !(PHOTO_BLUR_SEGMENT_VERSION..=PHOTO_BLUR_V2_SEGMENT_VERSION).contains(&self.version) {
            return Err(PhotoBlurError::UnsupportedSegmentVersion(self.version));
        }
        if let Some(depth) = self.depth.as_ref() {
            depth.validate()?;
        }
        if let Some(motion) = self.motion.as_ref() {
            motion.validate()?;
        }
        Ok(())
    }

    /// V4-15：段版本是否进入修正解释（v2 起）。
    #[must_use]
    pub const fn is_corrected(&self) -> bool {
        self.version >= PHOTO_BLUR_V2_SEGMENT_VERSION
    }

    /// 进成像身份的算子版本：旧段 v1，修正段 v2。
    #[must_use]
    pub const fn operator_version(&self) -> u32 {
        if self.is_corrected() {
            PHOTO_BLUR_V2_OPERATOR_VERSION
        } else {
            PHOTO_BLUR_OPERATOR_VERSION
        }
    }

    /// 整段没有任何子项时归一为缺段。
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.depth.is_none() && self.motion.is_none()
    }

    /// 至少一项生效，决定要不要进成像步骤与块键。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        self.depth
            .as_ref()
            .is_some_and(DepthOfFieldItem::is_effective)
            || self
                .motion
                .as_ref()
                .is_some_and(MotionBlurItem::is_effective)
    }

    /// 是否需要解析深度对象。
    #[must_use]
    pub fn needs_depth(&self) -> bool {
        self.depth
            .as_ref()
            .is_some_and(DepthOfFieldItem::needs_depth)
    }

    /// V4-15：是否明确采用有效的新版景深（自动或带实际内容的手工），替换旧镜头虚化槽。
    /// 仅开启空手工范围不算。
    #[must_use]
    pub fn adopts_new_depth(&self) -> bool {
        let Some(dof) = self.depth.as_ref() else {
            return false;
        };
        if !dof.is_effective() {
            return false;
        }
        match dof.source {
            DepthSource::Auto => dof.depth_ref.is_some(),
            DepthSource::Manual => dof.has_manual_content(),
        }
    }

    /// 是否含会因镜头畸变校正改变而错位的定位编辑（设计 §5.1）。
    ///
    /// 自动景深（焦点/深度按源图 S 定位）、任何景深修正笔迹、局部作用范围/保护、
    /// 以及径向动态模糊（中心按画幅定位）都算定位编辑。仅"全图方向拖影"没有
    /// 位置身份，不受畸变变更限制。
    #[must_use]
    pub fn has_positioned_edits(&self) -> bool {
        let depth_positioned = self.depth.as_ref().is_some_and(|depth| {
            depth.source == DepthSource::Auto
                || !depth.corrections.is_empty()
                || depth.range.is_constrained()
                || depth.protection.is_constrained()
        });
        let motion_positioned = self.motion.as_ref().is_some_and(|motion| {
            motion.mode == MotionMode::Radial
                || motion.range.is_constrained()
                || motion.protection.is_constrained()
        });
        depth_positioned || motion_positioned
    }

    /// 内容身份：含停用保留值，完整进档，改动产生新修订。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec!["photo_blur".to_string(), format!("v:{}", self.version)];
        if let Some(depth) = self.depth.as_ref() {
            parts.extend(depth.canonical());
        }
        if let Some(motion) = self.motion.as_ref() {
            parts.extend(motion.canonical());
        }
        parts
    }

    /// 成像身份：只有生效子项与算子版本进成像/块键；停用、零值不击穿缓存。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        let operator_version = self.operator_version();
        let mut parts = vec!["photo_blur".to_string(), format!("op:{operator_version}")];
        if let Some(depth) = self.depth.as_ref() {
            parts.extend(depth.imaging_canonical(operator_version));
        }
        if let Some(motion) = self.motion.as_ref() {
            parts.extend(motion.imaging_canonical(operator_version));
        }
        parts
    }

    /// 生效子项引用的覆盖对象 ID（作用范围与保护副本）。
    ///
    /// 停用子项或长度为零/两侧强度为零的子项不进依赖，不挡出片；深度对象由
    /// 独立路径（景深附件）解析，不在这里混收。
    #[must_use]
    pub fn range_object_ids(&self) -> Vec<&str> {
        fn add<'a>(ids: &mut Vec<&'a str>, cover: Option<&'a crate::AutoCoverRef>) {
            if let Some(cover) = cover
                && !cover.object_id.is_empty()
                && !ids.contains(&cover.object_id.as_str())
            {
                ids.push(cover.object_id.as_str());
            }
        }
        let mut ids: Vec<&str> = Vec::new();
        if let Some(depth) = self.depth.as_ref()
            && depth.is_effective()
        {
            add(&mut ids, depth.range.cover.as_ref());
            add(&mut ids, depth.protection.cover.as_ref());
            for correction in &depth.corrections {
                if let Some(cover) = correction
                    .coverage
                    .as_ref()
                    .and_then(|coverage| coverage.cover.as_ref())
                {
                    add(&mut ids, Some(cover));
                }
            }
        }
        if let Some(motion) = self.motion.as_ref()
            && motion.is_effective()
        {
            add(&mut ids, motion.range.cover.as_ref());
            add(&mut ids, motion.protection.cover.as_ref());
        }
        ids
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }
}

// ── 深度新解释：有效标志 + 定点编码 ────────────────────────────────────────

/// 把新解释的 u16 码解为 [0,1]；`0` 保留给无效格，`1` 是最远端。
#[must_use]
pub const fn decode_depth_v2(code: u16) -> Option<f32> {
    if code == 0 {
        return None;
    }
    Some((code as f32 - 1.0) / 65534.0)
}

/// 把 [0,1] 相对逆深度编码为新解释 u16；`valid=false` 或非有限写 `0`（无效），
/// 有效的最远端 `0.0` 写 `1`，最近端 `1.0` 写 `65535`。
#[must_use]
pub fn encode_depth_v2(valid: bool, depth: f32) -> u16 {
    if !valid || !depth.is_finite() {
        return 0;
    }
    (depth.clamp(0.0, 1.0) * 65534.0).round() as u16 + 1
}

// ── 坐标与笔迹工具 ─────────────────────────────────────────────────────────

/// 归一化坐标合法：有限且在 [0,1]。
#[must_use]
pub const fn in_unit(v: f32) -> bool {
    v.is_finite() && v >= 0.0 && v <= 1.0
}

fn validate_stroke(stroke: &crate::BrushStroke) -> Result<(), PhotoBlurError> {
    if !stroke.radius.is_finite() || stroke.radius <= 0.0 || !in_unit(stroke.feather) {
        return Err(PhotoBlurError::InvalidCorrection);
    }
    if stroke.paths.is_empty() {
        return Err(PhotoBlurError::InvalidCorrection);
    }
    for path in &stroke.paths {
        if path.is_empty() {
            return Err(PhotoBlurError::InvalidCorrection);
        }
        for point in path {
            if !point.x.is_finite() || !point.y.is_finite() {
                return Err(PhotoBlurError::InvalidCorrection);
            }
        }
    }
    Ok(())
}

fn canonical_strokes(strokes: &[crate::BrushStroke]) -> String {
    strokes
        .iter()
        .map(canonical_stroke)
        .collect::<Vec<_>>()
        .join("|")
}

fn canonical_stroke(stroke: &crate::BrushStroke) -> String {
    use std::fmt::Write;
    let mut text = format!(
        "{}:{:.2}:{:.2}",
        u8::from(stroke.erase),
        stroke.radius,
        stroke.feather
    );
    for path in &stroke.paths {
        text.push(';');
        for point in path {
            let _ = write!(text, "{:.4},{:.4}/", point.x, point.y);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn auto_segment() -> PhotoBlurSegment {
        let depth = DepthObjectRefV2 {
            object_id: "obj-1".into(),
            version: DEPTH_OBJECT_VERSION_V2,
            interpretation: DEPTH_INTERPRETATION_V2,
            model_signature: "depth.v2.518".into(),
            source_hex: "aa".into(),
            develop_key: "bb".into(),
            source_width: 518,
            source_height: 392,
            rect: crate::CoverageRect {
                x0: 0,
                y0: 0,
                x1: 100,
                y1: 50,
            },
            content_hex: "cc".into(),
        };
        let mut dof = DepthOfFieldItem::manual_initial();
        dof.enabled = true;
        dof.source = DepthSource::Auto;
        dof.depth_ref = Some(depth);
        PhotoBlurSegment {
            version: PHOTO_BLUR_SEGMENT_VERSION,
            depth: Some(dof),
            motion: None,
        }
    }

    #[test]
    fn segment_validate_and_effective() {
        let seg = auto_segment();
        assert!(seg.validate().is_ok());
        assert!(seg.is_effective());
        assert!(seg.needs_depth());
        assert!(!seg.is_empty());
    }

    #[test]
    fn segment_rejects_bad_fields() {
        let mut seg = auto_segment();
        seg.version = 99;
        assert_eq!(
            seg.validate(),
            Err(PhotoBlurError::UnsupportedSegmentVersion(99))
        );
        let mut seg = auto_segment();
        seg.depth.as_mut().unwrap().foreground_strength = 101;
        assert_eq!(seg.validate(), Err(PhotoBlurError::StrengthOutOfRange));
        let mut seg = auto_segment();
        seg.depth.as_mut().unwrap().focus_x = 2.0;
        assert_eq!(seg.validate(), Err(PhotoBlurError::CoordOutOfRange));
    }

    #[test]
    fn auto_requires_depth_manual_forbids_inline() {
        let mut seg = auto_segment();
        seg.depth.as_mut().unwrap().depth_ref = None;
        assert_eq!(seg.validate(), Err(PhotoBlurError::BadRaster));
        let mut seg = auto_segment();
        let dof = seg.depth.as_mut().unwrap();
        dof.source = DepthSource::Manual;
        assert_eq!(seg.validate(), Err(PhotoBlurError::BadRaster));
    }

    #[test]
    fn depth_v2_encoding_preserves_far_endpoint() {
        // 新解释：有效最远端 0.0 写 1，且能读回 0.0；无效写 0。
        assert_eq!(encode_depth_v2(false, 0.0), 0);
        assert_eq!(encode_depth_v2(true, 0.0), 1);
        assert_eq!(encode_depth_v2(true, 1.0), 65535);
        assert_eq!(decode_depth_v2(0), None);
        assert_eq!(decode_depth_v2(1), Some(0.0));
        assert_eq!(decode_depth_v2(65535), Some(1.0));
        for d in [0.0f32, 0.1, 0.5, 0.9, 1.0] {
            let code = encode_depth_v2(true, d);
            let back = decode_depth_v2(code).unwrap();
            assert!((back - d).abs() < 1e-4, "{d} -> {code} -> {back}");
        }
    }

    #[test]
    fn bypass_does_not_change_imaging_identity() {
        let seg = auto_segment();
        let imaging = seg.imaging_canonical();
        let mut off = seg.clone();
        off.depth.as_mut().unwrap().enabled = false;
        // 停用子项不贡献任何子项身份，只剩段级基础串。
        let base = vec!["photo_blur".to_string(), "op:1".to_string()];
        assert_eq!(off.imaging_canonical(), base);
        // 内容身份仍区分停用。
        assert_ne!(seg.canonical(), off.canonical());
        assert!(imaging.len() > base.len());
    }

    #[test]
    fn motion_mode_switch_keeps_other_values() {
        let mut seg = PhotoBlurSegment {
            version: PHOTO_BLUR_SEGMENT_VERSION,
            depth: None,
            motion: Some(MotionBlurItem::initial()),
        };
        let motion = seg.motion.as_mut().unwrap();
        motion.enabled = true;
        motion.angle_degrees = 90.0;
        motion.length = 300;
        motion.mode = MotionMode::Directional;
        let dir = motion.canonical();
        motion.mode = MotionMode::Radial;
        motion.center_x = 0.3;
        assert!(seg.validate().is_ok());
        // 径向仍保留方向角与长度。
        let motion = seg.motion.as_ref().unwrap();
        assert_eq!(motion.angle_degrees, 90.0);
        assert_eq!(motion.length, 300);
        assert_ne!(dir, motion.canonical());
    }

    #[test]
    fn coverage_whole_neutral_is_unconstrained() {
        assert!(!BlurCoverage::whole().is_constrained());
        let mut local = BlurCoverage::whole();
        local.mode = CoverageMode::Local;
        assert!(local.is_constrained());
    }

    #[test]
    fn empty_segment_normalizes_to_missing() {
        let seg = PhotoBlurSegment::default();
        assert!(seg.is_empty());
        assert!(!seg.is_effective());
    }

    /// 文档层：schema 派生、serde 往返、停用保值、空段归一与新旧景深互斥。
    #[test]
    fn document_schema_roundtrip_and_compatibility() {
        use crate::document::EditDocument;
        let seg = auto_segment();
        let doc = EditDocument::baseline().with_photo_blur(Some(seg.clone()));
        assert_eq!(doc.effective_schema(), PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION);
        assert_eq!(doc.schema, PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION);
        // serde 往返：段内容逐字节等价。
        let json = serde_json::to_string(&doc).unwrap();
        let back: EditDocument = serde_json::from_str(&json).unwrap();
        assert_eq!(
            back.photo_blur.as_ref().unwrap().canonical(),
            seg.canonical()
        );
        // 复位（空段）归一为缺段，schema 回落。
        let cleared = doc.clone().with_photo_blur(None);
        assert!(cleared.photo_blur.is_none());
        assert_eq!(cleared.effective_schema(), crate::DOCUMENT_SCHEMA_VERSION);
        // 停用保值：段仍在，内容身份不变。
        let mut off = seg.clone();
        off.depth.as_mut().unwrap().enabled = false;
        let off_doc = EditDocument::baseline().with_photo_blur(Some(off));
        assert!(off_doc.photo_blur.is_some());
        assert_ne!(off_doc.effective_schema(), crate::DOCUMENT_SCHEMA_VERSION);
    }

    #[test]
    fn document_new_and_old_depth_conflict() {
        use crate::document::EditDocument;
        let mut lens = crate::LensBlurSlot::initial();
        lens.object_id = "lens-obj".into();
        lens.enabled = true;
        lens.strength_percent = 50;
        let doc = EditDocument::baseline()
            .with_lens_blur(Some(lens))
            .with_photo_blur(Some(auto_segment()));
        // 自动景深与生效旧镜头虚化互斥。
        assert!(
            doc.validate((100, 100), crate::SourceKind::Ordinary)
                .is_err()
        );
        // 旧槽停用时不再冲突。
        let mut lens_off = crate::LensBlurSlot::initial();
        lens_off.object_id = "lens-obj".into();
        lens_off.enabled = false;
        let doc = EditDocument::baseline()
            .with_lens_blur(Some(lens_off))
            .with_photo_blur(Some(auto_segment()));
        assert!(
            doc.validate((100, 100), crate::SourceKind::Ordinary)
                .is_ok()
        );
    }

    #[test]
    fn coverage_copy_from_mask_is_independent() {
        use crate::manual_mask::ManualMask;
        let mask = ManualMask {
            id: 7,
            name: "背景".into(),
            enabled: true,
            components: Vec::new(),
            edge: crate::EdgeAdjust {
                inset: 2,
                smooth: 3,
                feather: 4,
            },
            refine: Vec::new(),
            inverted: true,
            params: crate::ParamSet::new(),
            boundary: None,
            protection: None,
        };
        let copy = BlurCoverage::from_mask(&mask, "obj-9".into(), "dev-1".into());
        assert!(copy.is_constrained());
        assert!(copy.invert);
        assert_eq!(copy.cover.as_ref().unwrap().object_id, "obj-9");
        assert_eq!(copy.refine.edge.inset, 2);
        // 副本不共享原蒙版的可变对象；改动原蒙版不影响副本。
        let mut original = mask;
        original.edge.inset = 99;
        assert_eq!(copy.refine.edge.inset, 2);
    }

    #[test]
    fn document_coexists_with_hdr_and_creative_style() {
        use crate::document::EditDocument;
        // 非空的创意风格段：改变调色顺序即不再归一为缺段。
        let mut style = crate::CreativeStyleSegment::default();
        style.color_order.reverse();
        let doc = EditDocument::baseline()
            .with_creative_style(Some(style))
            .with_photo_blur(Some(auto_segment()));
        assert_eq!(doc.effective_schema(), PHOTO_BLUR_DOCUMENT_SCHEMA_VERSION);
        let json = serde_json::to_string(&doc).unwrap();
        let back: EditDocument = serde_json::from_str(&json).unwrap();
        assert!(back.creative_style.is_some());
        assert!(back.photo_blur.is_some());
    }
}

// ── 设计 §5.1 的三种同步目标：定位编辑判定 ────────────────────────────────
#[cfg(test)]
mod positioned_tests {
    use super::*;

    #[test]
    fn positioned_edits_distinguish_three_targets() {
        // 丙：只有全图方向拖影——没有位置身份，不受畸变限制。
        let mut motion = MotionBlurItem::initial();
        motion.enabled = true;
        motion.angle_degrees = 30.0;
        motion.length = 300;
        let seg = PhotoBlurSegment {
            version: PHOTO_BLUR_SEGMENT_VERSION,
            depth: None,
            motion: Some(motion),
        };
        assert!(!seg.has_positioned_edits(), "全图方向拖影不受限");

        // 甲：自动景深（有焦点/深度）算定位编辑。
        let mut dof = DepthOfFieldItem::manual_initial();
        dof.source = DepthSource::Auto;
        let seg = PhotoBlurSegment {
            version: PHOTO_BLUR_SEGMENT_VERSION,
            depth: Some(dof),
            motion: None,
        };
        assert!(seg.has_positioned_edits(), "自动景深受畸变限制");

        // 乙：仅停用拖影内保留手画保护（局部范围）也算定位编辑。
        let mut motion = MotionBlurItem::initial();
        motion.enabled = false;
        motion.range.mode = CoverageMode::Local;
        let seg = PhotoBlurSegment {
            version: PHOTO_BLUR_SEGMENT_VERSION,
            depth: None,
            motion: Some(motion),
        };
        assert!(seg.has_positioned_edits(), "停用手画范围仍须保护对齐");
    }
}
