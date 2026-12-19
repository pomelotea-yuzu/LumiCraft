//! V3-08 · 全局光色段：在既有全局参数、`Curves` 与 `ColorMix` 之上叠加
//! 明度曲线、自定义分色、四区分级与黑白混色，并为每组提供可保留值的开关。
//!
//! 段是**可选**的：全部旋钮中性且所有组恢复默认时归一为缺段，文档 schema 与存档引擎
//! 标签随之回落到其余段所需的版本，旧文档与旧配方逐字节不变。
//!
//! 三种刻度口径固定于此，避免重开与身份比对依赖浮点打印：
//! - 色相偏移与色相中心：`i16` 度；
//! - 饱和度／明度／黑白权重：与 `BandAdjust` 一致的 `±100`；
//! - 分级平衡与混合：`±1000` / `0..=1000` 千分之一。
//!
//! 身份分两路：内容身份（[`LightColorSegment::canonical`]）包含停用组保留的值与开关；
//! 成像身份（[`LightColorSegment::imaging_canonical`]）只写实际生效的部分，停用组的
//! 保留值不击穿缓存。段整体不进显影键——它不改变显影工作图像素。

// validate 的错误语义由 LightColorError 变体名自明；组开关按设计固定六项。
#![allow(clippy::missing_errors_doc, clippy::struct_excessive_bools)]

use serde::{Deserialize, Serialize};

use crate::document::ToneCurve;

/// V3-08 写出的存档 schema：带合法 `light_color` 段时写 v16。
pub const LIGHT_COLOR_DOCUMENT_SCHEMA_VERSION: u32 = 16;
/// V3-08 的存档引擎标签。只标"文档带光色段"；成像语义仍归一到基础版本，
/// 新增算子的解释版本由段自身在下游成像身份里追加（审阅 R5）。
pub const LIGHT_COLOR_ENGINE_VERSION: &str = "0.17.0";
/// 段版本。未知版本先校验后拒绝，不"尽力解释"。
pub const LIGHT_COLOR_SEGMENT_VERSION: u32 = 1;
/// 新增算子的解释版本，进实际使用阶段的成像身份。
pub const LIGHT_COLOR_OPERATOR_VERSION: u32 = 1;

/// 色相偏移上限（度）。分级染色需要覆盖整圈，比八色域的 ±30 宽。
pub const HUE_SHIFT_MAX_DEG: i16 = 180;
/// 自定义分色的中心色相范围（度）。
pub const CENTER_HUE_MAX_DEG: u16 = 360;
/// 自定义分色的半宽与软过渡上限（度）。
pub const SPLIT_WIDTH_MAX_DEG: u16 = 180;
pub const SPLIT_SOFTNESS_MAX_DEG: u16 = 180;
/// 饱和度／明度／黑白权重上限，与 `BAND_AXIS_LIMIT` 一致。
pub const COLOR_AXIS_LIMIT: i16 = 100;
/// 分级平衡上限（±1.0，千分之一）。
pub const BALANCE_LIMIT_MILLI: i16 = 1000;
/// 分级混合范围（0…1，千分之一），500 为默认重叠。
pub const MIX_MIN_MILLI: u16 = 0;
pub const MIX_MAX_MILLI: u16 = 1000;
pub const MIX_DEFAULT_MILLI: u16 = 500;

/// 一组分级的三轴：色相偏移（度）、饱和度、明度（±100）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradeBand {
    #[serde(default)]
    pub hue_shift: i16,
    #[serde(default)]
    pub saturation: i16,
    #[serde(default)]
    pub lightness: i16,
}

impl GradeBand {
    pub const NEUTRAL: Self = Self {
        hue_shift: 0,
        saturation: 0,
        lightness: 0,
    };

    #[must_use]
    pub const fn is_neutral(&self) -> bool {
        self.hue_shift == 0 && self.saturation == 0 && self.lightness == 0
    }

    pub fn validate(&self) -> Result<(), LightColorError> {
        if self.hue_shift.unsigned_abs() > HUE_SHIFT_MAX_DEG as u16
            || self.saturation.unsigned_abs() > COLOR_AXIS_LIMIT as u16
            || self.lightness.unsigned_abs() > COLOR_AXIS_LIMIT as u16
        {
            return Err(LightColorError::GradeRange);
        }
        Ok(())
    }
}

/// 四区分级：总体 / 阴影 / 中间调 / 高光，各有三轴；另有平衡与混合。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorGrading {
    #[serde(default)]
    pub total: GradeBand,
    #[serde(default)]
    pub shadows: GradeBand,
    #[serde(default)]
    pub midtones: GradeBand,
    #[serde(default)]
    pub highlights: GradeBand,
    /// 平移暗／中／亮分界（千分之一）。
    #[serde(default)]
    pub balance_milli: i16,
    /// 区间重叠宽度（千分之一）。
    #[serde(default = "mix_default")]
    pub mix_milli: u16,
}

fn mix_default() -> u16 {
    MIX_DEFAULT_MILLI
}

impl Default for ColorGrading {
    fn default() -> Self {
        Self {
            total: GradeBand::NEUTRAL,
            shadows: GradeBand::NEUTRAL,
            midtones: GradeBand::NEUTRAL,
            highlights: GradeBand::NEUTRAL,
            balance_milli: 0,
            mix_milli: MIX_DEFAULT_MILLI,
        }
    }
}

impl ColorGrading {
    #[must_use]
    pub const fn is_neutral(&self) -> bool {
        self.total.is_neutral()
            && self.shadows.is_neutral()
            && self.midtones.is_neutral()
            && self.highlights.is_neutral()
            && self.balance_milli == 0
            && self.mix_milli == MIX_DEFAULT_MILLI
    }

    pub fn validate(&self) -> Result<(), LightColorError> {
        self.total.validate()?;
        self.shadows.validate()?;
        self.midtones.validate()?;
        self.highlights.validate()?;
        if self.balance_milli.unsigned_abs() > BALANCE_LIMIT_MILLI as u16 {
            return Err(LightColorError::GradeRange);
        }
        if self.mix_milli > MIX_MAX_MILLI {
            return Err(LightColorError::GradeRange);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.is_neutral() {
            return Vec::new();
        }
        let band = |b: GradeBand| format!("{}:{}:{}", b.hue_shift, b.saturation, b.lightness);
        vec![
            "grade".to_string(),
            band(self.total),
            band(self.shadows),
            band(self.midtones),
            band(self.highlights),
            format!("{}:{}", self.balance_milli, self.mix_milli),
        ]
    }
}

/// 自定义分色范围：中心色相、半宽与软过渡决定权重；三轴决定调整量。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomSplit {
    /// 中心色相（度，0…360）。
    #[serde(default)]
    pub center_hue_deg: u16,
    /// 满效内圈半宽（度）。
    #[serde(default)]
    pub width_deg: u16,
    /// 内圈外的平滑衰减宽度（度）。
    #[serde(default)]
    pub softness_deg: u16,
    /// 色相偏移（度）。
    #[serde(default)]
    pub hue_shift: i16,
    /// 饱和度调整（±100）。
    #[serde(default)]
    pub saturation: i16,
    /// 明度调整（±100）。
    #[serde(default)]
    pub lightness: i16,
}

impl CustomSplit {
    /// 三轴全零即无效果；此时范围参数不参与身份（默认范围无效果）。
    #[must_use]
    pub const fn is_neutral(&self) -> bool {
        self.hue_shift == 0 && self.saturation == 0 && self.lightness == 0
    }

    pub fn validate(&self) -> Result<(), LightColorError> {
        if self.center_hue_deg > CENTER_HUE_MAX_DEG
            || self.width_deg > SPLIT_WIDTH_MAX_DEG
            || self.softness_deg > SPLIT_SOFTNESS_MAX_DEG
        {
            return Err(LightColorError::SplitRange);
        }
        if self.hue_shift.unsigned_abs() > HUE_SHIFT_MAX_DEG as u16
            || self.saturation.unsigned_abs() > COLOR_AXIS_LIMIT as u16
            || self.lightness.unsigned_abs() > COLOR_AXIS_LIMIT as u16
        {
            return Err(LightColorError::SplitRange);
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.is_neutral() {
            return Vec::new();
        }
        vec![
            "split".to_string(),
            format!(
                "{}:{}:{}:{}:{}:{}",
                self.center_hue_deg,
                self.width_deg,
                self.softness_deg,
                self.hue_shift,
                self.saturation,
                self.lightness
            ),
        ]
    }
}

/// 黑白混色：独立开关 + 八色域灰度权重，与 `HueBand::ALL` 同序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonochromeMix {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "zero_weights")]
    pub weights: [i16; 8],
}

fn zero_weights() -> [i16; 8] {
    [0; 8]
}

impl Default for MonochromeMix {
    fn default() -> Self {
        Self {
            enabled: false,
            weights: zero_weights(),
        }
    }
}

impl MonochromeMix {
    /// 关闭且权重全零时中性（归一为缺段）。
    #[must_use]
    pub const fn is_neutral(&self) -> bool {
        if self.enabled {
            return false;
        }
        let mut index = 0;
        while index < self.weights.len() {
            if self.weights[index] != 0 {
                return false;
            }
            index += 1;
        }
        true
    }

    pub fn validate(&self) -> Result<(), LightColorError> {
        let mut index = 0;
        while index < self.weights.len() {
            if self.weights[index].unsigned_abs() > COLOR_AXIS_LIMIT as u16 {
                return Err(LightColorError::MonoWeightRange);
            }
            index += 1;
        }
        Ok(())
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.is_neutral() {
            return Vec::new();
        }
        let weights = self
            .weights
            .iter()
            .map(i16::to_string)
            .collect::<Vec<_>>()
            .join(":");
        vec![
            "mono".to_string(),
            format!("{}:{}", u8::from(self.enabled), weights),
        ]
    }
}

/// 六个组开关，默认全开。关闭保留值，仅暂停该组生效。
///
/// 作用范围由面板明列：基础明暗（亮度／对比度／高光／阴影／白场／黑场）、浓淡、
/// 曲线、分色（八色域＋自定义）、分级、质感。黑白用 `MonochromeMix::enabled`
/// 单独开关，不在这里。曝光与白平衡也不受组开关影响。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightColorGroups {
    #[serde(default = "enabled")]
    pub base_tone: bool,
    #[serde(default = "enabled")]
    pub vibrance_saturation: bool,
    #[serde(default = "enabled")]
    pub curves: bool,
    #[serde(default = "enabled")]
    pub split: bool,
    #[serde(default = "enabled")]
    pub grading: bool,
    #[serde(default = "enabled")]
    pub texture: bool,
}

fn enabled() -> bool {
    true
}

impl Default for LightColorGroups {
    fn default() -> Self {
        Self {
            base_tone: true,
            vibrance_saturation: true,
            curves: true,
            split: true,
            grading: true,
            texture: true,
        }
    }
}

/// 可被开关暂停的全局参数组，供成像快照按组旁路。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightColorGroupKind {
    BaseTone,
    VibranceSaturation,
    Curves,
    Split,
    Grading,
    Texture,
}

impl LightColorGroups {
    /// 该组当前是否生效。
    #[must_use]
    pub const fn enabled(&self, group: LightColorGroupKind) -> bool {
        match group {
            LightColorGroupKind::BaseTone => self.base_tone,
            LightColorGroupKind::VibranceSaturation => self.vibrance_saturation,
            LightColorGroupKind::Curves => self.curves,
            LightColorGroupKind::Split => self.split,
            LightColorGroupKind::Grading => self.grading,
            LightColorGroupKind::Texture => self.texture,
        }
    }

    #[must_use]
    pub const fn all_enabled(&self) -> bool {
        self.base_tone
            && self.vibrance_saturation
            && self.curves
            && self.split
            && self.grading
            && self.texture
    }

    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.all_enabled() {
            return Vec::new();
        }
        vec![format!(
            "groups:{}:{}:{}:{}:{}:{}",
            u8::from(self.base_tone),
            u8::from(self.vibrance_saturation),
            u8::from(self.curves),
            u8::from(self.split),
            u8::from(self.grading),
            u8::from(self.texture),
        )]
    }
}

/// 段自身的校验错误。稳定码，不携带用户数值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightColorError {
    UnknownVersion(u32),
    GradeRange,
    SplitRange,
    MonoWeightRange,
}

impl std::fmt::Display for LightColorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownVersion(v) => write!(f, "light_color.version ({v})"),
            Self::GradeRange => f.write_str("light_color.grade_range"),
            Self::SplitRange => f.write_str("light_color.split_range"),
            Self::MonoWeightRange => f.write_str("light_color.mono_weight_range"),
        }
    }
}

impl std::error::Error for LightColorError {}

/// 光色段。存新增参数、组开关与其启用状态，不替换既有全局参数与颜色字段。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightColorSegment {
    pub version: u32,
    #[serde(default)]
    pub groups: LightColorGroups,
    /// 明度曲线；用与 `Curves` 相同的点结构与刻度。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub luma_curve: Option<ToneCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<CustomSplit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grading: Option<ColorGrading>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monochrome: Option<MonochromeMix>,
    /// V3-15：独立肤色保护。只减弱自然饱和度与饱和度的联合效果，其他调整照常。
    /// 照片专属，不进预设/跨片粘贴/同步。范围对象本体在档库，这里只存引用。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skin_protection: Option<SkinProtection>,
}

/// V3-15：光色肤色保护设置。启用且范围对象可核对时才生效。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkinProtection {
    pub enabled: bool,
    /// 已确认的皮肤保护范围对象 ID；空表示尚未设置（待设置，不阻碍普通调色）。
    pub range_object_id: String,
}

impl Default for LightColorSegment {
    fn default() -> Self {
        Self {
            version: LIGHT_COLOR_SEGMENT_VERSION,
            groups: LightColorGroups::default(),
            luma_curve: None,
            split: None,
            grading: None,
            monochrome: None,
            skin_protection: None,
        }
    }
}

impl LightColorSegment {
    pub fn validate(&self) -> Result<(), LightColorError> {
        if self.version != LIGHT_COLOR_SEGMENT_VERSION {
            return Err(LightColorError::UnknownVersion(self.version));
        }
        if let Some(curve) = self.luma_curve.as_ref() {
            curve.validate().map_err(|_| LightColorError::GradeRange)?;
        }
        if let Some(split) = self.split.as_ref() {
            split.validate()?;
        }
        if let Some(grading) = self.grading.as_ref() {
            grading.validate()?;
        }
        if let Some(mono) = self.monochrome.as_ref() {
            mono.validate()?;
        }
        Ok(())
    }

    /// 是否完全中性（归一后应被省略为缺段）。
    #[must_use]
    pub fn is_neutral(&self) -> bool {
        self.groups.all_enabled()
            && self.luma_curve.as_ref().is_none_or(ToneCurve::is_identity)
            && self.split.as_ref().is_none_or(CustomSplit::is_neutral)
            && self.grading.as_ref().is_none_or(ColorGrading::is_neutral)
            && self
                .monochrome
                .as_ref()
                .is_none_or(MonochromeMix::is_neutral)
            // V3-15：启用的肤色保护是照片专属设置，即使浓淡全中性也不是空段。
            && self
                .skin_protection
                .as_ref()
                .is_none_or(|protection| !protection.enabled)
    }

    /// 把等价写法归一：单位明度曲线与中性子段落回缺字段。调用方据此回落 schema。
    #[must_use]
    pub fn normalized(mut self) -> Self {
        if self.luma_curve.as_ref().is_some_and(ToneCurve::is_identity) {
            self.luma_curve = None;
        }
        if self.split.as_ref().is_some_and(CustomSplit::is_neutral) {
            self.split = None;
        }
        if self.grading.as_ref().is_some_and(ColorGrading::is_neutral) {
            self.grading = None;
        }
        if self
            .monochrome
            .as_ref()
            .is_some_and(MonochromeMix::is_neutral)
        {
            self.monochrome = None;
        }
        self
    }

    /// 内容身份：包含开关与停用组保留的值。中性段贡献空串。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        if self.is_neutral() {
            return Vec::new();
        }
        let mut parts = vec!["light_color".to_string(), self.version.to_string()];
        parts.extend(self.groups.canonical());
        if let Some(curve) = self.luma_curve.as_ref()
            && !curve.is_identity()
        {
            parts.push("luma".to_string());
            parts.push(
                curve
                    .points
                    .iter()
                    .map(|p| format!("{},{}", p.x, p.y))
                    .collect::<Vec<_>>()
                    .join(";"),
            );
        }
        if let Some(split) = self.split.as_ref() {
            parts.extend(split.canonical());
        }
        if let Some(grading) = self.grading.as_ref() {
            parts.extend(grading.canonical());
        }
        if let Some(mono) = self.monochrome.as_ref() {
            parts.extend(mono.canonical());
        }
        parts
    }

    /// 成像身份：只写实际生效的部分。停用组内的子段不写，避免"改了停用值"击穿缓存。
    /// 组开关本身影响观感（关闭会让上游效果停效），因此关闭状态在此落一条标记。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        // 完全中性段（等价缺段）贡献空串，保证中性写法与无段逐字节同身份。
        if self.is_neutral() {
            return Vec::new();
        }
        let mut parts = vec!["light_color".to_string()];
        parts.extend(self.groups.canonical());
        if self.groups.curves
            && let Some(curve) = self.luma_curve.as_ref()
            && !curve.is_identity()
        {
            parts.push("luma".to_string());
            parts.push(
                curve
                    .points
                    .iter()
                    .map(|p| format!("{},{}", p.x, p.y))
                    .collect::<Vec<_>>()
                    .join(";"),
            );
        }
        if self.groups.split
            && let Some(split) = self.split.as_ref()
        {
            parts.extend(split.canonical());
        }
        // 黑白开启时暂停彩色分级，分级不进成像身份；黑白关闭时分级恢复。
        if self.groups.grading
            && !self.monochrome.as_ref().is_some_and(|mono| mono.enabled)
            && let Some(grading) = self.grading.as_ref()
        {
            parts.extend(grading.canonical());
        }
        if let Some(mono) = self.monochrome.as_ref()
            && mono.enabled
        {
            parts.extend(mono.canonical());
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn default_segment_is_neutral_and_has_empty_canonicals() {
        let segment = LightColorSegment::default();
        assert!(segment.is_neutral());
        assert_eq!(segment.canonical(), Vec::<String>::new());
        assert_eq!(segment.imaging_canonical(), Vec::<String>::new());
        segment.validate().unwrap();
    }

    #[test]
    fn disabled_group_keeps_content_value_but_drops_it_from_imaging() {
        let mut grading = ColorGrading::default();
        grading.shadows.hue_shift = 30;
        let segment = LightColorSegment {
            groups: LightColorGroups {
                grading: false,
                ..LightColorGroups::default()
            },
            grading: Some(grading),
            ..LightColorSegment::default()
        };
        assert!(!segment.is_neutral());
        let content = segment.canonical();
        assert!(content.iter().any(|part| part == "grade"));
        // 停用组的分级值不改成像身份，只留关闭标记。
        let imaging = segment.imaging_canonical();
        assert!(!imaging.iter().any(|part| part == "grade"));
        assert!(imaging.iter().any(|part| part.starts_with("groups:")));
    }

    #[test]
    fn monochrome_pauses_grading_in_imaging_but_keeps_both_in_content() {
        let mut grading = ColorGrading::default();
        grading.total.saturation = 40;
        let segment = LightColorSegment {
            grading: Some(grading),
            monochrome: Some(MonochromeMix {
                enabled: true,
                weights: [0; 8],
            }),
            ..LightColorSegment::default()
        };
        let content = segment.canonical();
        assert!(content.iter().any(|part| part == "grade"));
        assert!(content.iter().any(|part| part == "mono"));
        let imaging = segment.imaging_canonical();
        assert!(!imaging.iter().any(|part| part == "grade"));
        assert!(imaging.iter().any(|part| part == "mono"));
    }

    #[test]
    fn normalization_folds_equivalent_writes_to_absent_fields() {
        let segment = LightColorSegment {
            grading: Some(ColorGrading::default()),
            split: Some(CustomSplit::default()),
            ..LightColorSegment::default()
        };
        let normalized = segment.normalized();
        assert!(normalized.grading.is_none());
        assert!(normalized.split.is_none());
        assert!(normalized.is_neutral());
    }

    #[test]
    fn unknown_version_and_out_of_range_are_rejected() {
        let segment = LightColorSegment {
            version: 99,
            ..LightColorSegment::default()
        };
        assert_eq!(segment.validate(), Err(LightColorError::UnknownVersion(99)));
        let split = LightColorSegment {
            split: Some(CustomSplit {
                saturation: 101,
                ..CustomSplit::default()
            }),
            ..LightColorSegment::default()
        };
        assert_eq!(split.validate(), Err(LightColorError::SplitRange));
    }
}
