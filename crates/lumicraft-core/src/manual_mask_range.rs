//! V3-11 · 固定颜色／亮度范围的取样纯函数（设计 §3）。
//!
//! 从方向校正后的源网格 S 上的**显影底图**取样，按选择规则生成 [0,1] 覆盖范围。
//! 取样与显示色域、全局创意调色、其他局部效果和 LUT 解耦；服务层负责把显影前缀、
//! 源身份与对象版本写入档库并在加载时校验，这里只做确定性的像素→权重求值。
//!
//! - 颜色选择复用 V3-08 分色的工作色相解释：按围绕样本色的**环形距离**过渡，
//!   并用色度闸门抑制近灰像素；近灰取样权重趋零，界面可提示改用亮度或换取样点。
//! - 亮度按线性工作亮度的区间与两侧软过渡建立权重，保留高于参考白的样本差异，
//!   排除全透明像素。
//! - 所有结果是纯函数：相同输入逐字节可复现，不访问全局状态。

// 纯数学模块：确定性 clamp / 整数量化与字面量 cast 都是有意设计。
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::doc_markdown,
    clippy::must_use_candidate,
    clippy::suboptimal_flops
)]

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisError, AnalysisRequestKey, CoverageMap};
use crate::color::srgb_encode;
use crate::plan::digest;

/// 颜色范围规则的解释版本；改变色相解释、距离度量或软化方式必须递增。
pub const COLOR_RANGE_RULE_VERSION: u32 = 1;
/// 亮度范围规则的解释版本；V4-16 起零软过渡按包含阈值的硬边界解释。
pub const LUMINANCE_RANGE_RULE_VERSION: u32 = 2;
/// 固定范围对象的存档／解释规范版本。
pub const RANGE_OBJECT_SCHEMA_VERSION: u32 = 1;
/// 固定范围覆盖栅格的样点硬上限（存档案与候选生成共用）。
pub const RANGE_MAX_SAMPLES: u64 = 2 * 1024 * 1024;
/// 自动选区规则的解释版本；种类语义、落点换算或软过渡变化时必须递增。
pub const AUTO_REGION_RULE_VERSION: u32 = 1;
/// 源几何解释版本；方向校正或构图基线语义变化必须递增。
pub const RANGE_GEOMETRY_VERSION: u32 = 1;

/// 色度闸门拐点（sRGB 代理上的 max−min）。与 V3-08 分色的 `CHROMA_KNEE` 同语义，
/// 在此独立定义以避免跨模块耦合；改变它属于规则语义变化，须递增版本。
const CHROMA_KNEE: f32 = 0.10;
/// 判断样本是否近灰的色度阈值（低于此值色相不可靠）。
const NEAR_GRAY_CHROMA: f32 = 0.04;
/// Rec.709 工作亮度系数（线性光）。
const LUMA_R: f32 = 0.2126;
const LUMA_G: f32 = 0.7152;
const LUMA_B: f32 = 0.0722;

/// 颜色范围规则。
///
/// `sample_rgb` 是从显影底图某点取样的**线性工作 RGB**；求值时把它与候选像素
/// 都编码到 sRGB 代理，再按色相环形距离与色度闸门得到权重。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorRangeRule {
    pub sample_rgb: [f32; 3],
    /// 色相半宽（度，0…180）。环绕样本色的角度距离小于它时开始有覆盖。
    pub hue_width: f32,
    /// 过渡软化（度，0…180）。在半宽边缘向内／向外做平滑过渡。
    pub softness: f32,
    /// 色度闸门开关：关闭时近灰像素也按色相参与（供近灰样本改用亮度的场景）。
    pub chroma_gate: bool,
}

/// 自动选区种类（V3-14）。发布后不改名；语义变化走各自覆盖对象的规则版本。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoSelectKind {
    Subject,
    Background,
    Sky,
    Object,
    Depth,
    Person,
    Face,
    Skin,
    Hair,
    Body,
}

impl AutoSelectKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Subject => "subject",
            Self::Background => "background",
            Self::Sky => "sky",
            Self::Object => "object",
            Self::Depth => "depth",
            Self::Person => "person",
            Self::Face => "face",
            Self::Skin => "skin",
            Self::Hair => "hair",
            Self::Body => "body",
        }
    }

    #[must_use]
    pub const fn result_type(self) -> &'static str {
        match self {
            Self::Subject => "auto.subject.v1",
            Self::Background => "auto.background.v1",
            Self::Sky => "auto.sky.v1",
            Self::Object => "auto.object.v1",
            Self::Depth => "auto.depth.v1",
            Self::Person => "auto.person.v1",
            Self::Face => "auto.face.v1",
            Self::Skin => "auto.skin.v1",
            Self::Hair => "auto.hair.v1",
            Self::Body => "auto.body.v1",
        }
    }

    /// 是否属于人物/部位（需要稳定人物标识与本人边界上限）。
    #[must_use]
    pub const fn is_person_part(self) -> bool {
        matches!(
            self,
            Self::Person | Self::Face | Self::Skin | Self::Hair | Self::Body
        )
    }

    /// 档库 `kind` 列的稳定字符串。
    #[must_use]
    pub const fn storage_kind(self) -> &'static str {
        match self {
            Self::Subject => "auto_subject",
            Self::Background => "auto_background",
            Self::Sky => "auto_sky",
            Self::Object => "auto_object",
            Self::Depth => "auto_depth",
            Self::Person => "auto_person",
            Self::Face => "auto_face",
            Self::Skin => "auto_skin",
            Self::Hair => "auto_hair",
            Self::Body => "auto_body",
        }
    }

    /// 从档库 `kind` 字符串解析；非自动种类返回 `None`。
    #[must_use]
    pub fn from_storage_kind(text: &str) -> Option<Self> {
        Some(match text {
            "auto_subject" => Self::Subject,
            "auto_background" => Self::Background,
            "auto_sky" => Self::Sky,
            "auto_object" => Self::Object,
            "auto_depth" => Self::Depth,
            "auto_person" => Self::Person,
            "auto_face" => Self::Face,
            "auto_skin" => Self::Skin,
            "auto_hair" => Self::Hair,
            "auto_body" => Self::Body,
            _ => return None,
        })
    }
}

/// 固定范围对象类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RangeKind {
    Color,
    Luminance,
    /// 自动选区覆盖（主体／背景／天空／点选／深度／人物及部位）。
    Auto(AutoSelectKind),
}

impl RangeKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Color => "color",
            Self::Luminance => "luminance",
            Self::Auto(kind) => kind.storage_kind(),
        }
    }

    #[must_use]
    pub const fn result_type(self) -> &'static str {
        match self {
            Self::Color => "manual.color_range.v1",
            Self::Luminance => "manual.luminance_range.v1",
            Self::Auto(kind) => kind.result_type(),
        }
    }

    #[must_use]
    pub const fn auto_kind(self) -> Option<AutoSelectKind> {
        match self {
            Self::Auto(kind) => Some(kind),
            _ => None,
        }
    }
}

/// 方案文档保存的固定范围对象引用。对象本体（覆盖样点）留在档库。
///
/// 按审阅 R2，`develop_prefix` 只用于追溯生成依据和拒收过期候选，**不进绑定校验**：
/// 已确认对象按源指纹、S 尺寸、几何解释、对象版本与内容校验，因此后续改 RAW 白平衡
/// 或全局曝光后重开仍沿用原范围。`develop_key` 故意不出现在引用里。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RangeObjectRef {
    pub object_id: String,
    pub kind: RangeKind,
    pub schema: u32,
    pub source_hex: String,
    pub source_size: (u32, u32),
    pub rect: crate::analysis::CoverageRect,
    pub width: u32,
    pub height: u32,
    pub content_id: String,
    /// 源几何解释版本（方向校正／构图基线）。
    pub geometry_interpretation: u32,
    /// 对象内容版本；规则语义变化递增，与规则版本独立。
    pub object_version: u32,
}

impl RangeObjectRef {
    /// 生成候选时用的请求键（含当时显影前缀）；只用于拒收过期候选，不用于读取已确认对象。
    #[must_use]
    pub fn candidate_request(&self, develop_prefix: &str) -> AnalysisRequestKey {
        AnalysisRequestKey {
            source_hex: self.source_hex.clone(),
            develop_key: develop_prefix.to_string(),
            source_size: self.source_size,
            result_type: self.kind.result_type().to_string(),
            provider_version: format!("manual-range-{}", self.object_version),
            spec_version: crate::analysis::ANALYSIS_SPEC_VERSION,
        }
    }

    /// 校验引用与规范覆盖一致；不检查显影键（审阅 R2）。
    ///
    /// # Errors
    ///
    /// 版本、身份、尺寸、几何解释或内容摘要不符。
    pub fn validate(&self, coverage: &CoverageMap) -> Result<(), AnalysisError> {
        if self.object_id.is_empty()
            || self.content_id.is_empty()
            || self.schema != RANGE_OBJECT_SCHEMA_VERSION
            || self.geometry_interpretation != RANGE_GEOMETRY_VERSION
            || self.object_version == 0
        {
            return Err(AnalysisError::RangeObjectMismatch);
        }
        // 覆盖图的请求键只用于承载取样基线的追溯；读取时不强制等于当前显影。
        // 但来源指纹、尺寸与内容必须与引用自洽。
        let request = coverage.request();
        if request.source_hex != self.source_hex
            || request.source_size != self.source_size
            || self.rect != coverage.rect()
            || self.width != coverage.width()
            || self.height != coverage.height()
            || self.content_id != coverage.content_id()
        {
            return Err(AnalysisError::RangeObjectMismatch);
        }
        Ok(())
    }
}

/// 已解析并核对的固定范围附件。只在正式编译入口装配。
#[derive(Debug, Clone, PartialEq)]
pub struct RangeObjectBinding {
    reference: RangeObjectRef,
    coverage: CoverageMap,
}

impl RangeObjectBinding {
    /// 引用与覆盖一起封装；核对失败不产生可用附件。
    ///
    /// # Errors
    ///
    /// 见 [`RangeObjectRef::validate`]。
    pub fn new(reference: RangeObjectRef, coverage: CoverageMap) -> Result<Self, AnalysisError> {
        reference.validate(&coverage)?;
        Ok(Self {
            reference,
            coverage,
        })
    }

    #[must_use]
    pub const fn reference(&self) -> &RangeObjectRef {
        &self.reference
    }

    #[must_use]
    pub const fn coverage(&self) -> &CoverageMap {
        &self.coverage
    }

    #[must_use]
    pub fn object_id(&self) -> &str {
        &self.reference.object_id
    }

    /// 进成像／缓存身份的规范文本（审阅 R3：有效消费者依赖对象内容）。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "range_object".to_string(),
            self.reference.kind.as_str().to_string(),
            RANGE_OBJECT_SCHEMA_VERSION.to_string(),
            self.reference.object_id.clone(),
            self.reference.geometry_interpretation.to_string(),
            self.reference.object_version.to_string(),
        ];
        parts.extend(self.coverage.canonical());
        parts
    }

    #[must_use]
    pub fn identity(&self) -> String {
        digest(&self.canonical())
    }

    /// 执行时核对工作图仍是该对象绑定的方向校正 S 网格。
    ///
    /// # Errors
    ///
    /// 实际工作图尺寸与存档引用不符。
    pub fn check_source_size(&self, size: (u32, u32)) -> Result<(), AnalysisError> {
        if self.reference.source_size != size {
            return Err(AnalysisError::SourceSizeMismatch);
        }
        Ok(())
    }
}

/// 把覆盖样点封装为 `RangeBinding`，供 [`crate::manual_mask::CompiledMasks::compile`] 注入。
#[must_use]
pub fn range_binding(binding: &RangeObjectBinding) -> crate::manual_mask::RangeBinding {
    crate::manual_mask::RangeBinding {
        object_id: binding.reference.object_id.clone(),
        coverage: binding.coverage.clone(),
    }
}

/// 已注入的固定范围覆盖进成像身份的规范文本（审阅 R3：内容参与身份与像素缓存）。
#[must_use]
pub fn range_canonical(binding: &crate::manual_mask::RangeBinding) -> Vec<String> {
    let mut parts = vec!["range_binding".to_string(), binding.object_id.clone()];
    parts.extend(binding.coverage.canonical());
    parts
}

/// 从规范样点与引用封装覆盖对象；供服务在预算预留之后调用。
///
/// # Errors
///
/// 尺寸、矩形、长度或数值不合法。
pub fn build_range_coverage(
    reference: &RangeObjectRef,
    width: u32,
    height: u32,
    samples: Arc<[f32]>,
) -> Result<CoverageMap, AnalysisError> {
    CoverageMap::new(
        reference.candidate_request(""),
        width,
        height,
        reference.rect,
        samples,
    )
}

/// 亮度范围规则，按线性工作亮度建立区间。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LuminanceRangeRule {
    /// 区间下端（线性亮度，0…1+，可高于参考白）。
    pub low: f32,
    /// 区间上端（线性亮度，可高于参考白以保留高光差异）。
    pub high: f32,
    /// 下端两侧软过渡宽度（线性亮度）。
    pub soft_low: f32,
    /// 上端两侧软过渡宽度（线性亮度）。
    pub soft_high: f32,
}

/// 平滑权重曲线：`t` 在 0…1 上单调，两端导数为 0。
fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// sRGB 代理上的 (hue 度, chroma)。与 V3-08 分色的 HSL 解释同构。
fn proxy_hue_chroma(rgb: [f32; 3]) -> (f32, f32) {
    let proxy = [
        srgb_encode(rgb[0].clamp(0.0, 1.0)),
        srgb_encode(rgb[1].clamp(0.0, 1.0)),
        srgb_encode(rgb[2].clamp(0.0, 1.0)),
    ];
    let max = proxy[0].max(proxy[1]).max(proxy[2]);
    let min = proxy[0].min(proxy[1]).min(proxy[2]);
    let chroma = max - min;
    if chroma <= f32::EPSILON {
        return (0.0, 0.0);
    }
    let [r, g, b] = proxy;
    let sector = if r >= g && r >= b {
        (g - b) / chroma
    } else if g >= b {
        (b - r) / chroma + 2.0
    } else {
        (r - g) / chroma + 4.0
    };
    let hue = (sector.rem_euclid(6.0) * 60.0).min(360.0 - f32::EPSILON);
    (hue, chroma)
}

/// 色相环形距离（度，0…180）。
fn hue_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs().rem_euclid(360.0);
    d.min(360.0 - d)
}

impl ColorRangeRule {
    /// 规则输入校验：有限数值、色相半宽与软过渡 0–180 度。非法输入不进入候选。
    ///
    /// # Errors
    ///
    /// 样本或参数非有限、或色相范围越界。
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.sample_rgb.iter().any(|v| !v.is_finite())
            || !self.hue_width.is_finite()
            || !self.softness.is_finite()
        {
            return Err("range.rule_not_finite");
        }
        if !(0.0..=180.0).contains(&self.hue_width) || !(0.0..=180.0).contains(&self.softness) {
            return Err("range.rule_range");
        }
        Ok(())
    }

    /// 样本是否近灰（色相不可靠，界面应提示改用亮度或换取样点）。
    #[must_use]
    pub fn sample_near_gray(&self) -> bool {
        Self::rgb_near_gray(self.sample_rgb)
    }

    /// 任意线性工作 RGB 样本是否近灰（色度低于近灰阈值）。
    #[must_use]
    pub fn rgb_near_gray(rgb: [f32; 3]) -> bool {
        proxy_hue_chroma(rgb).1 < NEAR_GRAY_CHROMA
    }

    /// 单像素颜色权重。全透明像素权重恒为零。
    #[must_use]
    pub fn weight(&self, pixel: [f32; 4]) -> f32 {
        if pixel[3] <= 0.0 {
            return 0.0;
        }
        let (sample_hue, _) = proxy_hue_chroma(self.sample_rgb);
        let (hue, chroma) = proxy_hue_chroma([pixel[0], pixel[1], pixel[2]]);
        let gate = if self.chroma_gate {
            smoothstep(chroma / CHROMA_KNEE)
        } else {
            1.0
        };
        if gate <= 0.0 {
            return 0.0;
        }
        let dist = hue_distance(sample_hue, hue);
        let half = self.hue_width.clamp(0.0, 180.0);
        let soft = self.softness.clamp(0.0, 180.0);
        // 半宽内为满权重，外侧 softness 平滑衰减；softness 为 0 时是硬边，
        // 半宽边界仍参与原有色度权重。
        let fade = if soft <= f32::EPSILON {
            if dist <= half { 1.0 } else { 0.0 }
        } else if dist <= half {
            1.0
        } else {
            1.0 - smoothstep((dist - half) / soft)
        };
        (gate * fade).clamp(0.0, 1.0)
    }
}

impl LuminanceRangeRule {
    /// 规则输入校验：有限数值、`0 ≤ 下限 ≤ 上限`、两端软过渡非负。
    ///
    /// # Errors
    ///
    /// 数值非有限、倒置或软过渡为负。
    pub fn validate(&self) -> Result<(), &'static str> {
        if [self.low, self.high, self.soft_low, self.soft_high]
            .iter()
            .any(|v| !v.is_finite())
        {
            return Err("range.rule_not_finite");
        }
        if self.low < 0.0 || self.high < self.low {
            return Err("range.rule_range");
        }
        if self.soft_low < 0.0 || self.soft_high < 0.0 {
            return Err("range.rule_range");
        }
        Ok(())
    }

    /// 单像素亮度权重。全透明像素权重恒为零。
    ///
    /// V4-16：零软过渡按包含阈值的硬边界解释（`luma >= low` 与 `luma <= high` 均保留）；
    /// 非零软过渡仍在阈值处平滑过渡。
    #[must_use]
    pub fn weight(&self, pixel: [f32; 4]) -> f32 {
        if pixel[3] <= 0.0 {
            return 0.0;
        }
        let luma = LUMA_R * pixel[0] + LUMA_G * pixel[1] + LUMA_B * pixel[2];
        let lo = if self.soft_low <= f32::EPSILON {
            if luma >= self.low { 1.0 } else { 0.0 }
        } else {
            smoothstep((luma - self.low) / self.soft_low + 0.5)
        };
        let hi = if self.soft_high <= f32::EPSILON {
            if luma <= self.high { 1.0 } else { 0.0 }
        } else {
            1.0 - smoothstep((luma - self.high) / self.soft_high + 0.5)
        };
        (lo * hi).clamp(0.0, 1.0)
    }
}

/// V4-16：随固定范围组成区保存的规则、取样位置与样本摘要。
/// 既有只有覆盖引用的版本没有该字段（`None`），继续按档库覆盖读取；
/// 编辑规则时由界面提示补录。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum RangeRecipe {
    Color {
        /// 取样点在方向校正后的源网格 S 上的坐标。
        sample: [f32; 2],
        /// 显影底图读出的线性工作 RGB 样本。
        sample_rgb: [f32; 3],
        hue_width: f32,
        softness: f32,
        chroma_gate: bool,
        #[serde(default = "default_color_rule_version")]
        rule_version: u32,
    },
    Luminance {
        low: f32,
        high: f32,
        soft_low: f32,
        soft_high: f32,
        #[serde(default = "default_luminance_rule_version")]
        rule_version: u32,
    },
}

const fn default_color_rule_version() -> u32 {
    COLOR_RANGE_RULE_VERSION
}

const fn default_luminance_rule_version() -> u32 {
    LUMINANCE_RANGE_RULE_VERSION
}

impl RangeRecipe {
    /// 规则种类是否与组件种类一致。
    #[must_use]
    pub fn matches_kind(&self, kind: &RangeKind) -> bool {
        matches!(
            (self, kind),
            (Self::Color { .. }, RangeKind::Color) | (Self::Luminance { .. }, RangeKind::Luminance)
        )
    }

    /// 规则解释版本是否与当前构建兼容。
    #[must_use]
    pub fn rule_version(&self) -> u32 {
        match self {
            Self::Color { rule_version, .. } | Self::Luminance { rule_version, .. } => {
                *rule_version
            }
        }
    }

    /// 规则输入校验（与候选生成同口径）。
    ///
    /// # Errors
    ///
    /// 数值非有限、越界、倒置，或未知规则版本。
    pub fn validate(&self) -> Result<(), &'static str> {
        match self {
            Self::Color {
                sample,
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
                rule_version,
            } => {
                if !sample.iter().all(|v| v.is_finite())
                    || !sample_rgb.iter().all(|v| v.is_finite())
                {
                    return Err("range.rule_not_finite");
                }
                if *rule_version != COLOR_RANGE_RULE_VERSION {
                    return Err("range.rule_version");
                }
                ColorRangeRule {
                    sample_rgb: *sample_rgb,
                    hue_width: *hue_width,
                    softness: *softness,
                    chroma_gate: *chroma_gate,
                }
                .validate()
            }
            Self::Luminance {
                low,
                high,
                soft_low,
                soft_high,
                rule_version,
            } => {
                if *rule_version != LUMINANCE_RANGE_RULE_VERSION {
                    return Err("range.rule_version");
                }
                LuminanceRangeRule {
                    low: *low,
                    high: *high,
                    soft_low: *soft_low,
                    soft_high: *soft_high,
                }
                .validate()
            }
        }
    }

    /// 从颜色规则与取样点构造记录。
    #[must_use]
    pub fn color(sample: [f32; 2], rule: &ColorRangeRule) -> Self {
        Self::Color {
            sample,
            sample_rgb: rule.sample_rgb,
            hue_width: rule.hue_width,
            softness: rule.softness,
            chroma_gate: rule.chroma_gate,
            rule_version: COLOR_RANGE_RULE_VERSION,
        }
    }

    /// 从亮度规则构造记录。
    #[must_use]
    pub fn luminance(rule: &LuminanceRangeRule) -> Self {
        Self::Luminance {
            low: rule.low,
            high: rule.high,
            soft_low: rule.soft_low,
            soft_high: rule.soft_high,
            rule_version: LUMINANCE_RANGE_RULE_VERSION,
        }
    }

    /// 规范文本（进入内容身份）。
    #[must_use]
    pub fn canonical(&self) -> String {
        match self {
            Self::Color {
                sample,
                sample_rgb,
                hue_width,
                softness,
                chroma_gate,
                rule_version,
            } => format!(
                "rc:{}:{}:{}:{}:{}:{}:{}:{}:{}",
                crate::manual_mask::canonical_f32(sample[0]),
                crate::manual_mask::canonical_f32(sample[1]),
                crate::manual_mask::canonical_f32(sample_rgb[0]),
                crate::manual_mask::canonical_f32(sample_rgb[1]),
                crate::manual_mask::canonical_f32(sample_rgb[2]),
                crate::manual_mask::canonical_f32(*hue_width),
                crate::manual_mask::canonical_f32(*softness),
                u8::from(*chroma_gate),
                rule_version
            ),
            Self::Luminance {
                low,
                high,
                soft_low,
                soft_high,
                rule_version,
            } => format!(
                "rl:{}:{}:{}:{}:{}",
                crate::manual_mask::canonical_f32(*low),
                crate::manual_mask::canonical_f32(*high),
                crate::manual_mask::canonical_f32(*soft_low),
                crate::manual_mask::canonical_f32(*soft_high),
                rule_version
            ),
        }
    }
}

/// 从工作图逐像素生成颜色覆盖范围（S 网格，行主序，长度 = 宽×高）。
#[must_use]
pub fn color_coverage(rule: &ColorRangeRule, image: &crate::work::WorkingImage) -> Vec<f32> {
    let width = image.width();
    let height = image.height();
    let mut out = Vec::with_capacity((width as usize) * (height as usize));
    for y in 0..height {
        for x in 0..width {
            out.push(rule.weight(image.pixel(x, y).unwrap_or([0.0; 4])));
        }
    }
    out
}

/// 从工作图逐像素生成亮度覆盖范围（S 网格，行主序）。
#[must_use]
pub fn luminance_coverage(
    rule: &LuminanceRangeRule,
    image: &crate::work::WorkingImage,
) -> Vec<f32> {
    let width = image.width();
    let height = image.height();
    let mut out = Vec::with_capacity((width as usize) * (height as usize));
    for y in 0..height {
        for x in 0..width {
            out.push(rule.weight(image.pixel(x, y).unwrap_or([0.0; 4])));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::*;
    use crate::work::WorkingImage;

    fn image(px: Vec<[f32; 4]>) -> WorkingImage {
        let width = px.len() as u32;
        let mut data = Vec::new();
        for p in px {
            data.extend_from_slice(&p);
        }
        WorkingImage::from_samples(width, 1, (width as usize) * 4, data).unwrap()
    }

    #[test]
    fn hue_uses_circular_distance_across_wrap() {
        // 红色样本（色相 ~0）对近红（色相 ~359）仍应高权重，环绕而非线性距离。
        let sample = [1.0_f32, 0.02, 0.02]; // 红
        let near_red_wrap = [1.0_f32, 0.02, 0.06]; // 略偏洋红侧，色相接近 360
        let rule = ColorRangeRule {
            sample_rgb: sample,
            hue_width: 20.0,
            softness: 5.0,
            chroma_gate: true,
        };
        let w = rule.weight([near_red_wrap[0], near_red_wrap[1], near_red_wrap[2], 1.0]);
        assert!(w > 0.5, "环形距离下近红应高权重，实际 {w}");
    }

    #[test]
    fn chroma_gate_suppresses_near_gray() {
        let rule = ColorRangeRule {
            sample_rgb: [0.9, 0.1, 0.1],
            hue_width: 30.0,
            softness: 10.0,
            chroma_gate: true,
        };
        let gray = rule.weight([0.5, 0.5, 0.5, 1.0]);
        let vivid = rule.weight([0.9, 0.1, 0.1, 1.0]);
        assert!(gray < vivid, "近灰应被抑制：gray={gray} vivid={vivid}");
    }

    #[test]
    fn near_gray_sample_is_flagged() {
        let gray = ColorRangeRule {
            sample_rgb: [0.5, 0.5, 0.5],
            hue_width: 30.0,
            softness: 10.0,
            chroma_gate: true,
        };
        assert!(gray.sample_near_gray());
        let vivid = ColorRangeRule {
            sample_rgb: [0.9, 0.1, 0.1],
            hue_width: 30.0,
            softness: 10.0,
            chroma_gate: true,
        };
        assert!(!vivid.sample_near_gray());
    }

    #[test]
    fn luminance_band_and_highlight_retention() {
        let rule = LuminanceRangeRule {
            low: 0.2,
            high: 0.8,
            soft_low: 0.1,
            soft_high: 0.1,
        };
        assert!(rule.weight([0.05, 0.05, 0.05, 1.0]) < 0.1);
        assert!(rule.weight([0.5, 0.5, 0.5, 1.0]) > 0.9);
        assert!(rule.weight([0.95, 0.95, 0.95, 1.0]) < 0.1);
        // 参考白以上仍可用低区间保留高光差异（high 可大于 1）。
        let wide = LuminanceRangeRule {
            low: 0.5,
            high: 1.5,
            soft_low: 0.1,
            soft_high: 0.2,
        };
        assert!(wide.weight([1.2, 1.2, 1.2, 1.0]) > 0.5);
    }

    #[test]
    fn transparent_pixels_are_excluded() {
        let color = ColorRangeRule {
            sample_rgb: [0.9, 0.1, 0.1],
            hue_width: 30.0,
            softness: 10.0,
            chroma_gate: false,
        };
        let luma = LuminanceRangeRule {
            low: 0.0,
            high: 1.0,
            soft_low: 0.1,
            soft_high: 0.1,
        };
        assert_eq!(color.weight([0.9, 0.1, 0.1, 0.0]), 0.0);
        assert_eq!(luma.weight([0.9, 0.9, 0.9, 0.0]), 0.0);
    }

    fn ref_for_test() -> RangeObjectRef {
        RangeObjectRef {
            object_id: "range-1".to_string(),
            kind: RangeKind::Color,
            schema: RANGE_OBJECT_SCHEMA_VERSION,
            source_hex: "abc123".to_string(),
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
            geometry_interpretation: RANGE_GEOMETRY_VERSION,
            object_version: 1,
        }
    }

    #[test]
    fn binding_fills_content_id_and_validates() {
        let mut reference = ref_for_test();
        let samples: Arc<[f32]> = vec![1.0, 0.0].into();
        let coverage = build_range_coverage(&reference, 2, 1, samples).unwrap();
        reference.content_id = coverage.content_id().to_string();
        let binding = RangeObjectBinding::new(reference, coverage).unwrap();
        assert_eq!(binding.object_id(), "range-1");
        assert!(binding.check_source_size((2, 1)).is_ok());
        assert!(binding.check_source_size((2, 2)).is_err());
        assert_eq!(range_binding(&binding).object_id, "range-1");
    }

    #[test]
    fn binding_rejects_content_and_geometry_mismatch() {
        let mut reference = ref_for_test();
        let samples: Arc<[f32]> = vec![1.0, 0.0].into();
        let coverage = build_range_coverage(&reference, 2, 1, samples).unwrap();
        reference.content_id = coverage.content_id().to_string();
        let mut bad = reference.clone();
        bad.geometry_interpretation += 1;
        assert_eq!(
            RangeObjectBinding::new(bad, coverage.clone()).unwrap_err(),
            AnalysisError::RangeObjectMismatch
        );
        let mut bad = reference.clone();
        bad.content_id = "wrong".to_string();
        assert_eq!(
            RangeObjectBinding::new(bad, coverage).unwrap_err(),
            AnalysisError::RangeObjectMismatch
        );
    }

    #[test]
    fn fixed_range_survives_develop_change() {
        // R2：已确认对象的校验不含 develop_key，候选请求键才含显影前缀。
        let mut reference = ref_for_test();
        let samples: Arc<[f32]> = vec![0.5, 0.5].into();
        let coverage = build_range_coverage(&reference, 2, 1, samples).unwrap();
        reference.content_id = coverage.content_id().to_string();
        assert!(RangeObjectBinding::new(reference.clone(), coverage).is_ok());
        let k1 = reference.candidate_request("develop-A");
        let k2 = reference.candidate_request("develop-B");
        assert_ne!(k1, k2, "候选请求键须随显影前缀变化以拒收过期候选");
    }

    #[test]
    fn coverage_matches_per_pixel_weight() {
        let img = image(vec![[0.9, 0.1, 0.1, 1.0], [0.1, 0.1, 0.9, 1.0]]);
        let rule = ColorRangeRule {
            sample_rgb: [0.9, 0.1, 0.1],
            hue_width: 25.0,
            softness: 5.0,
            chroma_gate: true,
        };
        let cov = color_coverage(&rule, &img);
        assert_eq!(cov.len(), 2);
        assert_eq!(cov[0], rule.weight([0.9, 0.1, 0.1, 1.0]));
        assert_eq!(cov[1], rule.weight([0.1, 0.1, 0.9, 1.0]));
    }
}
