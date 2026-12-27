//! V3-20 · 参考调色与创意风格：稳定效果键、可换序调色、固定序光效与匹配映射。
//!
//! 本模块只定义「一段创意风格编辑是什么、怎样严格校验、怎样进身份、怎样算像素」。
//! 不打开文件、不读源路径、不碰屏幕或任务；服务侧只消费这里导出的纯数据结构与算子。
//!
//! 三段固定口径（设计 §2、§4）：
//! 1. **调色在源图**：单 LUT → 参考匹配 → 渐变映射 → 双色调 → 选择性留色 →
//!    分区染色 → 胶片色调，默认顺序可换；每项在扩展线性 sRGB 的有界代理上求增量，
//!    以 `工作值 + decode(变换后代理) − decode(原代理)` 回写，保留负通道与超白余量。
//! 2. **光效在构图后**：胶片质感 → 褪色 → 暗角 → 光斑 → 漏光 → 局部光照 →
//!    柔焦 → 辉光 → 颗粒，固定次序。位置按构图后画幅归一坐标存，颗粒按原片派生种子。
//! 3. **匹配本机分析**：整幅分区采样得明暗／色调／饱和度三项，工作白附近平滑衰减、
//!    以上不参与；灰阶可参与明暗但色相无定义；保护中性色与指定皮肤覆盖按权重衰减。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::cast_possible_wrap,
    clippy::float_cmp,
    clippy::many_single_char_names,
    clippy::unreadable_literal,
    clippy::match_same_arms,
    clippy::bool_to_int_with_if,
    clippy::derivable_impls,
    clippy::approx_constant,
    reason = "整数百分比/刻度签名的机械转换、固定初值与哈希常量，逐处改写反而降低可读性"
)]

use crate::color::{srgb_decode, srgb_encode};
use crate::plan::digest;
use serde::{Deserialize, Serialize};

/// V3-20 文档 schema：带合法创意风格段时写 v24（当前最高，高于 HDR 的 v23）。
pub const CREATIVE_STYLE_DOCUMENT_SCHEMA_VERSION: u32 = 24;
/// V3-20 存档引擎标签。成像语义按基础计算，风格步骤由配方在下游追加算子版本。
pub const CREATIVE_STYLE_ENGINE_VERSION: &str = "0.26.0";
/// 段版本：v1 为旧算子语义，v2 为共享邻域与扩展接管语义；未知版本拒绝。
pub const CREATIVE_STYLE_SEGMENT_VERSION: u32 = 1;
pub const CREATIVE_STYLE_V2_SEGMENT_VERSION: u32 = 2;
/// v1 调色／匹配／光效算子版本，进成像身份。
pub const CREATIVE_STYLE_OPERATOR_VERSION: u32 = 1;
/// V4-14/7：v2 共享邻域与扩展接管算子版本，进成像身份与缓存键。
pub const CREATIVE_STYLE_V2_OPERATOR_VERSION: u32 = 2;
/// V4-14/7：v2 创意段独立存档版本组，优先于有序 LUT／平滑曲线判定。
pub const CREATIVE_STYLE_V2_DOCUMENT_SCHEMA_VERSION: u32 = 30;
pub const CREATIVE_STYLE_V2_ENGINE_VERSION: &str = "0.34.0";

/// 强度上限，统一用整数百分比 0…100。
pub const STYLE_STRENGTH_MAX: u8 = 100;
/// 采样／位置的千分刻度（0…1000）。
pub const STYLE_TICKS: u16 = 1000;

// ── 稳定效果键：发布后不改名。顺序可变，键身份固定 ──────────────────────────
pub const COLOR_LUT_KEY: &str = "style.color.lut";
pub const COLOR_MATCH_KEY: &str = "style.color.match";
pub const COLOR_GRADIENT_KEY: &str = "style.color.gradient";
pub const COLOR_DUOTONE_KEY: &str = "style.color.duotone";
pub const COLOR_SELECTIVE_KEY: &str = "style.color.selective";
pub const COLOR_SPLIT_TONE_KEY: &str = "style.color.split_tone";
pub const COLOR_FILM_TONE_KEY: &str = "style.color.film_tone";
/// 默认调色顺序，也是全部合法键的集合（顺序无关的成员判定用集合）。
pub const DEFAULT_COLOR_ORDER: [&str; 7] = [
    COLOR_LUT_KEY,
    COLOR_MATCH_KEY,
    COLOR_GRADIENT_KEY,
    COLOR_DUOTONE_KEY,
    COLOR_SELECTIVE_KEY,
    COLOR_SPLIT_TONE_KEY,
    COLOR_FILM_TONE_KEY,
];

/// 预设/同步可选的创意风格键：可跨片复用的调色、匹配与无位置光效。
/// 带蒙版/皮肤绑定或位置的光效虽可选，但 `capture` 会跳过并保留目标对应项。
pub const CREATIVE_STYLE_SELECT_KEYS: [&str; 12] = [
    COLOR_MATCH_KEY,
    COLOR_GRADIENT_KEY,
    COLOR_DUOTONE_KEY,
    COLOR_SELECTIVE_KEY,
    COLOR_SPLIT_TONE_KEY,
    COLOR_FILM_TONE_KEY,
    "style.fx.fade",
    "style.fx.vignette",
    "style.fx.spot",
    "style.fx.leak",
    "style.fx.softFocus",
    "style.fx.glow",
];

/// 段级失败。存档校验、补丁合并与算子执行各用一处，便于上层映射稳定错误码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreativeStyleError {
    /// 未知段版本。
    UnsupportedVersion(u32),
    /// 调色顺序不是全部合法键各出现一次（缺项／重复／未知键）。
    InvalidOrder,
    /// 强度越界（>100）。
    StrengthOutOfRange,
    /// 位置／范围刻度越界（不在 0…1000）。
    TickOutOfRange,
    /// 色标少于两端或位置非严格递增。
    InvalidStops,
    /// 明度分区不是严格递增。
    InvalidZones,
    /// 出现非有限值（分析映射回写时）。
    NonFinite,
    /// 色相值不在 0…360。
    HueOutOfRange,
}

impl core::fmt::Display for CreativeStyleError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnsupportedVersion(v) => write!(f, "creative_style.unsupported_version ({v})"),
            Self::InvalidOrder => f.write_str("creative_style.invalid_order"),
            Self::StrengthOutOfRange => f.write_str("creative_style.strength_out_of_range"),
            Self::TickOutOfRange => f.write_str("creative_style.tick_out_of_range"),
            Self::InvalidStops => f.write_str("creative_style.invalid_stops"),
            Self::InvalidZones => f.write_str("creative_style.invalid_zones"),
            Self::NonFinite => f.write_str("creative_style.non_finite"),
            Self::HueOutOfRange => f.write_str("creative_style.hue_out_of_range"),
        }
    }
}

impl std::error::Error for CreativeStyleError {}

// ── 通用组件 ────────────────────────────────────────────────────────────────

/// 一个开关分量：关闭保留数值；强度零保留开关。与胶片的 `FilmComponent` 同语义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StyleComponent {
    pub enabled: bool,
    pub strength_percent: u8,
}

impl StyleComponent {
    #[must_use]
    pub const fn suggested(strength_percent: u8) -> Self {
        Self {
            enabled: false,
            strength_percent,
        }
    }

    /// 有效分量才会装入配方、进成像步骤与块键。
    #[must_use]
    pub const fn is_effective(self) -> bool {
        self.enabled && self.strength_percent > 0
    }

    #[must_use]
    pub const fn strength(self) -> f32 {
        self.strength_percent as f32 / STYLE_STRENGTH_MAX as f32
    }

    #[must_use]
    pub fn reset(self) -> Self {
        Self {
            enabled: false,
            strength_percent: self.strength_percent,
        }
    }
}

/// 千分位置 + 颜色（sRGB 码值 0…255，三通道）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StyleStop {
    pub position: u16,
    pub color: [u8; 3],
}

/// 一个作用范围：命名蒙版稳定 ID。空串表示全图。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StyleRange {
    #[serde(default)]
    pub mask_id: String,
}

impl StyleRange {
    #[must_use]
    pub const fn whole_image() -> Self {
        Self {
            mask_id: String::new(),
        }
    }

    #[must_use]
    pub fn scoped(id: &str) -> Self {
        Self {
            mask_id: id.to_string(),
        }
    }

    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.mask_id.is_empty()
    }
}

// ── 调色段（源图，按 color_order 顺序执行） ─────────────────────────────────

/// 渐变映射：按输入明度在相邻色标间插值，端点覆盖两端。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GradientMap {
    pub component: StyleComponent,
    pub range: StyleRange,
    /// 至少两端，位置严格递增，首 0 末 1000。
    pub stops: Vec<StyleStop>,
}

/// 双色调：与渐变共用插值，暗部／亮部各一色，平衡点与过渡宽度决定交接区。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Duotone {
    pub component: StyleComponent,
    pub range: StyleRange,
    pub shadow: [u8; 3],
    pub highlight: [u8; 3],
    /// 平衡点（0…1000）与过渡宽度（0…1000）。
    pub balance: u16,
    pub transition: u16,
}

/// 选择性留色：按色相中心、宽度和羽化保留选中颜色，逐渐降低范围外饱和度。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectiveColor {
    pub component: StyleComponent,
    pub range: StyleRange,
    /// 色相中心（0…360，可为 0 表示红色跨零点）。
    pub hue_center: u16,
    pub width: u16,
    pub feather: u16,
}

/// 分区染色：按明度范围与软过渡混入所选色相与饱和度，保持明度。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SplitTone {
    pub component: StyleComponent,
    pub range: StyleRange,
    pub shadow_hue: u16,
    pub shadow_sat: u8,
    pub highlight_hue: u16,
    pub highlight_sat: u8,
}

/// 参考匹配的一项：强度 + 作用范围 + 保护权重前缀。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchComponentSpec {
    pub component: StyleComponent,
    pub range: StyleRange,
    /// 保护权重：0…1000，1 为全效，0 为完全保护（不参与）。
    #[serde(default = "full_weight")]
    pub protection: u16,
}

fn full_weight() -> u16 {
    STYLE_TICKS
}

/// 明暗映射：三个分位点（输入／输出，0…1000），固定黑白两端由公式补。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LuminancePair {
    pub input: u16,
    pub output: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LuminanceMap {
    pub spec: MatchComponentSpec,
    /// 低／中／高三对，输入严格递增，输出单调不减。
    pub points: [LuminancePair; 3],
}

/// 色调区：中心色相（0…360）+ 有彩权重（0…1000，灰阶为 0 不投票）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HueRegion {
    pub center: u16,
    pub weight: u16,
}

/// 色调映射：阴影／中间调／高光三区的方向，按输入明度平滑混合。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HueMap {
    pub spec: MatchComponentSpec,
    pub shadow: HueRegion,
    pub mid: HueRegion,
    pub high: HueRegion,
}

/// 饱和度映射：目标相对增益，按原饱和度渐进调整，纯灰保持。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SaturationMap {
    pub spec: MatchComponentSpec,
    /// 有界增益 0…2000（1000 = 不变）。
    pub gain: u16,
}

/// 参考匹配三项：各自开关、强度、范围与亮度衰减。保护中性色／皮肤按权重进入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceMatch {
    /// 匹配解释版本（分析配方固定，版本变化需重新分析）。
    pub interpretation: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub luminance: Option<LuminanceMap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hue: Option<HueMap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<SaturationMap>,
    /// 低色度平滑减弱。
    #[serde(default)]
    pub protect_neutral: bool,
    /// 指定皮肤覆盖/手绘蒙版的稳定 ID，空表示未选。
    #[serde(default)]
    pub protect_skin_range_id: String,
}

/// 调色段所有分项。每项 `None` 表示未启用；`Some` 即使零强度也入档（编辑身份区分）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColorGrade {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient: Option<GradientMap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duotone: Option<Duotone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selective: Option<SelectiveColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_tone: Option<SplitTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_tone: Option<SplitTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_match: Option<ReferenceMatch>,
}

impl Default for ColorGrade {
    fn default() -> Self {
        Self {
            gradient: None,
            duotone: None,
            selective: None,
            split_tone: None,
            film_tone: None,
            reference_match: None,
        }
    }
}

// ── 光效段（构图后，固定顺序） ─────────────────────────────────────────────

/// 褪色：抬起暗部、柔和压低反差，保留亮部层次。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FadeEffect {
    pub component: StyleComponent,
    pub range: StyleRange,
}

/// 创意暗角：按画幅中心向外平滑衰减，与镜头暗角校正各自独立。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VignetteEffect {
    pub component: StyleComponent,
    #[serde(default)]
    pub inner: u16,
    #[serde(default = "full_weight")]
    pub outer: u16,
}

/// 画布手柄类效果共用的归一位置/范围/羽化/转向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightShape {
    /// 中心在构图后画幅的归一坐标（0…1000）。
    pub center_x: u16,
    pub center_y: u16,
    /// 椭圆半轴，0…1000。
    pub radius_x: u16,
    pub radius_y: u16,
    /// 羽化宽度，0…1000。
    pub feather: u16,
    /// 转向角度，0…360。
    pub rotation: u16,
}

impl Default for LightShape {
    fn default() -> Self {
        Self {
            center_x: 500,
            center_y: 500,
            radius_x: 400,
            radius_y: 400,
            feather: 300,
            rotation: 0,
        }
    }
}

/// 光斑：椭圆衰减，可选颜色与转向，线性光叠加。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightSpot {
    pub component: StyleComponent,
    pub color: [u8; 3],
    pub shape: LightShape,
}

/// 漏光：从边缘进入的渐变，可选颜色与转向。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LightLeak {
    pub component: StyleComponent,
    pub color: [u8; 3],
    pub shape: LightShape,
}

/// 局部光照：椭圆内按曝光增益提亮或压暗。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalLight {
    pub component: StyleComponent,
    /// 增益档位：−100…100（整数，按 1/8 EV 步进转线性增益）。
    pub ev_tenths: i16,
    pub shape: LightShape,
}

/// 柔焦：按强度混合原像与有限半径柔化结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SoftFocus {
    pub component: StyleComponent,
    /// 柔化半径（像素），1…32。
    pub radius: u8,
}

/// 辉光扩展：起点与扩散半径，接在柔焦后，半径与柔焦相加。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlowExtension {
    pub component: StyleComponent,
    /// 发光起点（工作亮度千分，0…1000）。
    pub threshold: u16,
    /// 扩散半径（像素），1…64。
    pub radius: u8,
}

/// 颗粒粗细扩展：沿用原片派生种子与完整构图像素坐标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrainSize {
    pub component: StyleComponent,
    /// 颗粒步长倍率 1…8，越大越粗。
    pub coarseness: u8,
}

/// 光效段所有分项。胶片三项（质感/辉光/颗粒）的开关、强度与默认算法仍由
/// `EditDocument::film_style` 唯一持有；这里只放新增效果与辉光/颗粒的扩展值。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectStack {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<FadeEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vignette: Option<VignetteEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot: Option<LightSpot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leak: Option<LightLeak>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_light: Option<LocalLight>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_focus: Option<SoftFocus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow_ext: Option<GlowExtension>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_size: Option<GrainSize>,
}

impl Default for EffectStack {
    fn default() -> Self {
        Self {
            fade: None,
            vignette: None,
            spot: None,
            leak: None,
            local_light: None,
            soft_focus: None,
            glow_ext: None,
            grain_size: None,
        }
    }
}

// ── 段 ──────────────────────────────────────────────────────────────────────

/// 创意风格段。`None`（缺段）沿用旧成像链；空段归一为缺段。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreativeStyleSegment {
    pub version: u32,
    /// 调色执行顺序：必须恰好包含 [`DEFAULT_COLOR_ORDER`] 各一次。
    pub color_order: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<ColorGrade>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effects: Option<EffectStack>,
}

impl Default for CreativeStyleSegment {
    fn default() -> Self {
        Self {
            version: CREATIVE_STYLE_SEGMENT_VERSION,
            color_order: DEFAULT_COLOR_ORDER
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            color: None,
            effects: None,
        }
    }
}

impl CreativeStyleSegment {
    /// 严格校验：版本、顺序、各分项数值与几何。先于任何归一执行。
    ///
    /// # Errors
    ///
    /// 未知版本、非法顺序、越界强度/刻度/色相、非严格递增的色标或分区。
    #[allow(
        clippy::too_many_lines,
        reason = "按固定分项顺序逐项校验，拆开反丢错误优先级"
    )]
    pub fn validate(&self) -> Result<(), CreativeStyleError> {
        if !(CREATIVE_STYLE_SEGMENT_VERSION..=CREATIVE_STYLE_V2_SEGMENT_VERSION)
            .contains(&self.version)
        {
            return Err(CreativeStyleError::UnsupportedVersion(self.version));
        }
        validate_order(&self.color_order)?;
        if let Some(color) = self.color.as_ref() {
            if let Some(gradient) = &color.gradient {
                validate_component(gradient.component)?;
                validate_range(&gradient.range)?;
                validate_stops(&gradient.stops)?;
            }
            if let Some(duotone) = &color.duotone {
                validate_component(duotone.component)?;
                validate_range(&duotone.range)?;
                validate_tick(duotone.balance)?;
                validate_tick(duotone.transition)?;
            }
            if let Some(selective) = &color.selective {
                validate_component(selective.component)?;
                validate_range(&selective.range)?;
                validate_hue(selective.hue_center)?;
                validate_tick(selective.width)?;
                validate_tick(selective.feather)?;
            }
            if let Some(split) = &color.split_tone {
                validate_component(split.component)?;
                validate_range(&split.range)?;
                validate_hue(split.shadow_hue)?;
                validate_hue(split.highlight_hue)?;
            }
            if let Some(tone) = &color.film_tone {
                validate_component(tone.component)?;
                validate_range(&tone.range)?;
                validate_hue(tone.shadow_hue)?;
                validate_hue(tone.highlight_hue)?;
            }
            if let Some(matching) = &color.reference_match {
                if let Some(luma) = &matching.luminance {
                    validate_match_spec(&luma.spec)?;
                    let a = luma.points[0];
                    let b = luma.points[1];
                    let c = luma.points[2];
                    if a.input >= b.input || b.input >= c.input {
                        return Err(CreativeStyleError::InvalidZones);
                    }
                    if a.output > b.output || b.output > c.output {
                        return Err(CreativeStyleError::InvalidZones);
                    }
                    for pair in [a, b, c] {
                        validate_tick(pair.input)?;
                        validate_tick(pair.output)?;
                    }
                }
                if let Some(hue) = &matching.hue {
                    validate_match_spec(&hue.spec)?;
                    validate_region(hue.shadow)?;
                    validate_region(hue.mid)?;
                    validate_region(hue.high)?;
                }
                if let Some(sat) = &matching.saturation {
                    validate_match_spec(&sat.spec)?;
                    if sat.gain > 2 * STYLE_TICKS {
                        return Err(CreativeStyleError::StrengthOutOfRange);
                    }
                }
            }
        }
        if let Some(effects) = self.effects.as_ref() {
            if let Some(fade) = &effects.fade {
                validate_component(fade.component)?;
                validate_range(&fade.range)?;
            }
            if let Some(vignette) = &effects.vignette {
                validate_component(vignette.component)?;
                validate_tick(vignette.inner)?;
                validate_tick(vignette.outer)?;
                if vignette.inner >= vignette.outer {
                    return Err(CreativeStyleError::InvalidZones);
                }
            }
            if let Some(spot) = &effects.spot {
                validate_component(spot.component)?;
                validate_shape(spot.shape)?;
            }
            if let Some(leak) = &effects.leak {
                validate_component(leak.component)?;
                validate_shape(leak.shape)?;
            }
            if let Some(local) = &effects.local_light {
                validate_component(local.component)?;
                validate_shape(local.shape)?;
                if !(-100..=100).contains(&local.ev_tenths) {
                    return Err(CreativeStyleError::StrengthOutOfRange);
                }
            }
            if let Some(soft) = &effects.soft_focus {
                validate_component(soft.component)?;
                if !(1..=32).contains(&soft.radius) {
                    return Err(CreativeStyleError::TickOutOfRange);
                }
            }
            if let Some(glow) = &effects.glow_ext {
                validate_component(glow.component)?;
                validate_tick(glow.threshold)?;
                if !(1..=64).contains(&glow.radius) {
                    return Err(CreativeStyleError::TickOutOfRange);
                }
            }
            if let Some(grain) = &effects.grain_size {
                validate_component(grain.component)?;
                if !(1..=8).contains(&grain.coarseness) {
                    return Err(CreativeStyleError::TickOutOfRange);
                }
            }
        }
        Ok(())
    }

    /// 整段为默认（无分项）时归一为 `None`，由文档字段跳过序列化。
    #[must_use]
    pub fn normalized(self) -> Option<Self> {
        let empty_color = self.color.as_ref().is_none_or(ColorGrade::is_empty);
        let empty_effects = self.effects.as_ref().is_none_or(EffectStack::is_empty);
        let neutral = (CREATIVE_STYLE_SEGMENT_VERSION..=CREATIVE_STYLE_V2_SEGMENT_VERSION)
            .contains(&self.version)
            && self
                .color_order
                .iter()
                .map(String::as_str)
                .eq(DEFAULT_COLOR_ORDER.iter().copied())
            && empty_color
            && empty_effects;
        (!neutral).then_some(self)
    }

    /// 是否至少有一个有效（开启且非零）的分项，决定要不要进成像步骤与块键。
    #[must_use]
    pub fn is_effective(&self) -> bool {
        let color = self.color.as_ref().is_some_and(ColorGrade::is_effective);
        let effects = self.effects.as_ref().is_some_and(EffectStack::is_effective);
        color || effects
    }

    /// 编辑身份：完整顺序、全部关闭/零值、解释版本都进档，改动产生新修订。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "creative_style".to_string(),
            format!("v:{}", self.version),
            format!("order:{}", self.color_order.join(",")),
        ];
        if let Some(color) = &self.color {
            parts.extend(color.canonical());
        }
        if let Some(effects) = &self.effects {
            parts.extend(effects.canonical());
        }
        parts
    }

    /// 成像身份：只有生效分项与算子版本进成像／块键；关闭、零值与纯顺序且无效果不改观感。
    #[must_use]
    pub fn imaging_canonical(&self) -> Vec<String> {
        let mut parts = vec![
            "creative_style".to_string(),
            format!(
                "operand:{}",
                if self.version >= CREATIVE_STYLE_V2_SEGMENT_VERSION {
                    CREATIVE_STYLE_V2_OPERATOR_VERSION
                } else {
                    CREATIVE_STYLE_OPERATOR_VERSION
                }
            ),
        ];
        // 只把有效分项在 color_order 中的相对次序计入：关闭项挪动不改观感。
        let effective_order: Vec<&str> = self
            .color_order
            .iter()
            .map(String::as_str)
            .filter(|key| self.color.as_ref().is_some_and(|c| c.key_effective(key)))
            .collect();
        if !effective_order.is_empty() {
            parts.push(format!("effective_order:{}", effective_order.join(",")));
        }
        if let Some(color) = &self.color {
            parts.extend(color.imaging_canonical());
        }
        if let Some(effects) = &self.effects {
            parts.extend(effects.imaging_canonical());
        }
        parts
    }

    #[must_use]
    pub fn imaging_identity(&self) -> String {
        digest(&self.imaging_canonical())
    }

    /// 生效分项实际需要的固定范围对象 ID（供出片依赖核对）。只取启用且非零分项：
    /// 停用的蒙版/皮肤保护不产生成像依赖，因而不挡出片（设计 §6 / 审阅 R4）。
    #[must_use]
    pub fn range_object_ids(&self) -> Vec<&str> {
        fn effective_range(range: &StyleRange, effective: bool) -> Option<&str> {
            (effective && !range.is_whole()).then_some(range.mask_id.as_str())
        }
        fn add<'a>(ids: &mut Vec<&'a str>, id: Option<&'a str>) {
            if let Some(id) = id
                && !ids.contains(&id)
            {
                ids.push(id);
            }
        }
        let Some(color) = self.color.as_ref() else {
            return Vec::new();
        };
        let mut ids: Vec<&str> = Vec::new();
        if let Some(gradient) = &color.gradient {
            add(
                &mut ids,
                effective_range(&gradient.range, gradient.component.is_effective()),
            );
        }
        if let Some(duotone) = &color.duotone {
            add(
                &mut ids,
                effective_range(&duotone.range, duotone.component.is_effective()),
            );
        }
        if let Some(selective) = &color.selective {
            add(
                &mut ids,
                effective_range(&selective.range, selective.component.is_effective()),
            );
        }
        if let Some(split) = &color.split_tone {
            add(
                &mut ids,
                effective_range(&split.range, split.component.is_effective()),
            );
        }
        if let Some(tone) = &color.film_tone {
            add(
                &mut ids,
                effective_range(&tone.range, tone.component.is_effective()),
            );
        }
        if let Some(matching) = &color.reference_match {
            for spec in [
                matching.luminance.as_ref().map(|v| &v.spec),
                matching.hue.as_ref().map(|v| &v.spec),
                matching.saturation.as_ref().map(|v| &v.spec),
            ]
            .into_iter()
            .flatten()
            {
                add(
                    &mut ids,
                    effective_range(&spec.range, spec.component.is_effective()),
                );
            }
            if matching.is_effective() {
                add(
                    &mut ids,
                    (!matching.protect_skin_range_id.is_empty())
                        .then_some(matching.protect_skin_range_id.as_str()),
                );
            }
        }
        ids
    }
}

// ── 校验辅助 ────────────────────────────────────────────────────────────────

fn validate_component(component: StyleComponent) -> Result<(), CreativeStyleError> {
    if component.strength_percent > STYLE_STRENGTH_MAX {
        Err(CreativeStyleError::StrengthOutOfRange)
    } else {
        Ok(())
    }
}

fn validate_range(range: &StyleRange) -> Result<(), CreativeStyleError> {
    // 蒙版 ID 非空即可，具体存在性由服务按引用核对（core 不持有对象本体）。
    if range.mask_id.len() > 128 {
        Err(CreativeStyleError::InvalidOrder)
    } else {
        Ok(())
    }
}

fn validate_tick(value: u16) -> Result<(), CreativeStyleError> {
    if value > STYLE_TICKS {
        Err(CreativeStyleError::TickOutOfRange)
    } else {
        Ok(())
    }
}

fn validate_hue(value: u16) -> Result<(), CreativeStyleError> {
    if value > 360 {
        Err(CreativeStyleError::HueOutOfRange)
    } else {
        Ok(())
    }
}

fn validate_region(region: HueRegion) -> Result<(), CreativeStyleError> {
    validate_hue(region.center)?;
    validate_tick(region.weight)
}

fn validate_match_spec(spec: &MatchComponentSpec) -> Result<(), CreativeStyleError> {
    validate_component(spec.component)?;
    validate_range(&spec.range)?;
    validate_tick(spec.protection)
}

fn validate_shape(shape: LightShape) -> Result<(), CreativeStyleError> {
    for value in [
        shape.center_x,
        shape.center_y,
        shape.radius_x,
        shape.radius_y,
        shape.feather,
    ] {
        validate_tick(value)?;
    }
    validate_hue(shape.rotation)
}

fn validate_stops(stops: &[StyleStop]) -> Result<(), CreativeStyleError> {
    if stops.len() < 2 || stops.len() > 16 {
        return Err(CreativeStyleError::InvalidStops);
    }
    let mut previous = None;
    for stop in stops {
        validate_tick(stop.position)?;
        if previous.is_some_and(|p| stop.position <= p) {
            return Err(CreativeStyleError::InvalidStops);
        }
        previous = Some(stop.position);
    }
    if stops.first().is_some_and(|s| s.position != 0)
        || stops.last().is_some_and(|s| s.position != STYLE_TICKS)
    {
        return Err(CreativeStyleError::InvalidStops);
    }
    Ok(())
}

fn validate_order(order: &[String]) -> Result<(), CreativeStyleError> {
    if order.len() != DEFAULT_COLOR_ORDER.len() {
        return Err(CreativeStyleError::InvalidOrder);
    }
    for key in DEFAULT_COLOR_ORDER {
        if order.iter().filter(|candidate| *candidate == key).count() != 1 {
            return Err(CreativeStyleError::InvalidOrder);
        }
    }
    Ok(())
}

// ── 分项身份与有效性 ────────────────────────────────────────────────────────

impl MatchComponentSpec {
    fn imaging_canonical(&self, name: &str, out: &mut Vec<String>) {
        if !self.component.is_effective() {
            return;
        }
        out.push(format!("{name}:{:03}", self.component.strength_percent));
        if !self.range.is_whole() {
            out.push(format!("{name}.range:{}", self.range.mask_id));
        }
        if self.protection != STYLE_TICKS {
            out.push(format!("{name}.protect:{}", self.protection));
        }
    }
}

impl ColorGrade {
    #[must_use]
    fn is_empty(&self) -> bool {
        self.gradient.is_none()
            && self.duotone.is_none()
            && self.selective.is_none()
            && self.split_tone.is_none()
            && self.film_tone.is_none()
            && self.reference_match.is_none()
    }

    fn key_effective(&self, key: &str) -> bool {
        match key {
            COLOR_GRADIENT_KEY => self
                .gradient
                .as_ref()
                .is_some_and(|s| s.component.is_effective()),
            COLOR_DUOTONE_KEY => self
                .duotone
                .as_ref()
                .is_some_and(|s| s.component.is_effective()),
            COLOR_SELECTIVE_KEY => self
                .selective
                .as_ref()
                .is_some_and(|s| s.component.is_effective()),
            COLOR_SPLIT_TONE_KEY => self
                .split_tone
                .as_ref()
                .is_some_and(|s| s.component.is_effective()),
            COLOR_FILM_TONE_KEY => self
                .film_tone
                .as_ref()
                .is_some_and(|s| s.component.is_effective()),
            COLOR_MATCH_KEY => self
                .reference_match
                .as_ref()
                .is_some_and(ReferenceMatch::is_effective),
            // LUT 的生效由单独槽决定，本段不重复计数。
            COLOR_LUT_KEY => false,
            _ => false,
        }
    }

    #[must_use]
    fn is_effective(&self) -> bool {
        DEFAULT_COLOR_ORDER
            .iter()
            .any(|key| self.key_effective(key))
    }

    fn canonical(&self) -> Vec<String> {
        let mut out = vec!["color".to_string()];
        if let Some(gradient) = &self.gradient {
            out.push(format!(
                "gradient:{}{:03}",
                gradient.component.enabled as u8, gradient.component.strength_percent
            ));
            out.push(format!("gradient.range:{}", gradient.range.mask_id));
            for stop in &gradient.stops {
                out.push(format!(
                    "gradient.stop:{}:{:02x}{:02x}{:02x}",
                    stop.position, stop.color[0], stop.color[1], stop.color[2]
                ));
            }
        }
        if let Some(duotone) = &self.duotone {
            out.push(format!(
                "duotone:{}{:03}:{}:{}:{:02x}{:02x}{:02x}:{:02x}{:02x}{:02x}",
                duotone.component.enabled as u8,
                duotone.component.strength_percent,
                duotone.balance,
                duotone.transition,
                duotone.shadow[0],
                duotone.shadow[1],
                duotone.shadow[2],
                duotone.highlight[0],
                duotone.highlight[1],
                duotone.highlight[2],
            ));
        }
        if let Some(selective) = &self.selective {
            out.push(format!(
                "selective:{}{:03}:{}:{}:{}",
                selective.component.enabled as u8,
                selective.component.strength_percent,
                selective.hue_center,
                selective.width,
                selective.feather
            ));
        }
        if let Some(split) = &self.split_tone {
            push_split(&mut out, "split_tone", split);
        }
        if let Some(tone) = &self.film_tone {
            push_split(&mut out, "film_tone", tone);
        }
        if let Some(matching) = &self.reference_match {
            out.push(format!("match.interp:{}", matching.interpretation));
            out.push(format!("match.neutral:{}", matching.protect_neutral as u8));
            out.push(format!("match.skin:{}", matching.protect_skin_range_id));
            if let Some(luma) = &matching.luminance {
                out.push(format!(
                    "match.luma:{}{:03}",
                    luma.spec.component.enabled as u8, luma.spec.component.strength_percent
                ));
                for pair in luma.points {
                    out.push(format!("match.luma.point:{}:{}", pair.input, pair.output));
                }
            }
            if let Some(hue) = &matching.hue {
                out.push(format!(
                    "match.hue:{}{:03}",
                    hue.spec.component.enabled as u8, hue.spec.component.strength_percent
                ));
            }
            if let Some(sat) = &matching.saturation {
                out.push(format!(
                    "match.sat:{}{:03}:{}",
                    sat.spec.component.enabled as u8, sat.spec.component.strength_percent, sat.gain
                ));
            }
        }
        out
    }

    #[allow(clippy::too_many_lines, reason = "逐分项追加有效值，拆开无收益")]
    fn imaging_canonical(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(gradient) = &self.gradient
            && gradient.component.is_effective()
        {
            out.push(format!(
                "gradient:{:03}",
                gradient.component.strength_percent
            ));
            if !gradient.range.is_whole() {
                out.push(format!("gradient.range:{}", gradient.range.mask_id));
            }
            for stop in &gradient.stops {
                out.push(format!(
                    "gradient.stop:{}:{:02x}{:02x}{:02x}",
                    stop.position, stop.color[0], stop.color[1], stop.color[2]
                ));
            }
        }
        if let Some(duotone) = &self.duotone
            && duotone.component.is_effective()
        {
            out.push(format!(
                "duotone:{:03}:{}:{}",
                duotone.component.strength_percent, duotone.balance, duotone.transition
            ));
            out.push(format!(
                "duotone.colors:{:02x}{:02x}{:02x}:{:02x}{:02x}{:02x}",
                duotone.shadow[0],
                duotone.shadow[1],
                duotone.shadow[2],
                duotone.highlight[0],
                duotone.highlight[1],
                duotone.highlight[2]
            ));
        }
        if let Some(selective) = &self.selective
            && selective.component.is_effective()
        {
            out.push(format!(
                "selective:{:03}:{}:{}:{}",
                selective.component.strength_percent,
                selective.hue_center,
                selective.width,
                selective.feather
            ));
        }
        if let Some(split) = &self.split_tone
            && split.component.is_effective()
        {
            push_split_imaging(&mut out, "split_tone", split);
        }
        if let Some(tone) = &self.film_tone
            && tone.component.is_effective()
        {
            push_split_imaging(&mut out, "film_tone", tone);
        }
        if let Some(matching) = &self.reference_match
            && matching.is_effective()
        {
            out.push(format!("match.interp:{}", matching.interpretation));
            if matching.protect_neutral {
                out.push("match.neutral".to_string());
            }
            if !matching.protect_skin_range_id.is_empty() {
                out.push(format!("match.skin:{}", matching.protect_skin_range_id));
            }
            if let Some(luma) = &matching.luminance {
                luma.spec.imaging_canonical("match.luma", &mut out);
                for pair in luma.points {
                    out.push(format!("match.luma.point:{}:{}", pair.input, pair.output));
                }
            }
            if let Some(hue) = &matching.hue {
                hue.spec.imaging_canonical("match.hue", &mut out);
                out.push(format!(
                    "match.hue.zones:{}:{}:{}:{}:{}:{}",
                    hue.shadow.center,
                    hue.shadow.weight,
                    hue.mid.center,
                    hue.mid.weight,
                    hue.high.center,
                    hue.high.weight
                ));
            }
            if let Some(sat) = &matching.saturation {
                sat.spec.imaging_canonical("match.sat", &mut out);
                out.push(format!("match.sat.gain:{}", sat.gain));
            }
        }
        out
    }
}

fn push_split(out: &mut Vec<String>, name: &str, split: &SplitTone) {
    out.push(format!(
        "{name}:{}{:03}:{}:{}:{}:{}",
        split.component.enabled as u8,
        split.component.strength_percent,
        split.shadow_hue,
        split.shadow_sat,
        split.highlight_hue,
        split.highlight_sat
    ));
    out.push(format!("{name}.range:{}", split.range.mask_id));
}

fn push_split_imaging(out: &mut Vec<String>, name: &str, split: &SplitTone) {
    out.push(format!(
        "{name}:{:03}:{}:{}:{}:{}",
        split.component.strength_percent,
        split.shadow_hue,
        split.shadow_sat,
        split.highlight_hue,
        split.highlight_sat
    ));
    if !split.range.is_whole() {
        out.push(format!("{name}.range:{}", split.range.mask_id));
    }
}

impl ReferenceMatch {
    #[must_use]
    fn is_effective(&self) -> bool {
        self.luminance
            .as_ref()
            .is_some_and(|s| s.spec.component.is_effective())
            || self
                .hue
                .as_ref()
                .is_some_and(|s| s.spec.component.is_effective())
            || self
                .saturation
                .as_ref()
                .is_some_and(|s| s.spec.component.is_effective())
    }
}

impl EffectStack {
    #[must_use]
    fn is_empty(&self) -> bool {
        self.fade.is_none()
            && self.vignette.is_none()
            && self.spot.is_none()
            && self.leak.is_none()
            && self.local_light.is_none()
            && self.soft_focus.is_none()
            && self.glow_ext.is_none()
            && self.grain_size.is_none()
    }

    #[must_use]
    fn is_effective(&self) -> bool {
        self.fade
            .as_ref()
            .is_some_and(|s| s.component.is_effective())
            || self
                .vignette
                .as_ref()
                .is_some_and(|s| s.component.is_effective())
            || self
                .spot
                .as_ref()
                .is_some_and(|s| s.component.is_effective())
            || self
                .leak
                .as_ref()
                .is_some_and(|s| s.component.is_effective())
            || self
                .local_light
                .as_ref()
                .is_some_and(|s| s.component.is_effective())
            || self
                .soft_focus
                .as_ref()
                .is_some_and(|s| s.component.is_effective())
            || self
                .glow_ext
                .as_ref()
                .is_some_and(|s| s.component.is_effective())
            || self
                .grain_size
                .as_ref()
                .is_some_and(|s| s.component.is_effective())
    }

    #[allow(clippy::too_many_lines, reason = "逐分项追加，拆开无收益")]
    fn canonical(&self) -> Vec<String> {
        let mut out = vec!["effects".to_string()];
        if let Some(fade) = &self.fade {
            out.push(format!(
                "fade:{}{:03}",
                fade.component.enabled as u8, fade.component.strength_percent
            ));
        }
        if let Some(vignette) = &self.vignette {
            out.push(format!(
                "vignette:{}{:03}:{}:{}",
                vignette.component.enabled as u8,
                vignette.component.strength_percent,
                vignette.inner,
                vignette.outer
            ));
        }
        if let Some(spot) = &self.spot {
            push_shape(&mut out, "spot", spot.component, spot.color, spot.shape);
        }
        if let Some(leak) = &self.leak {
            push_shape(&mut out, "leak", leak.component, leak.color, leak.shape);
        }
        if let Some(local) = &self.local_light {
            out.push(format!(
                "local_light:{}{:03}:{}:{}",
                local.component.enabled as u8,
                local.component.strength_percent,
                local.ev_tenths,
                shape_text(local.shape)
            ));
        }
        if let Some(soft) = &self.soft_focus {
            out.push(format!(
                "soft_focus:{}{:03}:{}",
                soft.component.enabled as u8, soft.component.strength_percent, soft.radius
            ));
        }
        if let Some(glow) = &self.glow_ext {
            out.push(format!(
                "glow_ext:{}{:03}:{}:{}",
                glow.component.enabled as u8,
                glow.component.strength_percent,
                glow.threshold,
                glow.radius
            ));
        }
        if let Some(grain) = &self.grain_size {
            out.push(format!(
                "grain_size:{}{:03}:{}",
                grain.component.enabled as u8, grain.component.strength_percent, grain.coarseness
            ));
        }
        out
    }

    #[allow(clippy::too_many_lines, reason = "逐分项追加有效值，拆开无收益")]
    fn imaging_canonical(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(fade) = &self.fade
            && fade.component.is_effective()
        {
            out.push(format!("fade:{:03}", fade.component.strength_percent));
        }
        if let Some(vignette) = &self.vignette
            && vignette.component.is_effective()
        {
            out.push(format!(
                "vignette:{:03}:{}:{}",
                vignette.component.strength_percent, vignette.inner, vignette.outer
            ));
        }
        if let Some(spot) = &self.spot
            && spot.component.is_effective()
        {
            push_shape_imaging(&mut out, "spot", spot.component, spot.color, spot.shape);
        }
        if let Some(leak) = &self.leak
            && leak.component.is_effective()
        {
            push_shape_imaging(&mut out, "leak", leak.component, leak.color, leak.shape);
        }
        if let Some(local) = &self.local_light
            && local.component.is_effective()
        {
            out.push(format!(
                "local_light:{:03}:{}:{}",
                local.component.strength_percent,
                local.ev_tenths,
                shape_text(local.shape)
            ));
        }
        if let Some(soft) = &self.soft_focus
            && soft.component.is_effective()
        {
            out.push(format!(
                "soft_focus:{:03}:{}",
                soft.component.strength_percent, soft.radius
            ));
        }
        if let Some(glow) = &self.glow_ext
            && glow.component.is_effective()
        {
            out.push(format!(
                "glow_ext:{:03}:{}:{}",
                glow.component.strength_percent, glow.threshold, glow.radius
            ));
        }
        if let Some(grain) = &self.grain_size
            && grain.component.is_effective()
        {
            out.push(format!(
                "grain_size:{:03}:{}",
                grain.component.strength_percent, grain.coarseness
            ));
        }
        out
    }
}

fn shape_text(shape: LightShape) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}",
        shape.center_x,
        shape.center_y,
        shape.radius_x,
        shape.radius_y,
        shape.feather,
        shape.rotation
    )
}

fn push_shape(
    out: &mut Vec<String>,
    name: &str,
    component: StyleComponent,
    color: [u8; 3],
    shape: LightShape,
) {
    out.push(format!(
        "{name}:{}{:03}:{:02x}{:02x}{:02x}:{}",
        component.enabled as u8,
        component.strength_percent,
        color[0],
        color[1],
        color[2],
        shape_text(shape)
    ));
}

fn push_shape_imaging(
    out: &mut Vec<String>,
    name: &str,
    component: StyleComponent,
    color: [u8; 3],
    shape: LightShape,
) {
    out.push(format!(
        "{name}:{:03}:{:02x}{:02x}{:02x}:{}",
        component.strength_percent,
        color[0],
        color[1],
        color[2],
        shape_text(shape)
    ));
}

// ── 源图调色运行时算子 ──────────────────────────────────────────────────────

/// 编译后的单个调色效果。按 `color_order` 中有效键的顺序保存，逐项施加。
#[derive(Debug, Clone, PartialEq)]
pub enum ColorEffect {
    Gradient(GradientMap),
    Duotone(Duotone),
    Selective(SelectiveColor),
    SplitTone(SplitTone),
    FilmTone(SplitTone),
    MatchLuminance(LuminanceMap),
    MatchHue(HueMap),
    MatchSaturation(SaturationMap),
}

/// 源图调色算子：配方编译期从 [`CreativeStyleSegment`] 装配，执行侧只消费它。
/// `effects` 已按生效顺序排好；每项作用范围权重在 0…1（全图为 1），服务按命名蒙版解析。
#[derive(Debug, Clone, PartialEq)]
pub struct ColorOps {
    effects: Vec<ColorEffect>,
    /// 与 `effects` 等长，逐项作用范围权重（0…1）。
    weights: Vec<f32>,
    protect_neutral: bool,
    /// 指定皮肤覆盖的最终保护权重（0…1，1 为完全保护），只衰减色调与饱和度两项。
    skin_protection: f32,
}

impl ColorOps {
    /// 从段装配算子。无有效分项时返回 `None`；`skin_protection` 由服务按当次确认覆盖解析。
    #[must_use]
    pub fn from_segment(segment: &CreativeStyleSegment, skin_protection: f32) -> Option<Self> {
        Self::from_segment_with_anchor(segment, skin_protection).0
    }

    /// 同 [`Self::from_segment`]，并返回 LUT 组锚点：`color_order` 中位于 LUT 键之前的
    /// 有效创意调色项数量（用于有序 LUT 栈与创意调色的相对顺序）。
    #[must_use]
    pub fn from_segment_with_anchor(
        segment: &CreativeStyleSegment,
        skin_protection: f32,
    ) -> (Option<Self>, usize) {
        let Some(color) = segment.color.as_ref() else {
            return (None, 0);
        };
        let mut effects = Vec::new();
        let mut weights = Vec::new();
        let mut anchor = 0usize;
        let mut anchored = false;
        for key in &segment.color_order {
            if key == COLOR_LUT_KEY {
                anchor = effects.len();
                anchored = true;
                continue;
            }
            match key.as_str() {
                COLOR_GRADIENT_KEY => {
                    if let Some(g) = &color.gradient
                        && g.component.is_effective()
                    {
                        effects.push(ColorEffect::Gradient(g.clone()));
                        weights.push(g.component.strength());
                    }
                }
                COLOR_DUOTONE_KEY => {
                    if let Some(d) = &color.duotone
                        && d.component.is_effective()
                    {
                        effects.push(ColorEffect::Duotone(d.clone()));
                        weights.push(d.component.strength());
                    }
                }
                COLOR_SELECTIVE_KEY => {
                    if let Some(s) = &color.selective
                        && s.component.is_effective()
                    {
                        effects.push(ColorEffect::Selective(s.clone()));
                        weights.push(s.component.strength());
                    }
                }
                COLOR_SPLIT_TONE_KEY => {
                    if let Some(s) = &color.split_tone
                        && s.component.is_effective()
                    {
                        effects.push(ColorEffect::SplitTone(s.clone()));
                        weights.push(s.component.strength());
                    }
                }
                COLOR_FILM_TONE_KEY => {
                    if let Some(s) = &color.film_tone
                        && s.component.is_effective()
                    {
                        effects.push(ColorEffect::FilmTone(s.clone()));
                        weights.push(s.component.strength());
                    }
                }
                COLOR_MATCH_KEY => {
                    if let Some(m) = &color.reference_match {
                        let protect = |spec: &MatchComponentSpec| {
                            spec.component.strength() * spec_protection(spec)
                        };
                        if let Some(l) = &m.luminance
                            && l.spec.component.is_effective()
                        {
                            effects.push(ColorEffect::MatchLuminance(l.clone()));
                            weights.push(protect(&l.spec));
                        }
                        if let Some(h) = &m.hue
                            && h.spec.component.is_effective()
                        {
                            effects.push(ColorEffect::MatchHue(h.clone()));
                            weights.push(protect(&h.spec) * (1.0 - skin_protection));
                        }
                        if let Some(s) = &m.saturation
                            && s.spec.component.is_effective()
                        {
                            effects.push(ColorEffect::MatchSaturation(s.clone()));
                            weights.push(protect(&s.spec) * (1.0 - skin_protection));
                        }
                    }
                }
                // LUT 由既有单 LUT 步骤单独执行，本算子不重复。
                _ => {}
            }
        }
        if effects.is_empty() {
            return (None, if anchored { anchor } else { 0 });
        }
        (
            Some(Self {
                effects,
                weights,
                protect_neutral: color
                    .reference_match
                    .as_ref()
                    .is_some_and(|m| m.protect_neutral),
                skin_protection: skin_protection.clamp(0.0, 1.0),
            }),
            if anchored { anchor } else { 0 },
        )
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// GPU 颜色链的调色算子表：与 [`Self::apply`] 同一份顺序、参数与权重，逐项施加。
    #[must_use]
    pub fn chain_ops(&self) -> Vec<crate::plan::ColorChainColorOp> {
        use crate::plan::ColorChainColorOp;
        self.effects
            .iter()
            .zip(self.weights.iter())
            .map(|(effect, weight)| {
                let weight = *weight;
                match effect {
                    ColorEffect::Gradient(g) => ColorChainColorOp::Gradient {
                        weight,
                        stops: g
                            .stops
                            .iter()
                            .map(|stop| (stop.position, stop.color))
                            .collect(),
                    },
                    ColorEffect::Duotone(d) => ColorChainColorOp::Duotone {
                        weight,
                        shadow: d.shadow,
                        highlight: d.highlight,
                        balance: d.balance,
                        transition: d.transition,
                    },
                    ColorEffect::Selective(s) => ColorChainColorOp::Selective {
                        weight,
                        hue_center: s.hue_center,
                        width: s.width,
                        feather: s.feather,
                    },
                    ColorEffect::SplitTone(s) => ColorChainColorOp::SplitTone {
                        weight,
                        shadow_hue: s.shadow_hue,
                        shadow_sat: s.shadow_sat,
                        highlight_hue: s.highlight_hue,
                        highlight_sat: s.highlight_sat,
                        film_tone: false,
                    },
                    ColorEffect::FilmTone(s) => ColorChainColorOp::SplitTone {
                        weight,
                        shadow_hue: s.shadow_hue,
                        shadow_sat: s.shadow_sat,
                        highlight_hue: s.highlight_hue,
                        highlight_sat: s.highlight_sat,
                        film_tone: true,
                    },
                    ColorEffect::MatchLuminance(m) => ColorChainColorOp::MatchLuminance {
                        weight,
                        points: [
                            (m.points[0].input, m.points[0].output),
                            (m.points[1].input, m.points[1].output),
                            (m.points[2].input, m.points[2].output),
                        ],
                    },
                    ColorEffect::MatchHue(m) => ColorChainColorOp::MatchHue {
                        weight,
                        shadow: (m.shadow.center, m.shadow.weight),
                        mid: (m.mid.center, m.mid.weight),
                        high: (m.high.center, m.high.weight),
                        protect_neutral: self.protect_neutral,
                    },
                    ColorEffect::MatchSaturation(m) => ColorChainColorOp::MatchSaturation {
                        weight,
                        gain: m.gain,
                        protect_neutral: self.protect_neutral,
                    },
                }
            })
            .collect()
    }

    /// 施加到线性 RGB。工作白以上的像素对匹配类效果免疫（设计 §2），
    /// 其余效果走有界代理差值回写，保留负通道与超白余量，alpha 不动。
    pub fn apply(&self, rgb: &mut [f32; 3]) {
        self.apply_range(rgb, 0, self.effects.len());
    }

    /// 已编译有效效果数量（用于 LUT 组锚点越界收紧）。
    #[must_use]
    pub fn len(&self) -> usize {
        self.effects.len()
    }

    /// 只施加 `[start, end)` 区间的有效效果；用于在 LUT 组前后分段求值。
    pub fn apply_range(&self, rgb: &mut [f32; 3], start: usize, end: usize) {
        let end = end.min(self.effects.len());
        let start = start.min(end);
        for (effect, weight) in self.effects[start..end]
            .iter()
            .zip(self.weights[start..end].iter())
        {
            if *weight <= 0.0 {
                continue;
            }
            // 匹配类在亮度衰减 0 处跳过（工作白以上/非有限），保留原值。
            let match_decay = working_luma_weight(rgb);
            match effect {
                ColorEffect::Gradient(g) => apply_gradient(rgb, g, *weight),
                ColorEffect::Duotone(d) => apply_duotone(rgb, d, *weight),
                ColorEffect::Selective(s) => apply_selective(rgb, s, *weight),
                ColorEffect::SplitTone(s) => apply_split_tone(rgb, s, *weight, false),
                ColorEffect::FilmTone(s) => apply_split_tone(rgb, s, *weight, true),
                ColorEffect::MatchLuminance(m) => {
                    if match_decay > 0.0 {
                        apply_match_luminance(rgb, m, *weight * match_decay);
                    }
                }
                ColorEffect::MatchHue(m) => {
                    if match_decay > 0.0 {
                        apply_match_hue(rgb, m, *weight * match_decay, self.protect_neutral);
                    }
                }
                ColorEffect::MatchSaturation(m) => {
                    if match_decay > 0.0 {
                        apply_match_saturation(rgb, m, *weight * match_decay, self.protect_neutral);
                    }
                }
            }
        }
    }
}

fn spec_protection(spec: &MatchComponentSpec) -> f32 {
    spec.protection as f32 / STYLE_TICKS as f32
}

/// sRGB 有界代理的 HSL（与 `mix.rs` 同口径，色度低于阈值视作灰）。
const CHROMA_EPSILON: f32 = 1e-6;
const CHROMA_KNEE: f32 = 0.10;

fn proxy_of(rgb: &[f32; 3]) -> [f32; 3] {
    [
        srgb_encode(rgb[0]).clamp(0.0, 1.0),
        srgb_encode(rgb[1]).clamp(0.0, 1.0),
        srgb_encode(rgb[2]).clamp(0.0, 1.0),
    ]
}

fn hsl_of(proxy: &[f32; 3]) -> (f32, f32, f32) {
    let max = proxy[0].max(proxy[1]).max(proxy[2]);
    let min = proxy[0].min(proxy[1]).min(proxy[2]);
    let chroma = max - min;
    let hue = if chroma <= CHROMA_EPSILON {
        0.0
    } else {
        let [r, g, b] = *proxy;
        let sector = if r >= g && r >= b {
            (g - b) / chroma
        } else if g >= b {
            (b - r) / chroma + 2.0
        } else {
            (r - g) / chroma + 4.0
        };
        (sector.rem_euclid(6.0) * 60.0).min(360.0 - f32::EPSILON)
    };
    let lightness = f32::midpoint(max, min);
    let denominator = 1.0 - (2.0 * lightness - 1.0).abs();
    let saturation = if denominator <= CHROMA_EPSILON {
        0.0
    } else {
        (chroma / denominator).clamp(0.0, 1.0)
    };
    (hue, saturation, lightness)
}

fn hsl_to_rgb(hue: f32, saturation: f32, lightness: f32) -> [f32; 3] {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = hue / 60.0;
    let second = chroma * (1.0 - (sector.rem_euclid(2.0) - 1.0).abs());
    let (r, g, b) = if sector < 1.0 {
        (chroma, second, 0.0)
    } else if sector < 2.0 {
        (second, chroma, 0.0)
    } else if sector < 3.0 {
        (0.0, chroma, second)
    } else if sector < 4.0 {
        (0.0, second, chroma)
    } else if sector < 5.0 {
        (second, 0.0, chroma)
    } else {
        (chroma, 0.0, second)
    };
    let base = lightness - chroma / 2.0;
    [r + base, g + base, b + base]
}

fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn chroma_gate(chroma: f32) -> f32 {
    smoothstep((chroma / CHROMA_KNEE).min(1.0))
}

/// 以差值回写：只把代理变换前后的线性增量叠加到工作值，扩展值与 alpha 都不动。
fn write_delta(rgb: &mut [f32; 3], before: &[f32; 3], mapped: [f32; 3]) {
    for (channel, value) in rgb.iter_mut().enumerate() {
        *value += srgb_decode(mapped[channel]) - srgb_decode(before[channel]);
    }
}

/// 工作亮度衰减：Y 从 0.9 升到工作白 1.0 时权重由全效降到零，Y≥1 不参与。
/// 返回 0…1 的权重。
#[must_use]
pub fn working_luma_weight(rgb: &[f32; 3]) -> f32 {
    let y = crate::hdr::luma(rgb);
    if !y.is_finite() || y >= 1.0 {
        return 0.0;
    }
    if y <= 0.9 {
        return 1.0;
    }
    1.0 - smoothstep((y - 0.9) / 0.1)
}

// ── 各调色效果的像素实现 ────────────────────────────────────────────────────

/// 在代理 HSL 亮度轴上按色标插值，得到目标代理色，再以差值回写。
fn apply_gradient(rgb: &mut [f32; 3], map: &GradientMap, weight: f32) {
    let proxy = proxy_of(rgb);
    let (_, _, lightness) = hsl_of(&proxy);
    let pos = (lightness * STYLE_TICKS as f32).round() as u16;
    let mapped = interpolate_stops(&map.stops, pos);
    let mut target = mapped;
    // 按强度混合目标色与代理原色，再回写线性增量。
    for channel in 0..3 {
        target[channel] = proxy[channel] + (target[channel] - proxy[channel]) * weight;
    }
    write_delta(rgb, &proxy, target);
}

fn interpolate_stops(stops: &[StyleStop], pos: u16) -> [f32; 3] {
    for pair in stops.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if pos <= b.position {
            let span = (b.position - a.position) as f32;
            let t = if span <= 0.0 {
                0.0
            } else {
                ((pos - a.position) as f32 / span).clamp(0.0, 1.0)
            };
            let t = smoothstep(t);
            return [
                (a.color[0] as f32 + (b.color[0] as f32 - a.color[0] as f32) * t) / 255.0,
                (a.color[1] as f32 + (b.color[1] as f32 - a.color[1] as f32) * t) / 255.0,
                (a.color[2] as f32 + (b.color[2] as f32 - a.color[2] as f32) * t) / 255.0,
            ];
        }
    }
    let last = stops.last().map_or([0u8; 3], |s| s.color);
    [
        last[0] as f32 / 255.0,
        last[1] as f32 / 255.0,
        last[2] as f32 / 255.0,
    ]
}

/// 双色调：按明度在暗/亮色间插值，平衡点与过渡宽度决定交接区；保持明度趋势。
fn apply_duotone(rgb: &mut [f32; 3], duo: &Duotone, weight: f32) {
    let proxy = proxy_of(rgb);
    let (_, _, lightness) = hsl_of(&proxy);
    let balance = duo.balance as f32 / STYLE_TICKS as f32;
    let width = (duo.transition as f32 / STYLE_TICKS as f32).max(0.02);
    let t = smoothstep(((lightness - balance) / width + 0.5).clamp(0.0, 1.0));
    let shadow = [
        duo.shadow[0] as f32 / 255.0,
        duo.shadow[1] as f32 / 255.0,
        duo.shadow[2] as f32 / 255.0,
    ];
    let highlight = [
        duo.highlight[0] as f32 / 255.0,
        duo.highlight[1] as f32 / 255.0,
        duo.highlight[2] as f32 / 255.0,
    ];
    let mut target = [0.0; 3];
    for channel in 0..3 {
        let duo_color = shadow[channel] + (highlight[channel] - shadow[channel]) * t;
        let blended = proxy[channel] + (duo_color - proxy[channel]) * weight;
        target[channel] = blended;
    }
    write_delta(rgb, &proxy, target);
}

/// 选择性留色：色相落在中心附近保留，范围外饱和度逐渐降低。跨零点用圆周差。
fn apply_selective(rgb: &mut [f32; 3], sel: &SelectiveColor, weight: f32) {
    let proxy = proxy_of(rgb);
    let (hue, saturation, lightness) = hsl_of(&proxy);
    let chroma = proxy[0].max(proxy[1]).max(proxy[2]) - proxy[0].min(proxy[1]).min(proxy[2]);
    if chroma <= CHROMA_EPSILON {
        return;
    }
    let diff = (hue - sel.hue_center as f32)
        .abs()
        .min(360.0 - (hue - sel.hue_center as f32).abs());
    let half_width = (sel.width as f32 / STYLE_TICKS as f32) * 180.0;
    let feather = (sel.feather as f32 / STYLE_TICKS as f32) * 180.0;
    let inside = 1.0 - smoothstep(((diff - half_width) / feather.max(1.0)).clamp(0.0, 1.0));
    // 范围外饱和度按 (1 - inside) 衰减，受强度与色度闸门约束。
    let gate = chroma_gate(chroma);
    let reduced = saturation * (1.0 - (1.0 - inside) * weight * gate);
    let mapped = hsl_to_rgb(hue, reduced, lightness);
    write_delta(rgb, &proxy, mapped);
}

/// 分区染色与胶片色调：按明度在阴影/高光间混入所选色相与饱和度，保持明度。
/// `film_tone` 时走更软的过渡以复用分区插值但不改显影白平衡。
fn apply_split_tone(rgb: &mut [f32; 3], tone: &SplitTone, weight: f32, film_tone: bool) {
    let proxy = proxy_of(rgb);
    let (_, _, lightness) = hsl_of(&proxy);
    let t = if film_tone {
        smoothstep(lightness)
    } else {
        lightness
    };
    let hue_deg = tone.shadow_hue as f32 + (tone.highlight_hue as f32 - tone.shadow_hue as f32) * t;
    let sat = (tone.shadow_sat as f32 + (tone.highlight_sat as f32 - tone.shadow_sat as f32) * t)
        / STYLE_STRENGTH_MAX as f32;
    // 保持原明度，只把色相/饱和度向目标混合。
    let tinted = hsl_to_rgb(hue_deg, sat, lightness);
    let mut target = [0.0; 3];
    for channel in 0..3 {
        target[channel] = proxy[channel] + (tinted[channel] - proxy[channel]) * weight;
    }
    write_delta(rgb, &proxy, target);
}

/// 明暗匹配：在工作亮度上做单调分段映射，三通道按映射后/原亮度同比缩放。
fn apply_match_luminance(rgb: &mut [f32; 3], map: &LuminanceMap, weight: f32) {
    let y = crate::hdr::luma(rgb);
    if y <= 0.0 || !y.is_finite() {
        return;
    }
    let input = (y * STYLE_TICKS as f32).round() as u16;
    let [a, b, c] = map.points;
    let mapped_ticks = if input <= a.input {
        // 黑端到首点：线性从 0 到 a.output。
        a.output as f32 * input as f32 / a.input.max(1) as f32
    } else if input <= b.input {
        let t = (input - a.input) as f32 / (b.input - a.input).max(1) as f32;
        a.output as f32 + (b.output as f32 - a.output as f32) * t
    } else if input <= c.input {
        let t = (input - b.input) as f32 / (c.input - b.input).max(1) as f32;
        b.output as f32 + (c.output as f32 - b.output as f32) * t
    } else {
        // 末点到白端：线性从 c.output 到 1000。
        let t = (input - c.input) as f32 / (STYLE_TICKS - c.input).max(1) as f32;
        c.output as f32 + (STYLE_TICKS as f32 - c.output as f32) * t
    };
    let target_y = (mapped_ticks / STYLE_TICKS as f32).max(0.0);
    let scale = 1.0 + (target_y / y - 1.0) * weight;
    for channel in rgb.iter_mut() {
        *channel *= scale;
    }
}

/// 圆周最短色相差（度，−180…180）。
fn hue_delta(from: f32, to: f32) -> f32 {
    let d = (to - from).rem_euclid(360.0);
    if d > 180.0 { d - 360.0 } else { d }
}

/// 色调匹配：按输入明度在阴影/中间/高光的色相方向间取最短圆周差，按区域权重转角。
fn apply_match_hue(rgb: &mut [f32; 3], map: &HueMap, weight: f32, protect_neutral: bool) {
    let proxy = proxy_of(rgb);
    let (hue, saturation, lightness) = hsl_of(&proxy);
    let max = proxy[0].max(proxy[1]).max(proxy[2]);
    let min = proxy[0].min(proxy[1]).min(proxy[2]);
    let chroma = max - min;
    if chroma <= CHROMA_EPSILON {
        return;
    }
    let gate = chroma_gate(chroma);
    let neutral_gate = if protect_neutral { gate } else { 1.0 };
    let (region_hue, region_weight) = if lightness < 0.34 {
        (map.shadow.center as f32, map.shadow.weight)
    } else if lightness < 0.66 {
        // 在阴影与中间调之间平滑混合方向权重。
        let t = (lightness - 0.34) / 0.32;
        (
            map.shadow.center as f32
                + hue_delta(map.shadow.center as f32, map.mid.center as f32) * t,
            region_blend(map.shadow.weight, map.mid.weight, t),
        )
    } else {
        let t = ((lightness - 0.66) / 0.34).clamp(0.0, 1.0);
        (
            map.mid.center as f32 + hue_delta(map.mid.center as f32, map.high.center as f32) * t,
            region_blend(map.mid.weight, map.high.weight, t),
        )
    };
    let direction = hue_delta(hue, region_hue) * (region_weight as f32 / STYLE_TICKS as f32);
    let shift = direction * weight * gate * neutral_gate;
    let mapped = hsl_to_rgb((hue + shift).rem_euclid(360.0), saturation, lightness);
    write_delta(rgb, &proxy, mapped);
}

fn region_blend(a: u16, b: u16, t: f32) -> u16 {
    (a as f32 + (b as f32 - a as f32) * t).round() as u16
}

/// 饱和度匹配：按有界增益渐进调整，纯灰保持；中性色保护按色度闸门衰减。
fn apply_match_saturation(
    rgb: &mut [f32; 3],
    map: &SaturationMap,
    weight: f32,
    protect_neutral: bool,
) {
    let proxy = proxy_of(rgb);
    let (hue, saturation, lightness) = hsl_of(&proxy);
    let max = proxy[0].max(proxy[1]).max(proxy[2]);
    let min = proxy[0].min(proxy[1]).min(proxy[2]);
    let chroma = max - min;
    if chroma <= CHROMA_EPSILON {
        return;
    }
    let gain = map.gain as f32 / STYLE_TICKS as f32;
    let target_sat = (saturation * gain).clamp(0.0, 1.0);
    let gate = chroma_gate(chroma);
    let neutral_gate = if protect_neutral { gate } else { 1.0 };
    let effective = saturation + (target_sat - saturation) * weight * neutral_gate;
    let mapped = hsl_to_rgb(hue, effective, lightness);
    write_delta(rgb, &proxy, mapped);
}

// ── 构图后光效运行时算子 ────────────────────────────────────────────────────

/// 编译后的构图后效果。按固定顺序施加：褪色 → 暗角 → 光斑 → 漏光 →
/// 局部光照 → 柔焦 → 辉光 → 颗粒。胶片质感由既有 `film_style` 承担。
#[derive(Debug, Clone, PartialEq)]
pub struct EffectOps {
    fade: Option<f32>,
    vignette: Option<(f32, f32, f32)>, // (strength, inner, outer)
    spot: Option<(f32, [f32; 3], LightShape)>,
    leak: Option<(f32, [f32; 3], LightShape)>,
    local_light: Option<(f32, f32, LightShape)>, // (strength, ev_tenths/8, shape)
    soft_focus: Option<(f32, u8)>,
    glow: Option<(f32, u16, u8)>,  // (strength, threshold, radius)
    grain: Option<(f32, u8, u64)>, // (strength, coarseness, seed)
}

impl EffectOps {
    /// 从效果段 + 胶片辉光/颗粒强度 + 原片种子装配。全关时返回 `None`。
    #[must_use]
    pub fn from_stack(
        stack: Option<&EffectStack>,
        film_glow: Option<f32>,
        film_grain: Option<f32>,
        seed: u64,
        v2: bool,
    ) -> Option<Self> {
        let default_stack = EffectStack::default();
        let effects = stack.unwrap_or(&default_stack);
        let color = |c: [u8; 3]| {
            [
                srgb_decode(c[0] as f32 / 255.0),
                srgb_decode(c[1] as f32 / 255.0),
                srgb_decode(c[2] as f32 / 255.0),
            ]
        };
        let fade = effects
            .fade
            .as_ref()
            .filter(|s| s.component.is_effective())
            .map(|s| s.component.strength());
        let vignette = effects
            .vignette
            .as_ref()
            .filter(|s| s.component.is_effective())
            .map(|s| {
                (
                    s.component.strength(),
                    s.inner as f32 / STYLE_TICKS as f32,
                    s.outer as f32 / STYLE_TICKS as f32,
                )
            });
        let spot = effects
            .spot
            .as_ref()
            .filter(|s| s.component.is_effective())
            .map(|s| (s.component.strength(), color(s.color), s.shape));
        let leak = effects
            .leak
            .as_ref()
            .filter(|s| s.component.is_effective())
            .map(|s| (s.component.strength(), color(s.color), s.shape));
        let local_light = effects
            .local_light
            .as_ref()
            .filter(|s| s.component.is_effective())
            .map(|s| (s.component.strength(), s.ev_tenths as f32 / 8.0, s.shape));
        let ext_glow = effects
            .glow_ext
            .as_ref()
            .filter(|s| s.component.is_effective());
        let ext_grain = effects
            .grain_size
            .as_ref()
            .filter(|s| s.component.is_effective());
        // V4-14/7：v1 保留旧算子与「较大值」语义，不执行共享邻域；
        // v2 由启用且非零的扩展接管同类强度与细节，停用或归零恢复基础（基础在配方侧旁路）。
        let (soft_focus, glow, grain) = if v2 {
            let soft_focus = effects
                .soft_focus
                .as_ref()
                .filter(|s| s.component.is_effective())
                .map(|s| (s.component.strength(), s.radius));
            let glow = ext_glow.map(|s| (s.component.strength(), s.threshold, s.radius));
            let grain = ext_grain.map(|s| (s.component.strength(), s.coarseness, seed));
            (soft_focus, glow, grain)
        } else {
            let grain = ext_grain
                .map(|s| {
                    (
                        s.component.strength().max(film_grain.unwrap_or(0.0)),
                        s.coarseness,
                        seed,
                    )
                })
                .or_else(|| film_grain.map(|u| (u, 1, seed)));
            (None, None, grain)
        };
        let _ = film_glow;
        let ops = Self {
            fade,
            vignette,
            spot,
            leak,
            local_light,
            soft_focus,
            glow,
            grain,
        };
        (!ops.is_empty()).then_some(ops)
    }

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.fade.is_none()
            && self.vignette.is_none()
            && self.spot.is_none()
            && self.leak.is_none()
            && self.local_light.is_none()
            && self.soft_focus.is_none()
            && self.glow.is_none()
            && self.grain.is_none()
    }

    /// 逐像素的构图后点效果（褪色/暗角/光斑/漏光/局部光照/颗粒）。
    /// 邻域类（柔焦/辉光）由执行侧的共享帧算子处理，这里只留下可用的点分量。
    /// `ox/oy` 为该像素在完整 O 格的坐标，`full_w/full_h` 为完整构图尺寸。
    pub fn apply_pixel(&self, rgba: &mut [f32; 4], ox: u32, oy: u32, full_w: u32, full_h: u32) {
        self.apply_point_only(rgba, ox, oy, full_w, full_h);
        self.apply_grain(rgba, ox, oy);
    }

    /// 邻域之前的点效果（褪色/暗角/光斑/漏光/局部光照），不含颗粒。
    pub fn apply_point_only(
        &self,
        rgba: &mut [f32; 4],
        ox: u32,
        oy: u32,
        full_w: u32,
        full_h: u32,
    ) {
        if rgba[3] <= 0.0 || self.is_empty() {
            return;
        }
        let nx = ox as f32 / full_w.max(1) as f32;
        let ny = oy as f32 / full_h.max(1) as f32;
        if let Some(u) = self.fade {
            // 抬起暗部、柔和压低反差，保留亮部。
            for channel in rgba.iter_mut().take(3) {
                let lifted = *channel + (1.0 - *channel) * 0.12 * u;
                *channel += (lifted - *channel) * u;
            }
        }
        if let Some((u, inner, outer)) = self.vignette {
            let dx = nx - 0.5;
            let dy = ny - 0.5;
            let dist = (dx * dx + dy * dy).sqrt() / 0.70710678;
            let t = smoothstep(((dist - inner) / (outer - inner).max(0.01)).clamp(0.0, 1.0));
            let gain = 1.0 - t * 0.7 * u;
            for channel in rgba.iter_mut().take(3) {
                *channel *= gain;
            }
        }
        if let Some((u, color, shape)) = self.spot {
            let falloff = shape_falloff(shape, nx, ny);
            let k = falloff * u;
            for channel in 0..3 {
                rgba[channel] += color[channel] * k;
            }
        }
        if let Some((u, color, shape)) = self.leak {
            let falloff = shape_falloff(shape, nx, ny);
            let k = falloff * u;
            for channel in 0..3 {
                rgba[channel] += color[channel] * k;
            }
        }
        if let Some((u, ev, shape)) = self.local_light {
            let falloff = shape_falloff(shape, nx, ny);
            let gain = 2.0f32.powf(ev * falloff * u);
            for channel in rgba.iter_mut().take(3) {
                *channel *= gain;
            }
        }
    }

    /// 邻域之后施加的颗粒；只依赖全局 O 坐标与派生种子，构图/倍率/分带不改变图样。
    pub fn apply_grain(&self, rgba: &mut [f32; 4], ox: u32, oy: u32) {
        if rgba[3] <= 0.0 {
            return;
        }
        if let Some((u, coarseness, seed)) = self.grain {
            let step = coarseness as u32;
            let gx = ox / step.max(1);
            let gy = oy / step.max(1);
            let noise = hash_noise(seed, gx, gy);
            let amount = (noise - 0.5) * 0.12 * u;
            for channel in rgba.iter_mut().take(3) {
                *channel += amount;
            }
        }
    }

    /// 共享构图后邻域需要的累积读行半径（柔焦半径 + 辉光半径）。
    #[must_use]
    pub const fn neighborhood_halo(&self) -> u32 {
        let soft = match self.soft_focus {
            Some((u, r)) if u > 0.0 => r as u32,
            _ => 0,
        };
        let glow = match self.glow {
            Some((u, _, r)) if u > 0.0 => r as u32,
            _ => 0,
        };
        soft + glow
    }

    #[must_use]
    pub const fn has_neighborhood(&self) -> bool {
        self.neighborhood_halo() > 0
    }

    /// V4-15/13：把象素半径（柔焦/辉光）与颗粒块径等比缩到交互工作格。
    ///
    /// 仅用于预告降分辨率的景深/拖影目标执行计划；点光效按归一化坐标自然重投影。
    /// `scale` 在 (0,1] 内，四舍五入并至少保留 1 像素，保证同相对幅宽。
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "半径与颗粒块径为有界小整数，缩放因子在 (0,1]"
    )]
    #[must_use]
    pub fn scaled_to_grid(&self, scale: f32) -> Self {
        if !scale.is_finite() || scale >= 1.0 || scale <= 0.0 {
            return self.clone();
        }
        let shrink =
            |value: u32| -> u32 { ((value as f32 * scale).round() as u32).clamp(1, value.max(1)) };
        let mut out = self.clone();
        if let Some((u, r)) = self.soft_focus {
            out.soft_focus = Some((u, shrink(u32::from(r)) as u8));
        }
        if let Some((u, threshold, r)) = self.glow {
            out.glow = Some((u, threshold, shrink(u32::from(r)) as u8));
        }
        if let Some((u, coarseness, seed)) = self.grain {
            out.grain = Some((u, shrink(u32::from(coarseness)) as u8, seed));
        }
        out
    }

    /// GPU 收尾通道的逐像素分量（与 `apply_pixel` 同一份字段；柔焦/辉光按 CPU 口径不含）。
    #[must_use]
    pub(crate) const fn chain_fade(&self) -> Option<f32> {
        self.fade
    }

    #[must_use]
    pub(crate) const fn chain_vignette(&self) -> Option<(f32, f32, f32)> {
        self.vignette
    }

    #[must_use]
    pub(crate) const fn chain_spot(&self) -> Option<(f32, [f32; 3], LightShape)> {
        self.spot
    }

    #[must_use]
    pub(crate) const fn chain_leak(&self) -> Option<(f32, [f32; 3], LightShape)> {
        self.leak
    }

    #[must_use]
    pub(crate) const fn chain_local_light(&self) -> Option<(f32, f32, LightShape)> {
        self.local_light
    }

    #[must_use]
    pub(crate) const fn chain_grain(&self) -> Option<(f32, u8, u64)> {
        self.grain
    }
}

/// V4-14/6 · 共享构图后邻域算子：先柔焦、再扩展辉光。
/// 输入缓冲含 halo 行（`read_y0` 为首行在完整 O 格的行号），只回写目标带；
/// 按有效 alpha 加权邻域，透明边缘不漏色，中心像素 alpha 原样保留。
#[allow(
    clippy::too_many_arguments,
    clippy::collapsible_if,
    reason = "整幅、ROI 与分带共用同一组全局坐标参数，两个邻域阶段条件顺序展开"
)]
pub fn apply_creative_neighborhood(
    frame: &mut [f32],
    width: u32,
    read_rows: u32,
    read_y0: u32,
    full_h: u32,
    effects: &EffectOps,
) {
    let w = width as usize;
    let h = read_rows as usize;
    if w == 0 || h == 0 || frame.len() < w * h * 4 {
        return;
    }
    // 两个邻域阶段都在含 halo 的扩张缓冲上完整求值，避免柔焦结果未覆盖辉光邻域造成带边接缝；
    // 目标带裁回由调用方完成。
    if let Some((strength, radius)) = effects.soft_focus {
        if strength > 0.0 && radius > 0 {
            let blurred = alpha_box_blur(frame, w, h, read_y0, full_h, radius as usize);
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    if frame[i + 3] <= 0.0 {
                        continue;
                    }
                    for c in 0..3 {
                        frame[i + c] += (blurred[i + c] - frame[i + c]) * strength;
                    }
                }
            }
        }
    }
    if let Some((strength, threshold, radius)) = effects.glow {
        if strength > 0.0 && radius > 0 {
            let t = threshold as f32 / STYLE_TICKS as f32;
            let mut source = vec![0.0f32; frame.len()];
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    let a = frame[i + 3];
                    if a <= 0.0 {
                        continue;
                    }
                    let luma = 0.2126 * frame[i] + 0.7152 * frame[i + 1] + 0.0722 * frame[i + 2];
                    let excess = (luma - t).max(0.0);
                    if excess <= 0.0 {
                        continue;
                    }
                    let scale = excess / luma.max(1e-4);
                    source[i] = frame[i] * scale;
                    source[i + 1] = frame[i + 1] * scale;
                    source[i + 2] = frame[i + 2] * scale;
                    source[i + 3] = a;
                }
            }
            let spread = alpha_box_blur(&source, w, h, read_y0, full_h, radius as usize);
            for y in 0..h {
                for x in 0..w {
                    let i = (y * w + x) * 4;
                    if frame[i + 3] <= 0.0 {
                        continue;
                    }
                    for c in 0..3 {
                        frame[i + c] += spread[i + c] * strength;
                    }
                }
            }
        }
    }
}

/// 有效 alpha 加权的可分离盒模糊（滑动窗口，O(W·H)）；alpha 通道保持原值。
#[allow(
    clippy::collapsible_if,
    clippy::manual_memcpy,
    reason = "滑动窗口的双向边界判定与逐通道回退，合并条件反而降低可读性"
)]
#[allow(
    clippy::too_many_lines,
    reason = "双向滑窗共用同一数组边界钳制口径，拆开会重复索引与除法逻辑"
)]
fn alpha_box_blur(
    src: &[f32],
    w: usize,
    h: usize,
    read_y0: u32,
    full_h: u32,
    radius: usize,
) -> Vec<f32> {
    let r = radius as isize;
    let mut tmp = vec![0.0f32; src.len()];
    let mut dst = vec![0.0f32; src.len()];
    // 水平滑窗：起点预填 [0..=r]，之后每步只移入 x+r+1、移出 x-r，
    // 边缘按有效像素钳制（不把窗口外的像素算进来，也不欠扣已滑出的像素）。
    for y in 0..h {
        let mut sum = [0.0f32; 3];
        let mut weight = 0.0f32;
        let last = (r.min(w as isize - 1)).max(0) as usize;
        for add in 0..=last {
            let i = (y * w + add) * 4;
            let a = src[i + 3];
            for c in 0..3 {
                sum[c] += src[i + c] * a;
            }
            weight += a;
        }
        for x in 0..w {
            let o = (y * w + x) * 4;
            if weight > 0.0 {
                for c in 0..3 {
                    tmp[o + c] = sum[c] / weight;
                }
            } else {
                for c in 0..3 {
                    tmp[o + c] = src[o + c];
                }
            }
            tmp[o + 3] = src[o + 3];
            let add = x as isize + r + 1;
            if add >= 0 && add < w as isize {
                let i = (y * w + add as usize) * 4;
                let a = src[i + 3];
                for c in 0..3 {
                    sum[c] += src[i + c] * a;
                }
                weight += a;
            }
            let remove = x as isize - r;
            if remove >= 0 && remove < w as isize {
                let i = (y * w + remove as usize) * 4;
                let a = src[i + 3];
                for c in 0..3 {
                    sum[c] -= src[i + c] * a;
                }
                weight -= a;
            }
        }
    }
    // 垂直滑窗：以全局 O 行号钳制边界，带首行预填 [read_y0..=read_y0+r]。
    for x in 0..w {
        let mut sum = [0.0f32; 3];
        let mut weight = 0.0f32;
        let first_end = r.min(h as isize - 1).max(0) as usize;
        for add in 0..=first_end {
            let gy = read_y0 as isize + add as isize;
            if gy >= 0 && gy < full_h as isize {
                let i = (add * w + x) * 4;
                let a = tmp[i + 3];
                for c in 0..3 {
                    sum[c] += tmp[i + c] * a;
                }
                weight += a;
            }
        }
        for y in 0..h {
            let o = (y * w + x) * 4;
            if weight > 0.0 {
                for c in 0..3 {
                    dst[o + c] = sum[c] / weight;
                }
            } else {
                for c in 0..3 {
                    dst[o + c] = tmp[o + c];
                }
            }
            dst[o + 3] = tmp[o + 3];
            let add = y as isize + r + 1;
            if add >= 0 && add < h as isize {
                let gy = read_y0 as isize + add;
                if gy >= 0 && gy < full_h as isize {
                    let i = (add as usize * w + x) * 4;
                    let a = tmp[i + 3];
                    for c in 0..3 {
                        sum[c] += tmp[i + c] * a;
                    }
                    weight += a;
                }
            }
            let remove = y as isize - r;
            if remove >= 0 && remove < h as isize {
                let gy = read_y0 as isize + remove;
                if gy >= 0 && gy < full_h as isize {
                    let i = (remove as usize * w + x) * 4;
                    let a = tmp[i + 3];
                    for c in 0..3 {
                        sum[c] -= tmp[i + c] * a;
                    }
                    weight -= a;
                }
            }
        }
    }
    dst
}

/// 归一椭圆衰减（0…1），含羽化与转向。
fn shape_falloff(shape: LightShape, nx: f32, ny: f32) -> f32 {
    let cx = shape.center_x as f32 / STYLE_TICKS as f32;
    let cy = shape.center_y as f32 / STYLE_TICKS as f32;
    let rx = (shape.radius_x as f32 / STYLE_TICKS as f32).max(0.01);
    let ry = (shape.radius_y as f32 / STYLE_TICKS as f32).max(0.01);
    let angle = shape.rotation as f32 * core::f32::consts::PI / 180.0;
    let (cos_a, sin_a) = (angle.cos(), angle.sin());
    let dx = nx - cx;
    let dy = ny - cy;
    let x = dx * cos_a + dy * sin_a;
    let y = -dx * sin_a + dy * cos_a;
    let dist = ((x / rx) * (x / rx) + (y / ry) * (y / ry)).sqrt();
    let feather = shape.feather as f32 / STYLE_TICKS as f32;
    let inner = 1.0 - feather.max(0.01);
    1.0 - smoothstep(((dist - inner) / feather.max(0.01)).clamp(0.0, 1.0))
}

/// 确定性哈希噪声（0…1），只依赖种子与全局坐标，构图/倍率/分带不改变图样。
fn hash_noise(seed: u64, x: u32, y: u32) -> f32 {
    let mut h = seed ^ (u64::from(x) << 32) ^ u64::from(y);
    h ^= h >> 33;
    h = h.wrapping_mul(0xff51afd7ed558ccd);
    h ^= h >> 33;
    h = h.wrapping_mul(0xc4ceb9fe1a85ec53);
    h ^= h >> 33;
    (h & 0x00ff_ffff) as f32 / 0x0100_0000 as f32
}

// ── 参考匹配分析（本机，整幅分区采样 → 三项建议） ──────────────────────────

/// 分析用的单个像素统计样本：工作亮度、色相方向权重、饱和度、权重。
#[derive(Debug, Clone, Copy)]
struct MatchSample {
    luma: f32,
    /// 有彩像素的单位色相方向（cos/sin），灰阶为 (0,0) 不投票。
    hue_cos: f32,
    hue_sin: f32,
    chroma: f32,
    saturation: f32,
    weight: f32,
}

/// 分析配置固定：与窗口无关的分区数，采样规则按版本固定。
const ANALYSIS_GRID: u32 = 16;

/// 分析单个工作图（线性 RGBA，非预乘）。两侧分别调用，取完整已定向图。
/// 固定网格均匀采样，按 alpha × 工作亮度衰减加权；空白/全透明/超白样本剔除。
fn collect_match_samples(frame: &[f32], width: u32, height: u32) -> Vec<MatchSample> {
    let mut samples = Vec::new();
    if width == 0 || height == 0 {
        return samples;
    }
    let grid = ANALYSIS_GRID;
    for gy in 0..grid {
        for gx in 0..grid {
            // 每格取中心像素，规则与窗口/视口无关。
            let x = ((gx as f32 + 0.5) * width as f32 / grid as f32) as u32;
            let y = ((gy as f32 + 0.5) * height as f32 / grid as f32) as u32;
            let index = (y as usize * width as usize + x as usize) * 4;
            if index + 3 >= frame.len() {
                continue;
            }
            let alpha = frame[index + 3];
            if alpha <= 0.0 || !alpha.is_finite() {
                continue;
            }
            let rgb = [frame[index], frame[index + 1], frame[index + 2]];
            let decay = working_luma_weight(&rgb);
            if decay <= 0.0 {
                continue; // 工作白以上/非有限不参与统计
            }
            let proxy = proxy_of(&rgb);
            let (hue, saturation, _) = hsl_of(&proxy);
            let max = proxy[0].max(proxy[1]).max(proxy[2]);
            let min = proxy[0].min(proxy[1]).min(proxy[2]);
            let chroma = max - min;
            let (hue_cos, hue_sin) = if chroma <= CHROMA_EPSILON {
                (0.0, 0.0) // 灰阶不投色相
            } else {
                let rad = hue * core::f32::consts::PI / 180.0;
                (rad.cos(), rad.sin())
            };
            samples.push(MatchSample {
                luma: crate::hdr::luma(&rgb),
                hue_cos,
                hue_sin,
                chroma,
                saturation,
                weight: alpha * decay,
            });
        }
    }
    samples
}

/// 权重分位点：把样本按 luma 排序，取累计权重达到分位处的 luma。
fn weighted_percentile(samples: &[MatchSample], quantile: f32) -> Option<f32> {
    let mut sorted: Vec<&MatchSample> = samples.iter().collect();
    sorted.sort_by(|a, b| {
        a.luma
            .partial_cmp(&b.luma)
            .unwrap_or(core::cmp::Ordering::Equal)
    });
    let total: f32 = sorted.iter().map(|s| s.weight).sum();
    if total <= 0.0 {
        return None;
    }
    let target = total * quantile.clamp(0.0, 1.0);
    let mut acc = 0.0;
    let mut result = None;
    for sample in &sorted {
        acc += sample.weight;
        if acc >= target {
            result = Some(sample.luma);
            break;
        }
    }
    result.or_else(|| sorted.last().map(|s| s.luma))
}

/// 按明度区间统计有彩像素的色相方向与中位饱和度。区间：阴影 <0.34，中间 0.34…0.66，高光 ≥0.66。
fn zone_stats(samples: &[MatchSample]) -> [ZoneStat; 3] {
    let mut zones = [ZoneStat::default(); 3];
    for sample in samples {
        let zone = if sample.luma < 0.34 {
            0
        } else if sample.luma < 0.66 {
            1
        } else {
            2
        };
        zones[zone].weight_sum += sample.weight;
        zones[zone].hue_cos += sample.hue_cos * sample.weight;
        zones[zone].hue_sin += sample.hue_sin * sample.weight;
        zones[zone].count += sample.weight;
    }
    zones
}

#[derive(Debug, Clone, Copy, Default)]
struct ZoneStat {
    weight_sum: f32,
    hue_cos: f32,
    hue_sin: f32,
    count: f32,
}

impl ZoneStat {
    fn mean_hue(&self) -> Option<f32> {
        if self.count <= f32::EPSILON || self.hue_cos.hypot(self.hue_sin) < 1e-4 {
            return None; // 方向分散或灰阶，不投票
        }
        let degrees = self.hue_sin.atan2(self.hue_cos) * 180.0 / core::f32::consts::PI;
        Some(degrees.rem_euclid(360.0))
    }
}

/// 三项建议的可用性状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SuggestionAvailability {
    Available,
    /// 目标或参考缺少层次，无法构成有效曲线。
    NoTonalRange,
    /// 缺少有彩样本或方向分散。
    NoHueDirection,
    /// 目标几乎无彩色，不从噪声放大。
    NoSaturation,
}

/// 匹配分析输出：三项建议与各自可用性。只有 available 的项可勾选采用。
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatchAnalysis {
    pub luminance: Option<LuminanceMap>,
    pub luminance_available: SuggestionAvailability,
    pub hue: Option<HueMap>,
    pub hue_available: SuggestionAvailability,
    pub saturation: Option<SaturationMap>,
    pub saturation_available: SuggestionAvailability,
}

/// 从目标（正在编辑）与参考两张工作图分析三项建议。只在用户发起「匹配」时调用。
/// 输入应是匹配前的整幅取景（调用方按设计 §2 执行到参考匹配步之前取得）。
///
/// # Errors
///
/// 输入尺寸为零或样本不足时返回空建议但其可用性标明原因（不报错）；仅当无法构造
/// 任何合法项时整体返回 `None` 的三项。
#[must_use]
#[allow(
    clippy::too_many_lines,
    reason = "三项建议按固定顺序逐项提取，拆开反丢可用性优先级"
)]
pub fn analyze_reference_match(
    target: &[f32],
    target_size: (u32, u32),
    reference: &[f32],
    reference_size: (u32, u32),
) -> MatchAnalysis {
    let target_samples = collect_match_samples(target, target_size.0, target_size.1);
    let reference_samples = collect_match_samples(reference, reference_size.0, reference_size.1);
    let spec = |available: bool| MatchComponentSpec {
        component: StyleComponent {
            enabled: available,
            strength_percent: STYLE_STRENGTH_MAX,
        },
        range: StyleRange::whole_image(),
        protection: STYLE_TICKS,
    };

    // 明暗：低/中/高三分位点配对，固定黑白两端。
    let luminance = if target_samples.len() < 8 || reference_samples.len() < 8 {
        (None, SuggestionAvailability::NoTonalRange)
    } else {
        let pairs = [0.10f32, 0.50, 0.90].map(|q| {
            let t = weighted_percentile(&target_samples, q).unwrap_or(0.0);
            let r = weighted_percentile(&reference_samples, q).unwrap_or(0.0);
            LuminancePair {
                input: (t * STYLE_TICKS as f32)
                    .round()
                    .clamp(0.0, STYLE_TICKS as f32) as u16,
                output: (r * STYLE_TICKS as f32)
                    .round()
                    .clamp(0.0, STYLE_TICKS as f32) as u16,
            }
        });
        let monotone = pairs[0].input < pairs[1].input
            && pairs[1].input < pairs[2].input
            && pairs[0].output <= pairs[1].output
            && pairs[1].output <= pairs[2].output;
        if monotone {
            (
                Some(LuminanceMap {
                    spec: spec(true),
                    points: pairs,
                }),
                SuggestionAvailability::Available,
            )
        } else {
            (None, SuggestionAvailability::NoTonalRange)
        }
    };

    // 色调：按分区色相方向的最短圆周差，区域权重按有彩样本占比限幅。
    let target_zones = zone_stats(&target_samples);
    let reference_zones = zone_stats(&reference_samples);
    let mut hue_regions = [HueRegion {
        center: 0,
        weight: 0,
    }; 3];
    let mut hue_directions = 0;
    for z in 0..3 {
        if let (Some(t_hue), Some(r_hue)) =
            (target_zones[z].mean_hue(), reference_zones[z].mean_hue())
        {
            let delta = hue_delta(t_hue, r_hue).abs();
            // 目标色相方向 = 自身色相 + 朝参考的转角；用参考色相作为方向中心。
            let share =
                (reference_zones[z].count / reference_samples.len().max(1) as f32).clamp(0.0, 1.0);
            let weight = ((share * 1000.0).round() as u16).min(STYLE_TICKS);
            if weight > 0 && delta > 0.5 {
                hue_regions[z] = HueRegion {
                    center: r_hue.round() as u16 % 360,
                    weight,
                };
                hue_directions += 1;
            }
        }
    }
    let (hue, hue_available) = if hue_directions > 0 {
        (
            Some(HueMap {
                spec: spec(true),
                shadow: hue_regions[0],
                mid: hue_regions[1],
                high: hue_regions[2],
            }),
            SuggestionAvailability::Available,
        )
    } else {
        (None, SuggestionAvailability::NoHueDirection)
    };

    // 饱和度：有代表性的中位数（用分区均值按权重聚合），有界增益 1000=不变。
    let target_sat = weighted_mean_saturation(&target_samples);
    let reference_sat = weighted_mean_saturation(&reference_samples);
    let (saturation, saturation_available) = match (target_sat, reference_sat) {
        (Some(t), Some(r)) if t > 0.01 => {
            let gain = ((r / t) * STYLE_TICKS as f32)
                .round()
                .clamp(0.0, 2.0 * STYLE_TICKS as f32) as u16;
            (
                Some(SaturationMap {
                    spec: spec(true),
                    gain,
                }),
                SuggestionAvailability::Available,
            )
        }
        (Some(_), Some(r)) if r < 0.01 => (
            // 参考为灰度：明确建议降低饱和度。
            Some(SaturationMap {
                spec: spec(true),
                gain: 0,
            }),
            SuggestionAvailability::Available,
        ),
        _ => (None, SuggestionAvailability::NoSaturation),
    };

    MatchAnalysis {
        luminance: luminance.0,
        luminance_available: luminance.1,
        hue,
        hue_available,
        saturation,
        saturation_available,
    }
}

fn weighted_mean_saturation(samples: &[MatchSample]) -> Option<f32> {
    let (mut acc, mut weight) = (0.0, 0.0);
    for sample in samples {
        if sample.chroma > CHROMA_EPSILON {
            acc += sample.saturation * sample.weight;
            weight += sample.weight;
        }
    }
    (weight > f32::EPSILON).then_some(acc / weight)
}

// ── 取色（按已绘制帧的浮点取样） ───────────────────────────────────────────

/// 取色结果。色样为 sRGB 码值 0…255，标明空间；HDR 已按固定 SDR 映射取样。
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColorSample {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// "sRGB" 或 "sRGB(HDR→SDR)"：超出 sRGB 的色样提示已转换。
    pub space: &'static str,
    /// 是否因超范围被转换到 sRGB 内。
    pub converted: bool,
}

/// 从一帧送显前的线性 RGBA32F 取一个 sRGB 色样。
///
/// `frame` 为该侧最后实际绘制的帧（宽高 `size`），`x/y` 为画面像素坐标。
/// `scale` 为该帧的取样尺度（适窗缩图 >1 表示一帧像素覆盖多枚源像素）；取样按
/// 该帧内容本身，取 `radius` 邻域均值以对应缩图高反差边的混合。`alpha` 为 0 或
/// 越界返回 `None`（不取画布底色/标记色）。
///
/// 工作白以上的线性值先按固定 SDR 软肩映射再编码，色样标 `"sRGB(HDR→SDR)"`；
/// 普通范围直接 sRGB 编码。非有限值按无效样本剔除。
#[must_use]
pub fn sample_color(
    frame: &[f32],
    size: (u32, u32),
    x: u32,
    y: u32,
    radius: u32,
) -> Option<ColorSample> {
    let (w, h) = size;
    if w == 0 || h == 0 || x >= w || y >= h {
        return None;
    }
    // 先判定点击点本身属于有效照片像素；透明点/留白不混合邻域，不给画布底色。
    let center = (y as usize * w as usize + x as usize) * 4;
    if center + 3 >= frame.len() || frame[center + 3] <= 0.0 || !frame[center + 3].is_finite() {
        return None;
    }
    let mut sum = [0.0f32; 3];
    let mut count = 0u32;
    let r = radius.max(1);
    for dy in -(r as i32)..=(r as i32) {
        for dx in -(r as i32)..=(r as i32) {
            let px = x as i32 + dx;
            let py = y as i32 + dy;
            if px < 0 || py < 0 || px >= w as i32 || py >= h as i32 {
                continue;
            }
            let index = (py as usize * w as usize + px as usize) * 4;
            if index + 3 >= frame.len() {
                continue;
            }
            let alpha = frame[index + 3];
            if alpha <= 0.0 || !alpha.is_finite() {
                continue;
            }
            let mut rgb = [frame[index], frame[index + 1], frame[index + 2]];
            if !rgb.iter().all(|v| v.is_finite()) {
                continue;
            }
            for channel in &mut rgb {
                *channel = *channel * alpha + 1.0 * (1.0 - alpha); // 预乘回白底，按覆盖混合
            }
            for channel in 0..3 {
                sum[channel] += rgb[channel];
            }
            count += 1;
        }
    }
    if count == 0 {
        return None;
    }
    let linear = [
        sum[0] / count as f32,
        sum[1] / count as f32,
        sum[2] / count as f32,
    ];
    let y_luma = crate::hdr::luma(&linear);
    let converted = y_luma > 1.0;
    let encode = |value: f32| {
        let mapped = if converted {
            // 固定 SDR 软肩（与出片同口径）：工作白以上平滑压入显示范围。
            crate::hdr::sdr_shoulder(value)
        } else {
            value
        };
        (srgb_encode(mapped).clamp(0.0, 1.0) * 255.0).round() as u8
    };
    Some(ColorSample {
        r: encode(linear[0]),
        g: encode(linear[1]),
        b: encode(linear[2]),
        space: if converted { "sRGB(HDR→SDR)" } else { "sRGB" },
        converted,
    })
}

// ── 跨片复用补丁（预设/粘贴/批量同步） ─────────────────────────────────────

/// 可复用的创意风格子集。按稳定选择键捕获；不可跨片通用的项（绑定蒙版/皮肤、
/// 带位置的光斑/漏光/局部光照）不进补丁，目标对应项原样保留（设计 §6）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreativeStylePatch {
    /// V4-14/7：新语义补丁携带段版本（2）；旧补丁为 `None`，合并不改变目标语义。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient: Option<GradientMap>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duotone: Option<Duotone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selective: Option<SelectiveColor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split_tone: Option<SplitTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film_tone: Option<SplitTone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_match: Option<ReferenceMatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fade: Option<FadeEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vignette: Option<VignetteEffect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soft_focus: Option<SoftFocus>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glow_ext: Option<GlowExtension>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grain_size: Option<GrainSize>,
}

impl CreativeStylePatch {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.gradient.is_none()
            && self.duotone.is_none()
            && self.selective.is_none()
            && self.split_tone.is_none()
            && self.film_tone.is_none()
            && self.reference_match.is_none()
            && self.fade.is_none()
            && self.vignette.is_none()
            && self.soft_focus.is_none()
            && self.glow_ext.is_none()
            && self.grain_size.is_none()
    }

    /// 从源段按选中键捕获可复用项。范围绑定与位置的项跳过（不进补丁）。
    /// 全图调色的范围被强制清空（跨片不带照片专属蒙版）；匹配只复用已确认映射，
    /// 不重新分析。居中暗角才可复用，带形状的暗角不在补丁内（这里只保留无位置者）。
    #[must_use]
    pub fn capture(segment: Option<&CreativeStyleSegment>, keys: &[String]) -> Option<Self> {
        let segment = segment?;
        let color = segment.color.as_ref();
        let effects = segment.effects.as_ref();
        let picked = |key: &str| keys.iter().any(|candidate| candidate == key);
        let whole = |range: &StyleRange| range.is_whole();

        let mut patch = Self {
            version: None,
            gradient: None,
            duotone: None,
            selective: None,
            split_tone: None,
            film_tone: None,
            reference_match: None,
            fade: None,
            vignette: None,
            soft_focus: None,
            glow_ext: None,
            grain_size: None,
        };
        if let Some(gradient) = color.and_then(|c| c.gradient.as_ref())
            && picked(COLOR_GRADIENT_KEY)
            && whole(&gradient.range)
        {
            let mut g = gradient.clone();
            g.range = StyleRange::whole_image();
            patch.gradient = Some(g);
        }
        if let Some(duotone) = color.and_then(|c| c.duotone.as_ref())
            && picked(COLOR_DUOTONE_KEY)
            && whole(&duotone.range)
        {
            let mut d = duotone.clone();
            d.range = StyleRange::whole_image();
            patch.duotone = Some(d);
        }
        if let Some(selective) = color.and_then(|c| c.selective.as_ref())
            && picked(COLOR_SELECTIVE_KEY)
            && whole(&selective.range)
        {
            let mut s = selective.clone();
            s.range = StyleRange::whole_image();
            patch.selective = Some(s);
        }
        if let Some(split) = color.and_then(|c| c.split_tone.as_ref())
            && picked(COLOR_SPLIT_TONE_KEY)
            && whole(&split.range)
        {
            let mut s = split.clone();
            s.range = StyleRange::whole_image();
            patch.split_tone = Some(s);
        }
        if let Some(tone) = color.and_then(|c| c.film_tone.as_ref())
            && picked(COLOR_FILM_TONE_KEY)
            && whole(&tone.range)
        {
            let mut t = tone.clone();
            t.range = StyleRange::whole_image();
            patch.film_tone = Some(t);
        }
        if let Some(matching) = color.and_then(|c| c.reference_match.as_ref())
            && picked(COLOR_MATCH_KEY)
        {
            patch.reference_match = Some(matching.clone());
        }
        if let Some(fade) = effects.and_then(|e| e.fade.as_ref())
            && picked("style.fx.fade")
            && whole(&fade.range)
        {
            let mut f = fade.clone();
            f.range = StyleRange::whole_image();
            patch.fade = Some(f);
        }
        // 暗角无位置，整图可复用；带位置的光斑/漏光/局部光照跳过。
        if let Some(vignette) = effects.and_then(|e| e.vignette.as_ref())
            && picked("style.fx.vignette")
        {
            patch.vignette = Some(*vignette);
        }
        if let Some(soft) = effects.and_then(|e| e.soft_focus.as_ref())
            && picked("style.fx.softFocus")
        {
            patch.soft_focus = Some(*soft);
        }
        if let Some(glow) = effects.and_then(|e| e.glow_ext.as_ref())
            && picked("style.fx.glow")
        {
            patch.glow_ext = Some(*glow);
        }
        if let Some(grain) = effects.and_then(|e| e.grain_size.as_ref())
            && picked("style.fx.grain")
        {
            patch.grain_size = Some(*grain);
        }
        if !patch.is_empty() && segment.version >= CREATIVE_STYLE_V2_SEGMENT_VERSION {
            patch.version = Some(CREATIVE_STYLE_V2_SEGMENT_VERSION);
        }
        (!patch.is_empty()).then_some(patch)
    }

    /// 合并到目标段：只覆盖补丁携带的分项，其余（含不可复用的位置项与蒙版绑定）
    /// 原样保留。目标顺序沿用自身顺序；新语义补丁升级旧目标，旧补丁保留目标语义。
    #[must_use]
    pub fn merge(self, target: Option<CreativeStyleSegment>) -> Option<CreativeStyleSegment> {
        if self.is_empty() {
            return target;
        }
        let mut out = target.unwrap_or_default();
        if let Some(v) = self.version {
            out.version = out.version.max(v);
        }
        let color = out.color.get_or_insert_with(ColorGrade::default);
        if let Some(gradient) = self.gradient {
            color.gradient = Some(gradient);
        }
        if let Some(duotone) = self.duotone {
            color.duotone = Some(duotone);
        }
        if let Some(selective) = self.selective {
            color.selective = Some(selective);
        }
        if let Some(split_tone) = self.split_tone {
            color.split_tone = Some(split_tone);
        }
        if let Some(film_tone) = self.film_tone {
            color.film_tone = Some(film_tone);
        }
        if let Some(reference_match) = self.reference_match {
            color.reference_match = Some(reference_match);
        }
        let effects = out.effects.get_or_insert_with(EffectStack::default);
        if let Some(fade) = self.fade {
            effects.fade = Some(fade);
        }
        if let Some(vignette) = self.vignette {
            effects.vignette = Some(vignette);
        }
        if let Some(soft_focus) = self.soft_focus {
            effects.soft_focus = Some(soft_focus);
        }
        if let Some(glow_ext) = self.glow_ext {
            effects.glow_ext = Some(glow_ext);
        }
        if let Some(grain_size) = self.grain_size {
            effects.grain_size = Some(grain_size);
        }
        out.normalized()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp, clippy::uninlined_format_args)]

    use super::*;

    fn segment() -> CreativeStyleSegment {
        CreativeStyleSegment::default()
    }

    #[test]
    fn default_is_neutral_and_normalizes_to_none() {
        let seg = segment();
        assert!(seg.validate().is_ok());
        assert!(!seg.is_effective());
        assert!(seg.clone().normalized().is_none());
    }

    #[test]
    fn order_must_be_a_full_permutation() {
        let mut seg = segment();
        seg.color_order.pop();
        assert_eq!(seg.validate(), Err(CreativeStyleError::InvalidOrder));
        let mut seg2 = segment();
        seg2.color_order[0] = seg2.color_order[1].clone();
        assert_eq!(seg2.validate(), Err(CreativeStyleError::InvalidOrder));
    }

    #[test]
    fn unknown_version_rejected() {
        let mut seg = segment();
        seg.version = 99;
        assert_eq!(
            seg.validate(),
            Err(CreativeStyleError::UnsupportedVersion(99))
        );
    }

    #[test]
    fn stops_must_be_strictly_increasing_with_endpoints() {
        let mut seg = segment();
        seg.color = Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 50,
                },
                range: StyleRange::whole_image(),
                stops: vec![
                    StyleStop {
                        position: 0,
                        color: [0, 0, 0],
                    },
                    StyleStop {
                        position: 500,
                        color: [128, 64, 32],
                    },
                    StyleStop {
                        position: STYLE_TICKS,
                        color: [255, 255, 255],
                    },
                ],
            }),
            ..ColorGrade::default()
        });
        assert!(seg.validate().is_ok());
        assert!(seg.is_effective());
        seg.color.as_mut().unwrap().gradient.as_mut().unwrap().stops[1].position = 0;
        assert_eq!(seg.validate(), Err(CreativeStyleError::InvalidStops));
    }

    #[test]
    fn disabled_component_does_not_change_imaging_identity() {
        let base = segment();
        let mut changed = base.clone();
        changed.color = Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent::suggested(50),
                range: StyleRange::whole_image(),
                stops: vec![
                    StyleStop {
                        position: 0,
                        color: [0, 0, 0],
                    },
                    StyleStop {
                        position: STYLE_TICKS,
                        color: [255, 255, 255],
                    },
                ],
            }),
            ..ColorGrade::default()
        });
        assert_eq!(base.imaging_identity(), changed.imaging_identity());
        assert_ne!(digest(&base.canonical()), digest(&changed.canonical()));
    }

    #[test]
    fn working_luma_weight_decays_near_white() {
        assert_eq!(working_luma_weight(&[0.1, 0.1, 0.1]), 1.0);
        assert_eq!(working_luma_weight(&[2.0, 2.0, 2.0]), 0.0);
        let mid = working_luma_weight(&[0.95, 0.95, 0.95]);
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
    }

    #[test]
    fn gradient_map_changes_pixels_by_strength() {
        let mut seg = segment();
        seg.color = Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 100,
                },
                range: StyleRange::whole_image(),
                stops: vec![
                    StyleStop {
                        position: 0,
                        color: [0, 0, 0],
                    },
                    StyleStop {
                        position: STYLE_TICKS,
                        color: [255, 40, 10],
                    },
                ],
            }),
            ..ColorGrade::default()
        });
        let ops = ColorOps::from_segment(&seg, 0.0).unwrap();
        let mut mid = [0.2f32, 0.2, 0.2];
        let before = mid;
        ops.apply(&mut mid);
        assert_ne!(mid, before, "非中性渐变必须改变像素");
        assert!(mid[0] > mid[2], "渐变应把中间灰推向暖色: {:?}", mid);
        // 关闭强度时直通
        seg.color
            .as_mut()
            .unwrap()
            .gradient
            .as_mut()
            .unwrap()
            .component
            .enabled = false;
        let ops_off = ColorOps::from_segment(&seg, 0.0);
        assert!(ops_off.is_none());
    }

    #[test]
    fn zero_strength_match_is_passthrough() {
        let mut seg = segment();
        let spec = MatchComponentSpec {
            component: StyleComponent {
                enabled: true,
                strength_percent: 0,
            },
            range: StyleRange::whole_image(),
            protection: STYLE_TICKS,
        };
        seg.color = Some(ColorGrade {
            reference_match: Some(ReferenceMatch {
                interpretation: 1,
                luminance: Some(LuminanceMap {
                    spec,
                    points: [
                        LuminancePair {
                            input: 100,
                            output: 300,
                        },
                        LuminancePair {
                            input: 500,
                            output: 500,
                        },
                        LuminancePair {
                            input: 900,
                            output: 700,
                        },
                    ],
                }),
                hue: None,
                saturation: None,
                protect_neutral: false,
                protect_skin_range_id: String::new(),
            }),
            ..ColorGrade::default()
        });
        // 零强度项不进算子
        assert!(ColorOps::from_segment(&seg, 0.0).is_none());
    }

    #[test]
    fn match_luminance_moves_midtones_and_preserves_above_white() {
        let mut seg = segment();
        let spec = MatchComponentSpec {
            component: StyleComponent {
                enabled: true,
                strength_percent: 100,
            },
            range: StyleRange::whole_image(),
            protection: STYLE_TICKS,
        };
        seg.color = Some(ColorGrade {
            reference_match: Some(ReferenceMatch {
                interpretation: 1,
                luminance: Some(LuminanceMap {
                    spec,
                    points: [
                        LuminancePair {
                            input: 100,
                            output: 100,
                        },
                        LuminancePair {
                            input: 500,
                            output: 650,
                        },
                        LuminancePair {
                            input: 900,
                            output: 900,
                        },
                    ],
                }),
                hue: None,
                saturation: None,
                protect_neutral: false,
                protect_skin_range_id: String::new(),
            }),
            ..ColorGrade::default()
        });
        let ops = ColorOps::from_segment(&seg, 0.0).unwrap();
        let mut mid = [0.18, 0.18, 0.18];
        ops.apply(&mut mid);
        assert!(mid[0] > 0.18, "中间调应提亮: {:?}", mid);
        // 工作白以上不受匹配影响
        let mut over = [2.0, 2.0, 2.0];
        let before = over;
        ops.apply(&mut over);
        assert_eq!(over, before, "工作白以上不参与匹配");
    }

    #[test]
    fn grain_is_stable_by_global_coordinate() {
        let seed = 0x1234_5678_abcd_ef01;
        let ops = EffectOps {
            fade: None,
            vignette: None,
            spot: None,
            leak: None,
            local_light: None,
            soft_focus: None,
            glow: None,
            grain: Some((1.0, 1, seed)),
        };
        let mut a = [0.5, 0.5, 0.5, 1.0];
        let mut b = [0.5, 0.5, 0.5, 1.0];
        ops.apply_pixel(&mut a, 10, 20, 100, 100);
        ops.apply_pixel(&mut b, 10, 20, 100, 100);
        assert_eq!(a, b, "同坐标颗粒必须稳定");
        assert_ne!(a, [0.5, 0.5, 0.5, 1.0], "颗粒应改变像素");
        // 透明像素不发光
        let mut clear = [0.5, 0.5, 0.5, 0.0];
        let before = clear;
        ops.apply_pixel(&mut clear, 10, 20, 100, 100);
        assert_eq!(clear, before);
    }

    #[test]
    fn effect_stack_none_when_all_off() {
        let ops = EffectOps::from_stack(None, None, None, 0, false);
        assert!(ops.is_none());
    }

    #[test]
    fn luminance_map_requires_monotone_points() {
        let mut seg = segment();
        let spec = MatchComponentSpec {
            component: StyleComponent {
                enabled: true,
                strength_percent: 100,
            },
            range: StyleRange::whole_image(),
            protection: STYLE_TICKS,
        };
        let make = |points: [LuminancePair; 3]| ColorGrade {
            reference_match: Some(ReferenceMatch {
                interpretation: 1,
                luminance: Some(LuminanceMap {
                    spec: spec.clone(),
                    points,
                }),
                hue: None,
                saturation: None,
                protect_neutral: false,
                protect_skin_range_id: String::new(),
            }),
            ..ColorGrade::default()
        };
        seg.color = Some(make([
            LuminancePair {
                input: 100,
                output: 100,
            },
            LuminancePair {
                input: 500,
                output: 550,
            },
            LuminancePair {
                input: 900,
                output: 900,
            },
        ]));
        assert!(seg.validate().is_ok());
        seg.color = Some(make([
            LuminancePair {
                input: 100,
                output: 900,
            },
            LuminancePair {
                input: 500,
                output: 550,
            },
            LuminancePair {
                input: 900,
                output: 100,
            },
        ]));
        assert_eq!(seg.validate(), Err(CreativeStyleError::InvalidZones));
    }

    fn solid_frame(w: u32, h: u32, rgb: [f32; 3], alpha: f32) -> Vec<f32> {
        let mut data = vec![0.0f32; w as usize * h as usize * 4];
        for index in 0..w as usize * h as usize {
            data[index * 4] = rgb[0];
            data[index * 4 + 1] = rgb[1];
            data[index * 4 + 2] = rgb[2];
            data[index * 4 + 3] = alpha;
        }
        data
    }

    #[test]
    fn analysis_gray_and_transparent_have_no_hue_or_saturation() {
        // 全灰阶：明暗有层次但无色相方向；饱和度不可用。
        let mut target = solid_frame(32, 32, [0.1, 0.1, 0.1], 1.0);
        let mut reference = solid_frame(32, 32, [0.4, 0.4, 0.4], 1.0);
        // 给两图加一条明暗梯度，保证有层次。
        for y in 0..32 {
            for x in 0..32 {
                let i = (y * 32 + x) * 4;
                let tv = 0.1 + 0.5 * x as f32 / 32.0;
                let rv = 0.2 + 0.5 * x as f32 / 32.0;
                for c in 0..3 {
                    target[i + c] = tv;
                    reference[i + c] = rv;
                }
            }
        }
        let result = analyze_reference_match(&target, (32, 32), &reference, (32, 32));
        assert_eq!(result.hue_available, SuggestionAvailability::NoHueDirection);
        assert_eq!(
            result.saturation_available,
            SuggestionAvailability::NoSaturation
        );
        assert!(result.hue.is_none());

        // 全透明参考：无有效样本。
        let clear = solid_frame(32, 32, [0.5, 0.5, 0.5], 0.0);
        let empty = analyze_reference_match(&target, (32, 32), &clear, (32, 32));
        assert_eq!(
            empty.luminance_available,
            SuggestionAvailability::NoTonalRange
        );
    }

    #[test]
    fn analysis_extracts_luminance_and_saturation_from_color_cards() {
        // 目标偏暗低饱和，参考偏亮高饱和：三项应有可用建议。
        let size: u32 = 64;
        let mut target = Vec::new();
        let mut reference = Vec::new();
        for y in 0..size {
            for x in 0..size {
                let band = ((x / 16) % 4) as usize;
                let hues: [[f32; 3]; 4] = [
                    [0.30, 0.10, 0.10],
                    [0.10, 0.30, 0.12],
                    [0.10, 0.12, 0.30],
                    [0.28, 0.24, 0.08],
                ];
                let mut t = hues[band];
                let mut r = [t[0] * 1.8, t[1] * 1.8, t[2] * 1.8];
                let lift = 0.1 * y as f32 / size as f32;
                for c in &mut t {
                    *c += lift;
                }
                for c in &mut r {
                    *c += lift + 0.05;
                }
                target.extend_from_slice(&[t[0], t[1], t[2], 1.0]);
                reference.extend_from_slice(&[r[0], r[1], r[2], 1.0]);
            }
        }
        let result = analyze_reference_match(&target, (size, size), &reference, (size, size));
        assert_eq!(
            result.luminance_available,
            SuggestionAvailability::Available
        );
        assert!(result.luminance.is_some());
        assert_eq!(
            result.saturation_available,
            SuggestionAvailability::Available
        );
        let sat = result.saturation.unwrap();
        assert!(
            sat.gain > STYLE_TICKS,
            "参考更鲜艳应给出增益 >1000: {}",
            sat.gain
        );
    }

    #[test]
    fn analysis_is_independent_of_sampling_resolution() {
        // 同一色卡在不同分辨率下建议应一致（采样规则与窗口无关）。
        let make = |size: u32| {
            let mut data = Vec::new();
            for y in 0..size {
                for x in 0..size {
                    let u = x as f32 / size as f32;
                    let v = y as f32 / size as f32;
                    data.extend_from_slice(&[0.1 + 0.4 * u, 0.15 + 0.3 * v, 0.3, 1.0]);
                }
            }
            data
        };
        let small = make(32);
        let large = make(96);
        let a = analyze_reference_match(&small, (32, 32), &small, (32, 32));
        let b = analyze_reference_match(&large, (96, 96), &large, (96, 96));
        assert_eq!(a.luminance_available, b.luminance_available);
        assert_eq!(a.saturation_available, b.saturation_available);
        if let (Some(x), Some(y)) = (a.luminance, b.luminance) {
            for (p, q) in x.points.iter().zip(y.points.iter()) {
                assert!(
                    (p.input as i32 - q.input as i32).abs() <= 80,
                    "{:?} vs {:?}",
                    p,
                    q
                );
            }
        }
    }

    #[test]
    fn range_deps_only_from_effective_items() {
        let mut seg = CreativeStyleSegment::default();
        let active = GradientMap {
            component: StyleComponent {
                enabled: true,
                strength_percent: 50,
            },
            range: StyleRange::scoped("active-mask"),
            stops: vec![
                StyleStop {
                    position: 0,
                    color: [0, 0, 0],
                },
                StyleStop {
                    position: STYLE_TICKS,
                    color: [255, 255, 255],
                },
            ],
        };
        let disabled = Duotone {
            component: StyleComponent {
                enabled: false,
                strength_percent: 30,
            },
            range: StyleRange::scoped("disabled-mask"),
            shadow: [20, 40, 90],
            highlight: [230, 200, 150],
            balance: 500,
            transition: 600,
        };
        seg.color = Some(ColorGrade {
            gradient: Some(active),
            duotone: Some(disabled),
            ..ColorGrade::default()
        });
        let ids = seg.range_object_ids();
        assert!(ids.contains(&"active-mask"), "生效项的范围进依赖");
        assert!(!ids.contains(&"disabled-mask"), "停用项的范围不挡出片");
    }

    #[test]
    fn patch_capture_skips_bound_and_positioned_items() {
        let mut seg = CreativeStyleSegment::default();
        let spec = MatchComponentSpec {
            component: StyleComponent {
                enabled: true,
                strength_percent: 60,
            },
            range: StyleRange::whole_image(),
            protection: STYLE_TICKS,
        };
        seg.color = Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 50,
                },
                range: StyleRange::scoped("sky-mask"),
                stops: vec![
                    StyleStop {
                        position: 0,
                        color: [0, 0, 0],
                    },
                    StyleStop {
                        position: STYLE_TICKS,
                        color: [255, 255, 255],
                    },
                ],
            }),
            duotone: Some(Duotone {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 50,
                },
                range: StyleRange::whole_image(),
                shadow: [10, 20, 30],
                highlight: [200, 200, 200],
                balance: 500,
                transition: 600,
            }),
            reference_match: Some(ReferenceMatch {
                interpretation: 1,
                luminance: Some(LuminanceMap {
                    spec,
                    points: [
                        LuminancePair {
                            input: 100,
                            output: 100,
                        },
                        LuminancePair {
                            input: 500,
                            output: 500,
                        },
                        LuminancePair {
                            input: 900,
                            output: 900,
                        },
                    ],
                }),
                hue: None,
                saturation: None,
                protect_neutral: false,
                protect_skin_range_id: String::new(),
            }),
            ..ColorGrade::default()
        });
        seg.effects = Some(EffectStack {
            spot: Some(LightSpot {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 50,
                },
                color: [255, 0, 0],
                shape: LightShape::default(),
            }),
            fade: Some(FadeEffect {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 40,
                },
                range: StyleRange::whole_image(),
            }),
            ..EffectStack::default()
        });
        let keys = [
            COLOR_GRADIENT_KEY.to_string(),
            COLOR_DUOTONE_KEY.to_string(),
            COLOR_MATCH_KEY.to_string(),
            "style.fx.spot".to_string(),
            "style.fx.fade".to_string(),
        ];
        let patch = CreativeStylePatch::capture(Some(&seg), &keys).unwrap();
        assert!(patch.gradient.is_none(), "绑定蒙版的渐变不可复用");
        assert!(patch.duotone.is_some(), "全图双色调可复用");
        assert!(patch.fade.is_some(), "褪色可复用（带位置光斑不进补丁）");
        assert!(patch.reference_match.is_some());
    }

    #[test]
    fn patch_merge_preserves_target_unselected_items_and_order() {
        let source = CreativeStylePatch {
            duotone: Some(Duotone {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 70,
                },
                range: StyleRange::whole_image(),
                shadow: [10, 20, 30],
                highlight: [200, 200, 200],
                balance: 500,
                transition: 600,
            }),
            ..CreativeStylePatch {
                version: None,
                gradient: None,
                duotone: None,
                selective: None,
                split_tone: None,
                film_tone: None,
                reference_match: None,
                fade: None,
                vignette: None,
                soft_focus: None,
                glow_ext: None,
                grain_size: None,
            }
        };
        let mut target = CreativeStyleSegment::default();
        target.color_order.swap(2, 3);
        target.effects = Some(EffectStack {
            spot: Some(LightSpot {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 30,
                },
                color: [0, 0, 255],
                shape: LightShape::default(),
            }),
            ..EffectStack::default()
        });
        let expected_order = target.color_order.clone();
        let merged = source.merge(Some(target)).unwrap();
        assert_eq!(merged.color_order, expected_order, "目标调色顺序保持");
        assert_eq!(
            merged
                .color
                .unwrap()
                .duotone
                .unwrap()
                .component
                .strength_percent,
            70
        );
        assert!(merged.effects.unwrap().spot.is_some(), "目标带位置光斑保留");
    }

    #[test]
    fn color_sample_reads_drawn_frame_and_rejects_transparent() {
        let w = 8u32;
        let h = 8u32;
        let mut frame = vec![0.0f32; (w * h * 4) as usize];
        // 中间放一块纯红（线性 0.8,0.05,0.05），其余透明。
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                if (2..6).contains(&x) && (2..6).contains(&y) {
                    frame[i] = 0.8;
                    frame[i + 1] = 0.05;
                    frame[i + 2] = 0.05;
                    frame[i + 3] = 1.0;
                }
            }
        }
        let sample = sample_color(&frame, (w, h), 4, 4, 0).unwrap();
        assert!(sample.r > sample.g && sample.r > sample.b, "{sample:?}");
        assert_eq!(sample.space, "sRGB");
        assert!(!sample.converted);
        // 透明处与越界返回 None，不取画布底色
        assert!(sample_color(&frame, (w, h), 0, 0, 0).is_none());
        assert!(sample_color(&frame, (w, h), 100, 100, 0).is_none());
    }

    #[test]
    fn color_sample_maps_above_white_and_marks_converted() {
        let frame = [2.0f32, 2.0, 2.0, 1.0];
        let sample = sample_color(&frame, (1, 1), 0, 0, 0).unwrap();
        assert!(sample.converted, "超白应标记已转换");
        assert_eq!(sample.space, "sRGB(HDR→SDR)");
    }

    #[test]
    fn shortcut_uses_full_frame_matching_and_gray_participates_in_luminance() {
        // 工作白以上的超白像素不参与统计，也不改变灰阶的明暗建议。
        let size: u32 = 64;
        let mut target = solid_frame(size, size, [0.2, 0.2, 0.2], 1.0);
        let reference = solid_frame(size, size, [0.4, 0.4, 0.4], 1.0);
        let plain = analyze_reference_match(&target, (size, size), &reference, (size, size));
        // 注入一片超白灯牌（Y≥1）
        for y in 0..20 {
            for x in 0..20 {
                let i = (y * size as usize + x) * 4;
                for c in 0..3 {
                    target[i + c] = 3.0;
                }
            }
        }
        let with_clip = analyze_reference_match(&target, (size, size), &reference, (size, size));
        match (plain.luminance, with_clip.luminance) {
            (Some(a), Some(b)) => {
                for (p, q) in a.points.iter().zip(b.points.iter()) {
                    assert_eq!(p.output, q.output, "超白样本不得改变匹配建议");
                }
            }
            (None, None) => {}
            _ => panic!("可用性不一致"),
        }
    }
}
