//! V3-09 · 有类型的光色按项补丁。
//!
//! 与 C20 的 [`crate::FilmPatchParts`] 对称：每个光色子结构独立可选，未选保留目标原值，
//! 选中则写明确切值。只承载补丁语义——从一份已确认文档按选择捕获、校验、合并到目标，
//! 不读文件、不进成像配方。补丁信封由 service 的 `AdjustmentPatch` v4 持有。
//!
//! 组开关按设计 §3：只在明确选中对应开关时复制；源组暂停时默认跳过其保留值，
//! 目标组暂停且未选对应开关时跳过组内项目。这样"被跳过的停用值"不会穿过预览／应用
//! 两层而写入目标（审阅意见 1）。

use serde::{Deserialize, Serialize};

use crate::document::{BandAdjust, ToneCurve};
use crate::light_color::{CustomSplit, LightColorGroups, MonochromeMix};

/// 光色子结构的选择单位。稳定键不改名；与 C05 标量 key、胶片键共同构成选择表。
pub mod keys {
    pub const LUMA_CURVE: &str = "light.luma_curve";
    pub const CURVE_RGB: &str = "light.curve.rgb";
    pub const CURVE_RED: &str = "light.curve.red";
    pub const CURVE_GREEN: &str = "light.curve.green";
    pub const CURVE_BLUE: &str = "light.curve.blue";
    pub const BAND_RED: &str = "light.band.red";
    pub const BAND_ORANGE: &str = "light.band.orange";
    pub const BAND_YELLOW: &str = "light.band.yellow";
    pub const BAND_GREEN: &str = "light.band.green";
    pub const BAND_CYAN: &str = "light.band.cyan";
    pub const BAND_BLUE: &str = "light.band.blue";
    pub const BAND_PURPLE: &str = "light.band.purple";
    pub const BAND_MAGENTA: &str = "light.band.magenta";
    pub const SPLIT: &str = "light.split";
    pub const GRADING: &str = "light.grading";
    pub const MONOCHROME: &str = "light.monochrome";
    pub const GROUP_BASE_TONE: &str = "light.group.base_tone";
    pub const GROUP_VIBRANCE: &str = "light.group.vibrance_saturation";
    pub const GROUP_CURVES: &str = "light.group.curves";
    pub const GROUP_SPLIT: &str = "light.group.split";
    pub const GROUP_GRADING: &str = "light.group.grading";
    pub const GROUP_TEXTURE: &str = "light.group.texture";

    /// 全部光色选择键，顺序即界面呈现顺序。
    pub const ALL: [&str; 22] = [
        LUMA_CURVE,
        CURVE_RGB,
        CURVE_RED,
        CURVE_GREEN,
        CURVE_BLUE,
        BAND_RED,
        BAND_ORANGE,
        BAND_YELLOW,
        BAND_GREEN,
        BAND_CYAN,
        BAND_BLUE,
        BAND_PURPLE,
        BAND_MAGENTA,
        SPLIT,
        GRADING,
        MONOCHROME,
        GROUP_BASE_TONE,
        GROUP_VIBRANCE,
        GROUP_CURVES,
        GROUP_SPLIT,
        GROUP_GRADING,
        GROUP_TEXTURE,
    ];

    /// 组开关键到所属组，便于摘要标注"该开关对同组保留值的影响"。
    #[must_use]
    pub fn group_of(key: &str) -> Option<&'static str> {
        match key {
            LUMA_CURVE | CURVE_RGB | CURVE_RED | CURVE_GREEN | CURVE_BLUE | GROUP_CURVES => {
                Some("curves")
            }
            BAND_RED | BAND_ORANGE | BAND_YELLOW | BAND_GREEN | BAND_CYAN | BAND_BLUE
            | BAND_PURPLE | BAND_MAGENTA | SPLIT | GROUP_SPLIT => Some("split"),
            GRADING | GROUP_GRADING => Some("grading"),
            GROUP_BASE_TONE => Some("base_tone"),
            GROUP_VIBRANCE => Some("vibrance_saturation"),
            GROUP_TEXTURE => Some("texture"),
            // 黑白自带开关、不属任何组；其余未知键同样无组。
            _ => None,
        }
    }
}

/// 一个值卡槽：选中时携带值，未选为 `None`。用 `Some(default)` 表达"明确复位"。
type Slot<T> = Option<T>;

/// 有类型的光色补丁项：每个字段独立可选，未选字段不写、保留目标原值。
///
/// 曲线与色域属于既有 `document.curves` / `document.color_mix`；分色、分级、黑白与
/// 组开关属于 `document.light_color`。补丁只存选中项的确切值，不复制未选的子结构。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct LightColorPatchParts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub luma_curve: Slot<ToneCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_rgb: Slot<ToneCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_red: Slot<ToneCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_green: Slot<ToneCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curve_blue: Slot<ToneCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_red: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_orange: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_yellow: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_green: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_cyan: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_blue: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_purple: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band_magenta: Slot<BandAdjust>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Slot<CustomSplit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grading: Slot<crate::light_color::ColorGrading>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monochrome: Slot<MonochromeMix>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Slot<LightColorGroups>,
}

impl LightColorPatchParts {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.luma_curve.is_none()
            && self.curve_rgb.is_none()
            && self.curve_red.is_none()
            && self.curve_green.is_none()
            && self.curve_blue.is_none()
            && self.band_red.is_none()
            && self.band_orange.is_none()
            && self.band_yellow.is_none()
            && self.band_green.is_none()
            && self.band_cyan.is_none()
            && self.band_blue.is_none()
            && self.band_purple.is_none()
            && self.band_magenta.is_none()
            && self.split.is_none()
            && self.grading.is_none()
            && self.monochrome.is_none()
            && self.groups.is_none()
    }

    /// 逐字段校验；坏值整次拒绝，不截断成合法值。
    ///
    /// # Errors
    ///
    /// 任一选中子结构越界或版本非法。
    pub fn validate(&self) -> Result<(), crate::light_color::LightColorError> {
        use crate::light_color::LightColorError;
        let curve_ok = |c: &Option<ToneCurve>| c.as_ref().is_none_or(|v| v.validate().is_ok());
        if !curve_ok(&self.luma_curve)
            || !curve_ok(&self.curve_rgb)
            || !curve_ok(&self.curve_red)
            || !curve_ok(&self.curve_green)
            || !curve_ok(&self.curve_blue)
        {
            return Err(LightColorError::GradeRange);
        }
        let band_ok = |b: &Option<BandAdjust>| b.as_ref().is_none_or(|v| v.validate().is_ok());
        if [
            &self.band_red,
            &self.band_orange,
            &self.band_yellow,
            &self.band_green,
            &self.band_cyan,
            &self.band_blue,
            &self.band_purple,
            &self.band_magenta,
        ]
        .iter()
        .any(|slot| !band_ok(slot))
        {
            return Err(LightColorError::SplitRange);
        }
        if self.split.as_ref().is_some_and(|v| v.validate().is_err()) {
            return Err(LightColorError::SplitRange);
        }
        if self.grading.as_ref().is_some_and(|v| v.validate().is_err()) {
            return Err(LightColorError::GradeRange);
        }
        if self
            .monochrome
            .as_ref()
            .is_some_and(|v| v.validate().is_err())
        {
            return Err(LightColorError::MonoWeightRange);
        }
        Ok(())
    }

    /// 选中键集合（有序），供回执与换项使用。
    #[must_use]
    pub fn selected_keys(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.luma_curve.is_some() {
            out.push(keys::LUMA_CURVE);
        }
        for (slot, key) in [
            (&self.curve_rgb, keys::CURVE_RGB),
            (&self.curve_red, keys::CURVE_RED),
            (&self.curve_green, keys::CURVE_GREEN),
            (&self.curve_blue, keys::CURVE_BLUE),
        ] {
            if slot.is_some() {
                out.push(key);
            }
        }
        for (slot, key) in [
            (&self.band_red, keys::BAND_RED),
            (&self.band_orange, keys::BAND_ORANGE),
            (&self.band_yellow, keys::BAND_YELLOW),
            (&self.band_green, keys::BAND_GREEN),
            (&self.band_cyan, keys::BAND_CYAN),
            (&self.band_blue, keys::BAND_BLUE),
            (&self.band_purple, keys::BAND_PURPLE),
            (&self.band_magenta, keys::BAND_MAGENTA),
        ] {
            if slot.is_some() {
                out.push(key);
            }
        }
        if self.split.is_some() {
            out.push(keys::SPLIT);
        }
        if self.grading.is_some() {
            out.push(keys::GRADING);
        }
        if self.monochrome.is_some() {
            out.push(keys::MONOCHROME);
        }
        if self.groups.is_some() {
            out.extend([
                keys::GROUP_BASE_TONE,
                keys::GROUP_VIBRANCE,
                keys::GROUP_CURVES,
                keys::GROUP_SPLIT,
                keys::GROUP_GRADING,
                keys::GROUP_TEXTURE,
            ]);
        }
        out
    }

    /// 按选择键投影：未列出的子结构清空（未选＝保留目标），列出的保留源值。
    /// 组开关是一组整体：只要选中任一组开关键就整体复制（与 UI 的组开关勾选一致）。
    #[must_use]
    pub fn select(&self, keys: &[String]) -> Self {
        let has = |key: &str| keys.iter().any(|k| k == key);
        let mut out = Self::default();
        if has(keys::LUMA_CURVE) {
            out.luma_curve.clone_from(&self.luma_curve);
        }
        if has(keys::CURVE_RGB) {
            out.curve_rgb.clone_from(&self.curve_rgb);
        }
        if has(keys::CURVE_RED) {
            out.curve_red.clone_from(&self.curve_red);
        }
        if has(keys::CURVE_GREEN) {
            out.curve_green.clone_from(&self.curve_green);
        }
        if has(keys::CURVE_BLUE) {
            out.curve_blue.clone_from(&self.curve_blue);
        }
        if has(keys::BAND_RED) {
            out.band_red = self.band_red;
        }
        if has(keys::BAND_ORANGE) {
            out.band_orange = self.band_orange;
        }
        if has(keys::BAND_YELLOW) {
            out.band_yellow = self.band_yellow;
        }
        if has(keys::BAND_GREEN) {
            out.band_green = self.band_green;
        }
        if has(keys::BAND_CYAN) {
            out.band_cyan = self.band_cyan;
        }
        if has(keys::BAND_BLUE) {
            out.band_blue = self.band_blue;
        }
        if has(keys::BAND_PURPLE) {
            out.band_purple = self.band_purple;
        }
        if has(keys::BAND_MAGENTA) {
            out.band_magenta = self.band_magenta;
        }
        if has(keys::SPLIT) {
            out.split = self.split;
        }
        if has(keys::GRADING) {
            out.grading = self.grading;
        }
        if has(keys::MONOCHROME) {
            out.monochrome = self.monochrome;
        }
        if [
            keys::GROUP_BASE_TONE,
            keys::GROUP_VIBRANCE,
            keys::GROUP_CURVES,
            keys::GROUP_SPLIT,
            keys::GROUP_GRADING,
            keys::GROUP_TEXTURE,
        ]
        .iter()
        .any(|key| has(key))
        {
            out.groups = self.groups;
        }
        out
    }

    /// 内容指纹的贡献串：只含选中键与值，顺序由 `ALL` 固定，不依赖结构体布局。
    #[must_use]
    pub fn canonical(&self) -> Vec<String> {
        let mut parts = Vec::new();
        let curve = |slot: &Option<ToneCurve>, key: &str, parts: &mut Vec<String>| {
            if let Some(value) = slot {
                parts.push(key.to_string());
                parts.push(
                    value
                        .points
                        .iter()
                        .map(|p| format!("{},{}", p.x, p.y))
                        .collect::<Vec<_>>()
                        .join(";"),
                );
            }
        };
        curve(&self.luma_curve, keys::LUMA_CURVE, &mut parts);
        curve(&self.curve_rgb, keys::CURVE_RGB, &mut parts);
        curve(&self.curve_red, keys::CURVE_RED, &mut parts);
        curve(&self.curve_green, keys::CURVE_GREEN, &mut parts);
        curve(&self.curve_blue, keys::CURVE_BLUE, &mut parts);
        let band = |slot: &Option<BandAdjust>, key: &str, parts: &mut Vec<String>| {
            if let Some(v) = slot {
                parts.push(key.to_string());
                parts.push(format!("{}:{}:{}", v.hue_shift, v.saturation, v.lightness));
            }
        };
        band(&self.band_red, keys::BAND_RED, &mut parts);
        band(&self.band_orange, keys::BAND_ORANGE, &mut parts);
        band(&self.band_yellow, keys::BAND_YELLOW, &mut parts);
        band(&self.band_green, keys::BAND_GREEN, &mut parts);
        band(&self.band_cyan, keys::BAND_CYAN, &mut parts);
        band(&self.band_blue, keys::BAND_BLUE, &mut parts);
        band(&self.band_purple, keys::BAND_PURPLE, &mut parts);
        band(&self.band_magenta, keys::BAND_MAGENTA, &mut parts);
        if let Some(v) = &self.split {
            parts.extend(v.canonical());
        }
        if let Some(v) = &self.grading {
            parts.extend(v.canonical());
        }
        if let Some(v) = &self.monochrome {
            parts.extend(v.canonical());
        }
        if let Some(v) = &self.groups {
            parts.extend(v.canonical());
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn empty_parts_have_no_keys_or_identity() {
        let parts = LightColorPatchParts::default();
        assert!(parts.is_empty());
        assert_eq!(parts.selected_keys().len(), 0);
        assert_eq!(parts.canonical().len(), 0);
        assert!(parts.validate().is_ok());
    }

    #[test]
    fn selecting_a_curve_and_band_yields_stable_keys_and_identity() {
        let mut parts = LightColorPatchParts {
            curve_rgb: Some(ToneCurve {
                interpolation: crate::CurveInterpolation::default(),
                points: vec![
                    crate::document::CurvePoint { x: 0, y: 0 },
                    crate::document::CurvePoint { x: 4096, y: 4096 },
                ],
            }),
            ..LightColorPatchParts::default()
        };
        parts.band_red = Some(BandAdjust {
            hue_shift: 5,
            saturation: 10,
            lightness: 0,
        });
        assert!(!parts.is_empty());
        let selected = parts.selected_keys();
        assert_eq!(selected, vec![keys::CURVE_RGB, keys::BAND_RED]);
        let canonical = parts.canonical().join("|");
        assert!(canonical.contains(keys::CURVE_RGB));
        assert!(canonical.contains(keys::BAND_RED));
    }

    #[test]
    fn group_key_maps_to_own_group() {
        assert_eq!(keys::group_of(keys::GROUP_CURVES), Some("curves"));
        // 明度曲线属于 curves 组，跳过时归因到该组；黑白自带开关、不属任何组。
        assert_eq!(keys::group_of(keys::LUMA_CURVE), Some("curves"));
        assert_eq!(keys::group_of(keys::BAND_RED), Some("split"));
        assert_eq!(keys::group_of(keys::MONOCHROME), None);
    }
}
