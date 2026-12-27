//! C10 的按项补丁契约：同步与预设共用的唯一一套参数投影／应用规则（D1）。
//!
//! 三条边界：
//! 1. 只投影 [`C05_KEYS`] 的**已确认**全局参数；表外 key、局部、构图、曲线、
//!    颜色混合与画质两轴都不进入补丁。
//! 2. 「勾选且源值为默认」编码为 [`PatchValue::UseDefault`]，与「未勾选」不同：
//!    前者在目标上复位，后者保持目标原值。
//! 3. 补丁信封有独立版本，不提升 `EditDocument` 或成像引擎版本；应用后按目标
//!    源类型与有效尺寸归一化，内容身份相同的写入直接判为无变化。

use std::collections::BTreeMap;

use lumicraft_core::{C05_KEYS, DocumentError, EditDocument, ParamValue, SourceKind, spec_for_str};
use serde::{Deserialize, Serialize};

/// 补丁信封版本。v1 冻结 C05 十四项；v2 加入有类型的本地 LUT 项。
pub const PATCH_FORMAT_VERSION: u32 = 1;
/// C13 按项补丁版本：与 JSON `format_version` 标签一致。
pub const PATCH_FORMAT_VERSION_V2: u32 = 2;
/// C20 按项补丁版本：在 v2 之上加入有类型的胶片分量项。
pub const PATCH_FORMAT_VERSION_V3: u32 = 3;
/// V3-09 按项补丁版本：在 v3 之上加入有类型的光色按项分支。
pub const PATCH_FORMAT_VERSION_V4: u32 = 4;
/// V3-15：按人精修强度补丁版本；可与其它分支共存。
pub const PATCH_FORMAT_VERSION_V5: u32 = 5;
/// V3-20：创意风格按项复用补丁版本；可与其它分支共存。
pub const PATCH_FORMAT_VERSION_V6: u32 = 6;
/// V4-13：全图 LUT 有序序列补丁版本（可含启停/强度/解释；不含蒙版范围）；可与其它分支共存。
pub const PATCH_FORMAT_VERSION_V7: u32 = 7;
/// 本地 LUT 原子补丁项的保留键；不走 C05 标量白名单。
pub const LUT_PATCH_KEY: &str = "style.local_lut";

/// 单项的两种意图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchValue {
    /// 用显式值覆盖目标。值按 C05 规格校验，不按 UI 步长取整。
    Set(ParamValue),
    /// 复位到规格默认值（不是「不勾选」）。
    UseDefault,
}

/// 同步／预设的 LUT 选择：与「未选保留」严格区分。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LutPatchSelection {
    /// 未选：不写分支，保留目标原槽（包括失联的合法槽）。
    #[default]
    Unselected,
    /// 显式选择源的确认 LUT；源无 LUT 时编码为 [`LutPatch::Reset`]。
    FromSource,
    /// 显式移除目标槽。
    Reset,
}

/// V4-13：全图 LUT 序列中的一条（不含蒙版范围：跨照片只携带全图条目）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LutSequenceItem {
    pub content_sha256: String,
    pub interpretation: String,
    pub strength_percent: u8,
    #[serde(default = "default_sequence_enabled")]
    pub enabled: bool,
}

const fn default_sequence_enabled() -> bool {
    true
}

impl LutSequenceItem {
    fn reference(&self) -> lumicraft_core::LocalLutRef {
        lumicraft_core::LocalLutRef {
            content_sha256: self.content_sha256.clone(),
            interpretation: self.interpretation.clone(),
            strength_percent: self.strength_percent,
            mask_id: None,
        }
    }
}

/// V4-13：全图 LUT 序列补丁。`items` 空表示明确清空目标 LUT 组；
/// `skipped_masked` 记录源里因蒙版专属而跳过的条目数，供预检与界面说明。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LutSequencePatch {
    pub items: Vec<LutSequenceItem>,
    #[serde(default)]
    pub skipped_masked: u32,
}

/// 一个原子 LUT 补丁项：只存引用与强度，不复制表、路径或名称。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LutPatch {
    /// V4-13：全图有序序列（v7）；替换目标的整组 LUT。
    Sequence(LutSequencePatch),
    /// 设置确切引用与强度；零强度保留引用但不生效。作用范围固定为整图
    /// （跨照片同步/预设只携带全图 LUT，见审阅 R4）。
    Set(lumicraft_core::LocalLutRef),
    /// 明确移除目标槽（含其蒙版范围引用）。
    Reset,
    /// V3-11/R4：源的蒙版 LUT 跨照片不适用——跳过该项，保留目标原槽与范围。
    /// 与「未选」不同：这是显式选择 LUT 后得到的"不适用"结论，供预检展示。
    Skip,
}

/// 同步／预设的胶片选择：按稳定键逐项选中，空集合表示整项未选。
///
/// 选择「源默认值」与「未选」不同：选中键后即使源无段，也按该项初值明确写入。
#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilmPatchSelection {
    /// 选中的胶片键（来自 `FILM_SELECT_KEYS`）；未选为空。
    #[serde(default)]
    pub keys: Vec<String>,
}

/// 一个原子胶片补丁项：每项独立可选，未选不写、选中则写开关与强度。
/// 不复制种子、路径或档案身份；`None` 表示该项未选（保留目标原值）。
pub type FilmPatch = lumicraft_core::FilmPatchParts;

/// 已冻结的参数补丁。条目按 key 排序，不含路径、身份、目标或修订。
/// v2 增加独立的 `local_lut` 分支；v3 增加独立的 `film` 分支；未选时为 `None`。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdjustmentPatch {
    pub format_version: u32,
    pub entries: BTreeMap<String, PatchValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_lut: Option<LutPatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub film: Option<FilmPatch>,
    /// V3-09 v4：有类型的光色按项分支，未选子结构保留目标原值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_color: Option<lumicraft_core::LightColorPatchParts>,
    /// V3-15 v5：按人精修强度分支，只含三组有效值，不含人物/范围/保护/取样身份。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub portrait: Option<lumicraft_core::PortraitPatch>,
    /// V3-20：创意风格按项复用分支，未选保留目标原值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creative_style: Option<lumicraft_core::CreativeStylePatch>,
}

impl AdjustmentPatch {
    /// v4 信封的空构造器：仅测试与增量构造使用，调用方须随后填入有效分支。
    #[must_use]
    pub fn default_for_v4() -> Self {
        Self {
            format_version: PATCH_FORMAT_VERSION_V4,
            entries: BTreeMap::new(),
            local_lut: None,
            film: None,
            light_color: None,
            portrait: None,
            creative_style: None,
        }
    }

    /// v4 信封构造器：带光色按项分支。
    #[must_use]
    pub fn v4(light_color: lumicraft_core::LightColorPatchParts) -> Self {
        Self {
            format_version: PATCH_FORMAT_VERSION_V4,
            entries: BTreeMap::new(),
            local_lut: None,
            film: None,
            light_color: Some(light_color),
            portrait: None,
            creative_style: None,
        }
    }

    /// v5 信封构造器：带按人精修强度分支，可与其它分支共存。
    #[must_use]
    pub fn v5(portrait: lumicraft_core::PortraitPatch) -> Self {
        Self {
            format_version: PATCH_FORMAT_VERSION_V5,
            entries: BTreeMap::new(),
            local_lut: None,
            film: None,
            light_color: None,
            portrait: Some(portrait),
            creative_style: None,
        }
    }

    /// v1 信封构造器：没有 LUT 分支。
    #[must_use]
    pub fn v1(entries: BTreeMap<String, PatchValue>) -> Self {
        Self {
            format_version: PATCH_FORMAT_VERSION,
            entries,
            local_lut: None,
            film: None,
            light_color: None,
            portrait: None,
            creative_style: None,
        }
    }

    /// v2 信封构造器：至少有一个显式分支。
    #[must_use]
    pub fn v2(entries: BTreeMap<String, PatchValue>, local_lut: Option<LutPatch>) -> Self {
        Self {
            format_version: PATCH_FORMAT_VERSION_V2,
            entries,
            local_lut,
            film: None,
            light_color: None,
            portrait: None,
            creative_style: None,
        }
    }

    /// v3 信封构造器：v2 之上带类型化胶片分支。
    #[must_use]
    pub fn v3(
        entries: BTreeMap<String, PatchValue>,
        local_lut: Option<LutPatch>,
        film: Option<FilmPatch>,
    ) -> Self {
        Self {
            format_version: PATCH_FORMAT_VERSION_V3,
            entries,
            local_lut,
            film,
            light_color: None,
            portrait: None,
            creative_style: None,
        }
    }

    /// v6 信封构造器：v5 之上带创意风格按项复用分支。
    #[must_use]
    pub fn v6(creative_style: lumicraft_core::CreativeStylePatch) -> Self {
        Self {
            format_version: PATCH_FORMAT_VERSION_V6,
            entries: BTreeMap::new(),
            local_lut: None,
            film: None,
            light_color: None,
            portrait: None,
            creative_style: Some(creative_style),
        }
    }
}

/// 应用结果。`changed` 用归一化后的内容身份判定，不用 UI 步长或修订号。
#[derive(Debug, Clone, PartialEq)]
pub struct ApplyOutcome {
    pub document: EditDocument,
    pub changed: bool,
}

/// 补丁层的拒绝原因。稳定码不携带用户数值。
#[derive(Debug, Clone, PartialEq)]
pub enum PatchError {
    /// 空项集合：不是一次有效的按项操作。
    EmptySelection,
    /// 同一 key 重复提交。
    DuplicateKey,
    /// key 不在 C05 白名单。
    UnknownKey,
    /// 补丁信封版本不认识。
    UnsupportedVersion(u32),
    /// 值类型、非有限或越界；不带 key 之外的细节。
    InvalidValue { key: String },
    /// 应用后的文档不合法。
    Document(DocumentError),
    /// 旧单条 LUT 补丁遇到多条 LUT 目标：须显式确认替换整组，否则保留目标栈。
    LutGroupConfirmRequired,
}

impl PatchError {
    #[must_use]
    pub const fn stable_code(&self) -> &'static str {
        match self {
            Self::EmptySelection => "service.patch.empty",
            Self::DuplicateKey => "service.patch.duplicate",
            Self::UnknownKey => "service.patch.unknown_key",
            Self::UnsupportedVersion(_) => "service.patch.unsupported_version",
            Self::InvalidValue { .. } => "service.patch.invalid_value",
            Self::Document(_) => "service.patch.document",
            Self::LutGroupConfirmRequired => "service.patch.lut_confirm",
        }
    }
}

impl core::fmt::Display for PatchError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.stable_code())
    }
}

impl std::error::Error for PatchError {}

/// 校验并冻结用户勾选的 key：去重、保持 C05 的呈现顺序。
///
/// # Errors
///
/// 空集合、表外 key 或同一 key 重复。
pub fn select_keys(keys: &[String]) -> Result<Vec<&'static str>, PatchError> {
    if keys.is_empty() {
        return Err(PatchError::EmptySelection);
    }
    let mut selected = Vec::with_capacity(keys.len());
    for key in keys {
        let spec = C05_KEYS
            .iter()
            .find(|candidate| **candidate == key.as_str())
            .ok_or(PatchError::UnknownKey)?;
        if selected.contains(spec) {
            return Err(PatchError::DuplicateKey);
        }
        selected.push(*spec);
    }
    Ok(selected)
}

/// 从一份**已确认**文档按所选 key 构造补丁。
///
/// 缺项（规格默认）也必须落一条 [`PatchValue::UseDefault`]：勾选复位本身就是操作。
///
/// # Panics
///
/// `keys` 必须先经 [`select_keys`] 校验；直接传入表外 key 时注册表查找断言失败。
#[must_use]
pub fn capture(confirmed: &EditDocument, keys: &[&str]) -> AdjustmentPatch {
    let mut entries = BTreeMap::new();
    for key in keys {
        let value = confirmed
            .global
            .get(&spec_for_str(key).expect("C05 key 已注册").key)
            .cloned()
            .map_or(PatchValue::UseDefault, PatchValue::Set);
        entries.insert((*key).to_string(), value);
    }
    AdjustmentPatch::v1(entries)
}

/// 从一份确认文档按选择键捕获光色按项补丁。
///
/// 组暂停语义：源组暂停时默认不捕获该组保留值（跳过），除非明确选中对应组开关——
/// 选中开关时连同该组值一起捕获。这与试套合并侧 [`crate::style_preflight::merge_effective`]
/// 的放行规则对称，保证"保存—试套—确认"三处对停用值的处理一致（审阅意见 1）。
///
/// # Errors
///
/// 选择键不在光色白名单或重复。
pub fn capture_light(
    confirmed: &EditDocument,
    keys: &[String],
) -> Result<Option<lumicraft_core::LightColorPatchParts>, PatchError> {
    use lumicraft_core::{LightColorGroupKind as G, light_color_keys as LCK};
    let mut selected = Vec::with_capacity(keys.len());
    for key in keys {
        if !LCK::ALL.contains(&key.as_str()) {
            return Err(PatchError::UnknownKey);
        }
        if selected.contains(&key.as_str()) {
            return Err(PatchError::DuplicateKey);
        }
        selected.push(key.as_str());
    }
    if selected.is_empty() {
        return Ok(None);
    }
    let segment = confirmed.light_color.clone().unwrap_or_default();
    let group_enabled = |g: G| segment.groups.enabled(g);
    // 明确选中某组开关键时，组即使暂停也放行其保留值（design §3）。
    let group_switch_picked =
        |group: &str| selected.iter().any(|key| LCK::group_of(key) == Some(group));
    let mut parts = lumicraft_core::LightColorPatchParts::default();
    let identity_curve =
        |curve: &Option<lumicraft_core::ToneCurve>| curve.clone().filter(|c| !c.is_identity());
    if group_enabled(G::Curves) || group_switch_picked("curves") {
        if selected.contains(&LCK::LUMA_CURVE) {
            parts.luma_curve = identity_curve(&segment.luma_curve);
        }
        if selected.contains(&LCK::CURVE_RGB) {
            parts.curve_rgb = identity_curve(&confirmed.curves.rgb);
        }
        if selected.contains(&LCK::CURVE_RED) {
            parts.curve_red = identity_curve(&confirmed.curves.red);
        }
        if selected.contains(&LCK::CURVE_GREEN) {
            parts.curve_green = identity_curve(&confirmed.curves.green);
        }
        if selected.contains(&LCK::CURVE_BLUE) {
            parts.curve_blue = identity_curve(&confirmed.curves.blue);
        }
    }
    if group_enabled(G::Split) || group_switch_picked("split") {
        let band = |key: &str, adjust: lumicraft_core::BandAdjust| {
            if selected.contains(&key) && !adjust.is_neutral() {
                Some(adjust)
            } else {
                None
            }
        };
        parts.band_red = band(LCK::BAND_RED, confirmed.color_mix.red);
        parts.band_orange = band(LCK::BAND_ORANGE, confirmed.color_mix.orange);
        parts.band_yellow = band(LCK::BAND_YELLOW, confirmed.color_mix.yellow);
        parts.band_green = band(LCK::BAND_GREEN, confirmed.color_mix.green);
        parts.band_cyan = band(LCK::BAND_CYAN, confirmed.color_mix.cyan);
        parts.band_blue = band(LCK::BAND_BLUE, confirmed.color_mix.blue);
        parts.band_purple = band(LCK::BAND_PURPLE, confirmed.color_mix.purple);
        parts.band_magenta = band(LCK::BAND_MAGENTA, confirmed.color_mix.magenta);
        if selected.contains(&LCK::SPLIT) && segment.split.is_some_and(|v| !v.is_neutral()) {
            parts.split = segment.split;
        }
    }
    if (group_enabled(G::Grading) || group_switch_picked("grading"))
        && selected.contains(&LCK::GRADING)
        && segment.grading.is_some_and(|v| !v.is_neutral())
    {
        parts.grading = segment.grading;
    }
    if selected.contains(&LCK::MONOCHROME) && segment.monochrome.is_some_and(|v| !v.is_neutral()) {
        parts.monochrome = segment.monochrome;
    }
    if selected.iter().any(|key| LCK::group_of(key).is_some()) {
        parts.groups = Some(segment.groups);
    }
    Ok((!parts.is_empty()).then_some(parts))
}

/// 按显式选择投影胶片分支：只写被选中的分量；源无该段时按初值明确复位目标该项。
/// 未选项为 `None`，保留目标原值；整次未选任何分量时返回 `None`。
#[must_use]
pub fn capture_film(confirmed: &EditDocument, selection: &FilmPatchSelection) -> Option<FilmPatch> {
    if selection.keys.is_empty() {
        return None;
    }
    let style = confirmed
        .film_style
        .unwrap_or_else(lumicraft_core::FilmStyle::initial);
    let mut patch = FilmPatch::default();
    for key in &selection.keys {
        let component = style.component(key)?;
        patch = match key.as_str() {
            lumicraft_core::FILM_TEXTURE_KEY => FilmPatch {
                texture: Some(component),
                ..patch
            },
            lumicraft_core::FILM_GRAIN_KEY => FilmPatch {
                grain: Some(component),
                ..patch
            },
            lumicraft_core::FILM_GLOW_KEY => FilmPatch {
                glow: Some(component),
                ..patch
            },
            _ => patch,
        };
    }
    (!patch.is_empty()).then_some(patch)
}

/// 校验胶片选择键：非法或重复整次拒绝，不吞坏项。
///
/// # Errors
/// 选择键不在胶片白名单，或同一键重复。
pub fn select_film_keys(keys: &[String]) -> Result<Vec<&'static str>, PatchError> {
    let mut selected = Vec::new();
    for key in keys {
        let known = lumicraft_core::FILM_SELECT_KEYS
            .iter()
            .find(|candidate| **candidate == key.as_str())
            .copied()
            .ok_or(PatchError::UnknownKey)?;
        if selected.contains(&known) {
            return Err(PatchError::DuplicateKey);
        }
        selected.push(known);
    }
    Ok(selected)
}

/// 按显式选择投影 LUT 分支：`Unselected` 不写；`FromSource` 取确认槽，源没有则
/// 编码为 `Reset`；`Reset` 明确移除。
/// V3-11/R4：源的 LUT 绑定了蒙版时编码为 `Skip`——蒙版 LUT 不能跨照片复用，
/// 保留目标原槽；全图 LUT 仍可同步（作用范围固定整图）。
/// V4-13：有序栈源按全图条目（含启停与相对次序）编码为 `Sequence`；全部为蒙版条目时
/// 编码为 `Skip` 保留目标组，混合时 `skipped_masked` 记录被跳过的蒙版条目数。
#[must_use]
pub fn capture_lut(confirmed: &EditDocument, selection: LutPatchSelection) -> Option<LutPatch> {
    match selection {
        LutPatchSelection::Unselected => None,
        LutPatchSelection::Reset => Some(LutPatch::Reset),
        LutPatchSelection::FromSource => {
            if let Some(stack) = confirmed.lut_stack.as_ref() {
                if stack.entries.is_empty() {
                    return Some(LutPatch::Reset);
                }
                let mut items = Vec::new();
                let mut skipped_masked = 0u32;
                for entry in &stack.entries {
                    if entry.mask_id.is_some() {
                        skipped_masked = skipped_masked.saturating_add(1);
                        continue;
                    }
                    items.push(LutSequenceItem {
                        content_sha256: entry.content_sha256.clone(),
                        interpretation: entry.interpretation.clone(),
                        strength_percent: entry.strength_percent,
                        enabled: entry.enabled,
                    });
                }
                if items.is_empty() {
                    return Some(LutPatch::Skip);
                }
                return Some(LutPatch::Sequence(LutSequencePatch {
                    items,
                    skipped_masked,
                }));
            }
            Some(match confirmed.local_lut.as_ref() {
                None => LutPatch::Reset,
                Some(reference) if reference.mask_id.is_some() => LutPatch::Skip,
                Some(reference) => LutPatch::Set(reference.clone()),
            })
        }
    }
}

/// V4-13：按分支把补丁信封版本升到所需最高版本（保留旧组合的原版本号）。
pub fn set_capture_version(patch: &mut AdjustmentPatch) {
    let version = if matches!(patch.local_lut, Some(LutPatch::Sequence(_))) {
        PATCH_FORMAT_VERSION_V7
    } else if patch.creative_style.is_some() {
        PATCH_FORMAT_VERSION_V6
    } else if patch.portrait.is_some() {
        PATCH_FORMAT_VERSION_V5
    } else if patch.light_color.is_some() {
        PATCH_FORMAT_VERSION_V4
    } else if patch.film.is_some() {
        PATCH_FORMAT_VERSION_V3
    } else if patch.local_lut.is_some() {
        PATCH_FORMAT_VERSION_V2
    } else {
        PATCH_FORMAT_VERSION
    };
    patch.format_version = version;
}

/// 用全图序列替换目标 LUT 组：空序列=明确清空；首次写栈时把 LUT 键恢复到旧执行锚点
/// （创意调色之前），已有栈保留目标现有的组位置与创意顺序。
fn replace_lut_sequence(
    document: &EditDocument,
    sequence: &LutSequencePatch,
) -> Result<EditDocument, PatchError> {
    let mut out = document.clone();
    if sequence.items.is_empty() {
        if out.lut_stack.is_some() {
            out = out.with_lut_stack(None);
        }
        if out.local_lut.is_some() {
            out = out.with_local_lut(None);
        }
        return Ok(out);
    }
    let mut entries = Vec::with_capacity(sequence.items.len());
    for (index, item) in sequence.items.iter().enumerate() {
        let id = u32::try_from(index + 1).map_err(|_| PatchError::InvalidValue {
            key: LUT_PATCH_KEY.to_string(),
        })?;
        let mut entry = lumicraft_core::LutStackEntry::new(
            id,
            item.content_sha256.clone(),
            item.interpretation.clone(),
            item.strength_percent,
        )
        .map_err(|_| PatchError::InvalidValue {
            key: LUT_PATCH_KEY.to_string(),
        })?;
        entry.enabled = item.enabled;
        entries.push(entry);
    }
    let segment = lumicraft_core::LutStackSegment {
        version: lumicraft_core::LUT_STACK_SEGMENT_VERSION,
        entries,
    };
    segment.validate().map_err(|_| PatchError::InvalidValue {
        key: LUT_PATCH_KEY.to_string(),
    })?;
    if out.lut_stack.is_none()
        && let Some(style) = out.creative_style.as_mut()
        && style.color_order.first().map(String::as_str) != Some(lumicraft_core::COLOR_LUT_KEY)
    {
        let mut order = Vec::with_capacity(style.color_order.len());
        order.push(lumicraft_core::COLOR_LUT_KEY.to_string());
        order.extend(
            style
                .color_order
                .iter()
                .filter(|key| key.as_str() != lumicraft_core::COLOR_LUT_KEY)
                .cloned(),
        );
        style.color_order = order;
    }
    Ok(out.with_lut_stack(Some(segment)))
}

/// 合并 LUT 分支（`apply` 与 `style_preflight` 共用唯一规则）。
/// 旧单条 `Set`/`Reset` 遇到多条目标默认拒绝并要求显式确认（保留目标栈）。
pub(crate) fn merge_lut_patch(
    target: &EditDocument,
    lut: &LutPatch,
    confirm_lut_replace: bool,
) -> Result<EditDocument, PatchError> {
    let multi = target
        .lut_stack
        .as_ref()
        .is_some_and(|stack| stack.entries.len() > 1);
    let has_stack = target.lut_stack.is_some();
    match lut {
        LutPatch::Skip => Ok(target.clone()),
        LutPatch::Set(reference) => {
            reference.validate().map_err(|_| PatchError::InvalidValue {
                key: LUT_PATCH_KEY.to_string(),
            })?;
            if multi && !confirm_lut_replace {
                return Err(PatchError::LutGroupConfirmRequired);
            }
            let full = reference.clone().with_no_mask();
            if has_stack {
                replace_lut_sequence(
                    target,
                    &LutSequencePatch {
                        items: vec![LutSequenceItem {
                            content_sha256: full.content_sha256,
                            interpretation: full.interpretation,
                            strength_percent: full.strength_percent,
                            enabled: true,
                        }],
                        skipped_masked: 0,
                    },
                )
            } else {
                Ok(target.clone().with_local_lut(Some(full)))
            }
        }
        LutPatch::Reset => {
            if multi && !confirm_lut_replace {
                return Err(PatchError::LutGroupConfirmRequired);
            }
            if has_stack {
                replace_lut_sequence(
                    target,
                    &LutSequencePatch {
                        items: Vec::new(),
                        skipped_masked: 0,
                    },
                )
            } else {
                Ok(target.clone().with_local_lut(None))
            }
        }
        LutPatch::Sequence(sequence) => replace_lut_sequence(target, sequence),
    }
}

/// 校验创意风格选择键：非法或重复整次拒绝，不吞坏项。
///
/// # Errors
/// 选择键不在创意风格白名单，或同一键重复。
pub fn select_creative_keys(keys: &[String]) -> Result<Vec<&'static str>, PatchError> {
    let mut selected = Vec::with_capacity(keys.len());
    for key in keys {
        let known = lumicraft_core::CREATIVE_STYLE_SELECT_KEYS
            .iter()
            .find(|candidate| **candidate == key.as_str())
            .copied()
            .ok_or(PatchError::UnknownKey)?;
        if selected.contains(&known) {
            return Err(PatchError::DuplicateKey);
        }
        selected.push(known);
    }
    Ok(selected)
}

/// 按显式选择投影创意风格分支：只写被选中的可复用项，绑定蒙版/皮肤与带位置的光效
/// 由 core 的 `capture` 跳过，目标对应项原样保留。未选任何项返回 `None`。
#[must_use]
pub fn capture_creative_style(
    confirmed: &EditDocument,
    keys: &[String],
) -> Option<lumicraft_core::CreativeStylePatch> {
    lumicraft_core::CreativeStylePatch::capture(confirmed.creative_style.as_ref(), keys)
}

/// 预设目录与单条读取共用的版本白名单：v1…v6 都是允许保存的分支（设计 §6）。
#[must_use]
pub fn is_supported_preset_version(format: i64) -> bool {
    matches!(
        format,
        f if f == i64::from(PATCH_FORMAT_VERSION)
            || f == i64::from(PATCH_FORMAT_VERSION_V2)
            || f == i64::from(PATCH_FORMAT_VERSION_V3)
            || f == i64::from(PATCH_FORMAT_VERSION_V4)
            || f == i64::from(PATCH_FORMAT_VERSION_V5)
            || f == i64::from(PATCH_FORMAT_VERSION_V6)
            || f == i64::from(PATCH_FORMAT_VERSION_V7)
    )
}

/// 校验一个来自 IPC 或存档的补丁信封：版本、key 白名单、类型与数值范围。
///
/// 这里只校验值本身；源类型适用性在 [`apply`] 按目标实际 `SourceKind` 再判一次。
///
/// # Errors
///
/// 版本不支持、空集合、表外 key、非法值。
#[allow(
    clippy::too_many_lines,
    reason = "信封版本与各分支规则集中在一处校验，避免调用方各自漏判"
)]
pub fn validate(patch: &AdjustmentPatch) -> Result<(), PatchError> {
    if patch.format_version != PATCH_FORMAT_VERSION
        && patch.format_version != PATCH_FORMAT_VERSION_V2
        && patch.format_version != PATCH_FORMAT_VERSION_V3
        && patch.format_version != PATCH_FORMAT_VERSION_V4
        && patch.format_version != PATCH_FORMAT_VERSION_V5
        && patch.format_version != PATCH_FORMAT_VERSION_V6
        && patch.format_version != PATCH_FORMAT_VERSION_V7
    {
        return Err(PatchError::UnsupportedVersion(patch.format_version));
    }
    let has_sequence = matches!(patch.local_lut, Some(LutPatch::Sequence(_)));
    if (patch.format_version != PATCH_FORMAT_VERSION_V7 && has_sequence)
        || (patch.format_version == PATCH_FORMAT_VERSION_V7 && !has_sequence)
    {
        return Err(PatchError::UnsupportedVersion(patch.format_version));
    }
    if let Some(LutPatch::Sequence(sequence)) = patch.local_lut.as_ref() {
        for item in &sequence.items {
            item.reference()
                .validate()
                .map_err(|_| PatchError::InvalidValue {
                    key: LUT_PATCH_KEY.to_string(),
                })?;
        }
    }
    // 版本与分支必须严格配对：v1 无分支、v2 只有 LUT、v3 胶片必有且可带 LUT、
    // v4 光色必有且可与其它分支共存（光色按项要与标量/LUT/胶片混选）。
    if (patch.format_version == PATCH_FORMAT_VERSION
        && (patch.local_lut.is_some() || patch.film.is_some() || patch.light_color.is_some()))
        || (patch.format_version == PATCH_FORMAT_VERSION_V2
            && (patch.local_lut.is_none() || patch.film.is_some() || patch.light_color.is_some()))
        || (patch.format_version == PATCH_FORMAT_VERSION_V3
            && patch.film.is_none()
            && patch.light_color.is_some())
        || (patch.format_version == PATCH_FORMAT_VERSION_V3
            && patch.film.is_none()
            && patch.local_lut.is_none())
        || (patch.format_version == PATCH_FORMAT_VERSION_V4 && patch.light_color.is_none())
        || (patch.format_version == PATCH_FORMAT_VERSION_V5 && patch.portrait.is_none())
        || (patch.format_version == PATCH_FORMAT_VERSION_V6 && patch.creative_style.is_none())
    {
        return Err(PatchError::UnsupportedVersion(patch.format_version));
    }
    if patch.entries.is_empty()
        && patch.local_lut.is_none()
        && patch.film.is_none()
        && patch.light_color.is_none()
        && patch.portrait.is_none()
        && patch.creative_style.is_none()
    {
        return Err(PatchError::EmptySelection);
    }
    if patch
        .portrait
        .as_ref()
        .is_some_and(lumicraft_core::PortraitPatch::is_empty)
    {
        return Err(PatchError::EmptySelection);
    }
    if patch
        .creative_style
        .as_ref()
        .is_some_and(lumicraft_core::CreativeStylePatch::is_empty)
    {
        return Err(PatchError::EmptySelection);
    }
    if let Some(light) = patch.light_color.as_ref()
        && light.validate().is_err()
    {
        return Err(PatchError::InvalidValue {
            key: "light_color".to_string(),
        });
    }
    if let Some(film) = patch.film.as_ref() {
        if film.is_empty() {
            return Err(PatchError::EmptySelection);
        }
        for (key, component) in [
            (lumicraft_core::FILM_TEXTURE_KEY, film.texture),
            (lumicraft_core::FILM_GRAIN_KEY, film.grain),
            (lumicraft_core::FILM_GLOW_KEY, film.glow),
        ] {
            if let Some(component) = component
                && component.strength_percent > lumicraft_core::FILM_STRENGTH_MAX
            {
                return Err(PatchError::InvalidValue {
                    key: key.to_string(),
                });
            }
        }
    }
    for (key, value) in &patch.entries {
        let spec = C05_KEYS
            .iter()
            .find(|candidate| **candidate == key.as_str())
            .and_then(|key| spec_for_str(key))
            .ok_or(PatchError::UnknownKey)?;
        if let PatchValue::Set(raw) = value {
            // 用 Ordinary 只做结构性校验（范围／类型／非有限）；C05 十四项本身
            // 对普通图与 RAW 都适用，源适用性仍在 apply 处按目标复核。
            spec.validate(raw, SourceKind::Ordinary)
                .map_err(|_| PatchError::InvalidValue { key: key.clone() })?;
        }
    }
    Ok(())
}

/// 把补丁应用到目标已有编辑，只改补丁内的全局项。
///
/// 基线与合并结果都按目标有效尺寸归一化后才比较内容身份，因此旧档迁读后的
/// 等价值不会被误判成变化。
///
/// # Errors
///
/// 信封非法、值对目标源不适用，或合并后的文档不合法。
pub fn apply(
    target: &EditDocument,
    patch: &AdjustmentPatch,
    kind: SourceKind,
    extent: (u32, u32),
) -> Result<ApplyOutcome, PatchError> {
    apply_with_lut_confirm(target, patch, kind, extent, false)
}

/// 同 [`apply`]，另显式决定旧单条 LUT 补丁遇到多条目标时是否确认替换整组。
///
/// # Errors
///
/// 同 [`apply`]；未确认而目标为多条 LUT 时返回 [`PatchError::LutGroupConfirmRequired`]。
#[allow(
    clippy::too_many_lines,
    reason = "应用入口按既有字段顺序逐项展开，集中保持单一顺序"
)]
pub fn apply_with_lut_confirm(
    target: &EditDocument,
    patch: &AdjustmentPatch,
    kind: SourceKind,
    extent: (u32, u32),
    confirm_lut_replace: bool,
) -> Result<ApplyOutcome, PatchError> {
    validate(patch)?;
    let before = target.clone().normalized(extent);
    let mut after = target.clone();
    if let Some(lut) = &patch.local_lut {
        after = merge_lut_patch(&after, lut, confirm_lut_replace)?;
    }
    if let Some(film) = &patch.film {
        // 逐分量合并：未选项保留目标原值；只写选中项的开关与强度。
        let base = after
            .film_style
            .unwrap_or_else(lumicraft_core::FilmStyle::initial);
        after = after.with_film_style(Some(film.merge(base)));
    }
    if let Some(creative) = &patch.creative_style {
        // 按项复用：只覆盖补丁携带的分项，目标顺序、蒙版绑定与位置光效原样保留。
        let merged = creative.clone().merge(after.creative_style.clone());
        after = after.with_creative_style(merged);
    }
    for (key, value) in &patch.entries {
        let spec = spec_for_str(key).ok_or(PatchError::UnknownKey)?;
        let raw = match value {
            PatchValue::Set(raw) => raw.clone(),
            PatchValue::UseDefault => ParamValue::F32(spec.default),
        };
        after
            .global
            .insert(&spec.key, raw, kind)
            .map_err(|_| PatchError::InvalidValue { key: key.clone() })?;
    }
    let after = after.normalized(extent);
    after.validate(extent, kind).map_err(PatchError::Document)?;
    Ok(ApplyOutcome {
        changed: before.content_key() != after.content_key(),
        document: after,
    })
}

/// 补丁的紧凑持久化文本。
///
/// # Errors
///
/// 序列化器失败（本类型不含不可序列化字段）。
pub fn to_json(patch: &AdjustmentPatch) -> Result<String, PatchError> {
    serde_json::to_string(patch).map_err(|_| PatchError::InvalidValue {
        key: "encode".to_string(),
    })
}

/// 从持久化文本读回并校验。未知字段或坏 JSON 一律拒绝，不做尽力而为。
///
/// # Errors
///
/// 见 [`validate`]。
pub fn from_json(text: &str) -> Result<AdjustmentPatch, PatchError> {
    let patch: AdjustmentPatch =
        serde_json::from_str(text).map_err(|_| PatchError::InvalidValue {
            key: "decode".to_string(),
        })?;
    validate(&patch)?;
    Ok(patch)
}

/// 给项选择器的一行：key、中文标签由桌面壳按既有基础面板提供；这里只给已确认值。
#[must_use]
pub fn confirmed_value(confirmed: &EditDocument, key: &str) -> Option<ParamValue> {
    let spec = spec_for_str(key)?;
    confirmed.global.get(&spec.key).cloned()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::field_reassign_with_default)]

    use super::*;
    use lumicraft_core::{Domain, ParamKey};

    fn doc(values: &[(&str, f32)]) -> EditDocument {
        let mut doc = EditDocument::baseline();
        for (key, value) in values {
            let spec = spec_for_str(key).unwrap();
            doc.global
                .insert(&spec.key, ParamValue::F32(*value), SourceKind::Ordinary)
                .unwrap();
        }
        doc
    }

    fn key_value(key: &str, value: f32) -> (String, PatchValue) {
        (key.to_string(), PatchValue::Set(ParamValue::F32(value)))
    }

    #[test]
    fn selected_default_resets_but_unselected_target_stays() {
        let source = doc(&[("tone.contrast", 0.4)]);
        let keys =
            select_keys(&["tone.contrast".to_string(), "color.vibrance".to_string()]).unwrap();
        let patch = capture(&source, &keys);
        assert_eq!(
            patch.entries["tone.contrast"],
            PatchValue::Set(ParamValue::F32(0.4))
        );
        assert_eq!(patch.entries["color.vibrance"], PatchValue::UseDefault);

        let target = doc(&[
            ("tone.contrast", -0.2),
            ("color.vibrance", 0.6),
            ("exposure.ev", 0.3),
        ]);
        let outcome = apply(&target, &patch, SourceKind::Ordinary, (100, 100)).unwrap();
        assert!(outcome.changed);
        assert_eq!(
            outcome
                .document
                .global
                .get(&ParamKey::new(Domain::Tone, "contrast")),
            Some(&ParamValue::F32(0.4))
        );
        // 勾选但源为默认 ⇒ 目标被复位；未勾选曝光保持原值。
        assert!(
            !outcome
                .document
                .global
                .contains(&ParamKey::new(Domain::Color, "vibrance"))
        );
        assert_eq!(
            outcome
                .document
                .global
                .get(&ParamKey::new(Domain::Exposure, "ev")),
            Some(&ParamValue::F32(0.3))
        );
    }

    #[test]
    fn equivalent_values_do_not_count_as_change() {
        // 规格默认值显式写入后归一化应当与缺席同身份。
        let patch = AdjustmentPatch {
            format_version: PATCH_FORMAT_VERSION,
            entries: [key_value("tone.contrast", 0.0)].into(),
            local_lut: None,
            film: None,
            light_color: None,
            portrait: None,
            creative_style: None,
        };
        let target = doc(&[("tone.contrast", 0.0)]);
        let outcome = apply(&target, &patch, SourceKind::Ordinary, (100, 100)).unwrap();
        assert!(!outcome.changed);
        assert!(outcome.document.global.is_empty());
    }

    #[test]
    fn invalid_envelopes_are_rejected_before_any_application() {
        let target = doc(&[("tone.contrast", 0.2)]);
        let cases = [
            AdjustmentPatch {
                format_version: 2,
                entries: [key_value("tone.contrast", 0.5)].into(),
                local_lut: None,
                film: None,
                light_color: None,
                portrait: None,
                creative_style: None,
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: BTreeMap::new(),
                local_lut: None,
                film: None,
                light_color: None,
                portrait: None,
                creative_style: None,
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: [key_value("detail.sharpen", 0.5)].into(),
                local_lut: None,
                film: None,
                light_color: None,
                portrait: None,
                creative_style: None,
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: [key_value("tone.contrast", 9.0)].into(),
                local_lut: None,
                film: None,
                light_color: None,
                portrait: None,
                creative_style: None,
            },
            AdjustmentPatch {
                format_version: PATCH_FORMAT_VERSION,
                entries: [(
                    "tone.contrast".to_string(),
                    PatchValue::Set(ParamValue::I32(1)),
                )]
                .into(),
                local_lut: None,
                film: None,
                light_color: None,
                portrait: None,
                creative_style: None,
            },
        ];
        for case in cases {
            assert!(apply(&target, &case, SourceKind::Ordinary, (100, 100)).is_err());
        }
        assert!(select_keys(&[]).is_err());
        let mut repeated = vec!["tone.contrast".to_string(), "tone.contrast".to_string()];
        assert!(select_keys(&repeated).is_err());
        repeated.pop();
        repeated.push("color.mix.red".to_string());
        assert!(select_keys(&repeated).is_err());
    }

    #[test]
    fn patch_json_roundtrip_keeps_explicit_default_intent() {
        let patch = AdjustmentPatch {
            format_version: PATCH_FORMAT_VERSION,
            entries: [
                key_value("exposure.ev", 0.5),
                ("color.vibrance".to_string(), PatchValue::UseDefault),
            ]
            .into(),
            local_lut: None,
            film: None,
            light_color: None,
            portrait: None,
            creative_style: None,
        };
        let text = to_json(&patch).unwrap();
        let back = from_json(&text).unwrap();
        assert_eq!(back, patch);
        assert!(from_json(r#"{"format_version":1,"entries":{}}"#).is_err());
    }

    #[test]
    fn v6_creative_style_patch_captures_reusable_items_and_applies() {
        use lumicraft_core::{
            ColorGrade, CreativeStyleSegment, Duotone, EffectStack, FadeEffect, GradientMap,
            STYLE_TICKS, StyleComponent, StyleRange, StyleStop,
        };
        let mut source = EditDocument::baseline();
        let mut seg = CreativeStyleSegment::default();
        seg.color = Some(ColorGrade {
            gradient: Some(GradientMap {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 55,
                },
                range: StyleRange::scoped("sky"), // 绑定蒙版：不可复用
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
                    strength_percent: 60,
                },
                range: StyleRange::whole_image(),
                shadow: [10, 20, 30],
                highlight: [200, 200, 200],
                balance: 500,
                transition: 600,
            }),
            ..ColorGrade::default()
        });
        seg.effects = Some(EffectStack {
            fade: Some(FadeEffect {
                component: StyleComponent {
                    enabled: true,
                    strength_percent: 40,
                },
                range: StyleRange::whole_image(),
            }),
            ..EffectStack::default()
        });
        source.creative_style = Some(seg);
        let keys = [
            "style.color.gradient".to_string(),
            "style.color.duotone".to_string(),
            "style.fx.fade".to_string(),
        ];
        let captured = capture_creative_style(&source, &keys).unwrap();
        assert!(captured.gradient.is_none(), "绑定蒙版项不进补丁");
        assert!(captured.duotone.is_some());
        assert!(captured.fade.is_some());
        let patch = AdjustmentPatch::v6(captured);
        validate(&patch).unwrap();
        // 往返序列化保持 v6
        let back = from_json(&to_json(&patch).unwrap()).unwrap();
        assert_eq!(back, patch);
        // 应用到目标：全图项写入，目标原顺序与未选项保留。
        let target = doc(&[]);
        let outcome = apply(&target, &patch, SourceKind::Ordinary, (100, 100)).unwrap();
        assert!(outcome.changed);
        let applied = outcome.document.creative_style.unwrap();
        assert_eq!(
            applied
                .color
                .unwrap()
                .duotone
                .unwrap()
                .component
                .strength_percent,
            60
        );
        assert_eq!(
            applied
                .effects
                .unwrap()
                .fade
                .unwrap()
                .component
                .strength_percent,
            40
        );
    }

    #[test]
    fn v6_requires_creative_style_branch() {
        let patch = AdjustmentPatch {
            creative_style: None,
            format_version: PATCH_FORMAT_VERSION_V6,
            ..AdjustmentPatch::default_for_v4()
        };
        assert!(validate(&patch).is_err(), "v6 必须有创意风格分支");
    }
}
