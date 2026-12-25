//! V3-09 · 风格按项预检与合并：试套与确认共用的唯一合并入口。
//!
//! 审阅意见 1：预览与确认必须用同一份"有效补丁"在**同一基线**上合并，并产出结构化
//! 摘要。确认不再把候选补丁另转成 `EditPatch` 重放——那会在停用组只在预览侧过滤时
//! 把"已跳过"的值写进目标。这里对两类入口都调用 [`merge_effective`]，结果逐字节一致。
//!
//! 组开关语义（设计 §3）：
//! - 源组暂停时默认跳过该组保留值，只有明确选中该组开关才复制；
//! - 目标组暂停且未选中对应开关时跳过组内项目，保留目标原值；
//! - 黑白开启暂停分级时，分级保留值当前不可见，摘要标注。
//!
//! 不写历史、不读档库、不碰渲染；纯文档 → 文档的函数。

// 光色选择键到组的映射天然是多键归一：多个键落到同一组，分支体相同但语义不同。
#![allow(
    clippy::match_same_arms,
    clippy::too_many_lines,
    clippy::collapsible_if,
    clippy::trivially_copy_pass_by_ref,
    reason = "多键归一到同一组；合并入口按四类子结构顺序展开；关卡判断按阶段分层表达"
)]

use lumicraft_core::{
    CurveChannel, EditDocument, HueBand, LightColorGroupKind, LightColorGroups,
    LightColorPatchParts, ParamValue, SourceKind, spec_for_str,
};

use crate::patch::{AdjustmentPatch, PatchValue};

/// 摘要中一项的归类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectKind {
    /// 选中项写入了非默认值。
    Changed,
    /// 选中项写入默认值，目标被复位。
    Reset,
    /// 项被跳过：组暂停且未选开关。
    SkippedPaused,
    /// 项当前不生效：黑白暂停了分级。
    InactiveByMono,
}

/// 一个选择键的预检结论。稳定码不携带用户数值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectRow {
    pub key: String,
    pub kind: EffectKind,
    /// 跳过的成因组；仅 `SkippedPaused` 有值。
    pub group: Option<&'static str>,
}

/// 一次有效合并的结果：候选文档 + 预检摘要。
#[derive(Debug, Clone, PartialEq)]
pub struct PreflightOutcome {
    pub document: EditDocument,
    pub effects: Vec<EffectRow>,
}

fn group_enabled(segment: &lumicraft_core::LightColorSegment, group: LightColorGroupKind) -> bool {
    segment.groups.enabled(group)
}

/// 目标组是否放行某键：目标无光色段时全部放行；有段时按该组开关。
fn target_allows(base: &EditDocument, key: &str) -> Option<&'static str> {
    let segment = base.light_color.as_ref()?;
    let group = match key {
        lumicraft_core::light_color_keys::LUMA_CURVE
        | lumicraft_core::light_color_keys::CURVE_RGB
        | lumicraft_core::light_color_keys::CURVE_RED
        | lumicraft_core::light_color_keys::CURVE_GREEN
        | lumicraft_core::light_color_keys::CURVE_BLUE => LightColorGroupKind::Curves,
        lumicraft_core::light_color_keys::BAND_RED
        | lumicraft_core::light_color_keys::BAND_ORANGE
        | lumicraft_core::light_color_keys::BAND_YELLOW
        | lumicraft_core::light_color_keys::BAND_GREEN
        | lumicraft_core::light_color_keys::BAND_CYAN
        | lumicraft_core::light_color_keys::BAND_BLUE
        | lumicraft_core::light_color_keys::BAND_PURPLE
        | lumicraft_core::light_color_keys::BAND_MAGENTA
        | lumicraft_core::light_color_keys::SPLIT => LightColorGroupKind::Split,
        lumicraft_core::light_color_keys::GRADING => LightColorGroupKind::Grading,
        lumicraft_core::light_color_keys::GROUP_BASE_TONE => LightColorGroupKind::BaseTone,
        lumicraft_core::light_color_keys::GROUP_VIBRANCE => LightColorGroupKind::VibranceSaturation,
        lumicraft_core::light_color_keys::GROUP_CURVES => LightColorGroupKind::Curves,
        lumicraft_core::light_color_keys::GROUP_SPLIT => LightColorGroupKind::Split,
        lumicraft_core::light_color_keys::GROUP_GRADING => LightColorGroupKind::Grading,
        lumicraft_core::light_color_keys::GROUP_TEXTURE => LightColorGroupKind::Texture,
        _ => return None,
    };
    (!group_enabled(segment, group))
        .then(|| lumicraft_core::light_color_keys::group_of(key).unwrap_or(""))
}

/// 源组是否放行该键：源无光色段（补丁只选中值）时全部放行。
fn source_allows(source: &EditDocument, key: &str) -> Option<&'static str> {
    let segment = source.light_color.as_ref()?;
    let group = match key {
        lumicraft_core::light_color_keys::LUMA_CURVE
        | lumicraft_core::light_color_keys::CURVE_RGB
        | lumicraft_core::light_color_keys::CURVE_RED
        | lumicraft_core::light_color_keys::CURVE_GREEN
        | lumicraft_core::light_color_keys::CURVE_BLUE => LightColorGroupKind::Curves,
        lumicraft_core::light_color_keys::BAND_RED
        | lumicraft_core::light_color_keys::BAND_ORANGE
        | lumicraft_core::light_color_keys::BAND_YELLOW
        | lumicraft_core::light_color_keys::BAND_GREEN
        | lumicraft_core::light_color_keys::BAND_CYAN
        | lumicraft_core::light_color_keys::BAND_BLUE
        | lumicraft_core::light_color_keys::BAND_PURPLE
        | lumicraft_core::light_color_keys::BAND_MAGENTA
        | lumicraft_core::light_color_keys::SPLIT => LightColorGroupKind::Split,
        lumicraft_core::light_color_keys::GRADING => LightColorGroupKind::Grading,
        lumicraft_core::light_color_keys::GROUP_CURVES => LightColorGroupKind::Curves,
        lumicraft_core::light_color_keys::GROUP_SPLIT => LightColorGroupKind::Split,
        lumicraft_core::light_color_keys::GROUP_GRADING => LightColorGroupKind::Grading,
        _ => return None,
    };
    (!group_enabled(segment, group))
        .then(|| lumicraft_core::light_color_keys::group_of(key).unwrap_or(""))
}

fn effect_for(value_is_default: bool) -> EffectKind {
    if value_is_default {
        EffectKind::Reset
    } else {
        EffectKind::Changed
    }
}

/// 在 `base` 上合并 `patch` 的所有有效项，产出候选文档与摘要。
///
/// 这是试套预览与单张确认**唯一**的合并入口。`source` 传补丁被捕获时的确认基线，
/// 用来判断"源组暂停"是否要跳过保留值；试套与确认都用捕获时的同一基线，因此一致。
///
/// # Errors
///
/// 补丁值非法、目标源类型不适用，或合并后的文档不合法。
pub fn merge_effective(
    base: &EditDocument,
    patch: &AdjustmentPatch,
    source: &EditDocument,
    kind: SourceKind,
    extent: (u32, u32),
) -> Result<PreflightOutcome, crate::error::ServiceError> {
    crate::patch::validate(patch)?;
    let mut out = base.clone();
    let mut effects = Vec::new();

    // 1) 全局标量：与旧 apply 完全同语义（缺项保留，选中默认复位）。
    // 设计 §3：标量（含质感组锐化降噪）无条件按项复制；组开关过滤只作用于
    // 光色段内子结构（见 merge_light），不作用于这些发布过的标量 key。
    for (key, value) in &patch.entries {
        let spec = spec_for_str(key).ok_or(crate::patch::PatchError::UnknownKey)?;
        let raw = match value {
            PatchValue::Set(raw) => raw.clone(),
            PatchValue::UseDefault => ParamValue::F32(spec.default),
        };
        out.global
            .insert(&spec.key, raw, kind)
            .map_err(|_| crate::patch::PatchError::InvalidValue { key: key.clone() })?;
        let is_default = matches!(value, PatchValue::UseDefault)
            || out
                .global
                .get(&spec.key)
                .and_then(ParamValue::as_f32)
                .is_some_and(|v| (v - spec.default).abs() < f32::EPSILON);
        effects.push(EffectRow {
            key: key.clone(),
            kind: effect_for(is_default),
            group: None,
        });
    }

    // 2) LUT / 胶片分支：沿用既有原子语义。
    if let Some(lut) = &patch.local_lut {
        match lut {
            crate::patch::LutPatch::Set(reference) => {
                reference
                    .validate()
                    .map_err(|_| crate::patch::PatchError::InvalidValue {
                        key: crate::patch::LUT_PATCH_KEY.to_string(),
                    })?;
            }
            crate::patch::LutPatch::Reset | crate::patch::LutPatch::Skip => {}
        }
        // V3-11/R4：Skip 保留目标原槽与范围（蒙版 LUT 跨照片不适用），其余按原子语义。
        match lut {
            crate::patch::LutPatch::Set(reference) => {
                out = out.with_local_lut(Some(reference.clone().with_no_mask()));
            }
            crate::patch::LutPatch::Reset => out = out.with_local_lut(None),
            crate::patch::LutPatch::Skip => {} // 保留 out.local_lut 原值。
        }
        effects.push(EffectRow {
            key: crate::patch::LUT_PATCH_KEY.to_string(),
            kind: match lut {
                crate::patch::LutPatch::Skip => EffectKind::SkippedPaused,
                _ => EffectKind::Changed,
            },
            group: None,
        });
    }
    if let Some(film) = &patch.film {
        let base_style = out
            .film_style
            .unwrap_or_else(lumicraft_core::FilmStyle::initial);
        out = out.with_film_style(Some(film.merge(base_style)));
        for key in lumicraft_core::FILM_SELECT_KEYS {
            if film.selected(key).is_some() {
                effects.push(EffectRow {
                    key: key.to_string(),
                    kind: EffectKind::Changed,
                    group: None,
                });
            }
        }
    }

    // 2b) V4-10：创意风格按项复用分支，只覆盖补丁携带的分项，其余保留目标原值。
    if let Some(creative) = &patch.creative_style {
        let merged = creative.clone().merge(out.creative_style.clone());
        out = out.with_creative_style(merged);
        for key in creative_patch_keys(creative) {
            effects.push(EffectRow {
                key: key.to_string(),
                kind: EffectKind::Changed,
                group: None,
            });
        }
    }

    // 3) 光色按项分支（v4）：逐子结构合并，遵守源/目标组暂停语义。
    if let Some(light) = &patch.light_color {
        merge_light(&mut out, light, source, &mut effects);
        let segment = out.light_color.clone();
        out = out.with_light_color(segment);
    }

    let out = out.normalized(extent);
    out.validate(extent, kind)
        .map_err(crate::patch::PatchError::Document)?;
    Ok(PreflightOutcome {
        document: out,
        effects,
    })
}

/// 组开关选中时该组值放行；否则目标组或源组暂停都要跳过（design §3）。
fn blocked_group(
    key: &str,
    light: &LightColorPatchParts,
    out: &EditDocument,
    source: &EditDocument,
) -> Option<&'static str> {
    let group_name = lumicraft_core::light_color_keys::group_of(key)?;
    // 明确选中了该组开关（补丁带 groups 且该开关为 true）→ 放行。
    if let Some(groups) = &light.groups {
        let enabled = match group_name {
            "base_tone" => groups.base_tone,
            "vibrance_saturation" => groups.vibrance_saturation,
            "curves" => groups.curves,
            "split" => groups.split,
            "grading" => groups.grading,
            "texture" => groups.texture,
            _ => false,
        };
        if enabled {
            return None;
        }
    }
    // 目标组暂停 → 跳过；否则源组暂停（默认跳过保留值）→ 跳过。
    if target_allows(out, key).is_some() || source_allows(source, key).is_some() {
        return Some(group_name);
    }
    None
}

fn merge_light(
    out: &mut EditDocument,
    light: &LightColorPatchParts,
    source: &EditDocument,
    effects: &mut Vec<EffectRow>,
) {
    // 组开关先落地：既是被选中的效果，也让后续子结构的暂停判断看到启用后的状态。
    let mut segment = out.light_color.clone().unwrap_or_default();
    if let Some(groups) = &light.groups {
        merge_groups(&mut segment, groups);
        for key in [
            lumicraft_core::light_color_keys::GROUP_BASE_TONE,
            lumicraft_core::light_color_keys::GROUP_VIBRANCE,
            lumicraft_core::light_color_keys::GROUP_CURVES,
            lumicraft_core::light_color_keys::GROUP_SPLIT,
            lumicraft_core::light_color_keys::GROUP_GRADING,
            lumicraft_core::light_color_keys::GROUP_TEXTURE,
        ] {
            effects.push(EffectRow {
                key: key.to_string(),
                kind: EffectKind::Changed,
                group: None,
            });
        }
    }
    out.light_color = Some(segment.clone());

    let mut set_curve =
        |slot: &Option<lumicraft_core::ToneCurve>, key: &str, channel: Option<CurveChannel>| {
            let Some(value) = slot else { return };
            if let Some(g) = blocked_group(key, light, out, source) {
                effects.push(EffectRow {
                    key: key.to_string(),
                    kind: EffectKind::SkippedPaused,
                    group: Some(g),
                });
                return;
            }
            let is_default = value.is_identity();
            if let Some(channel) = channel {
                out.curves.set(
                    channel,
                    if is_default {
                        None
                    } else {
                        Some(value.clone())
                    },
                );
            } else {
                segment.luma_curve = if is_default {
                    None
                } else {
                    Some(value.clone())
                };
            }
            effects.push(EffectRow {
                key: key.to_string(),
                kind: effect_for(is_default),
                group: None,
            });
        };
    set_curve(
        &light.luma_curve,
        lumicraft_core::light_color_keys::LUMA_CURVE,
        None,
    );
    set_curve(
        &light.curve_rgb,
        lumicraft_core::light_color_keys::CURVE_RGB,
        Some(CurveChannel::Rgb),
    );
    set_curve(
        &light.curve_red,
        lumicraft_core::light_color_keys::CURVE_RED,
        Some(CurveChannel::Red),
    );
    set_curve(
        &light.curve_green,
        lumicraft_core::light_color_keys::CURVE_GREEN,
        Some(CurveChannel::Green),
    );
    set_curve(
        &light.curve_blue,
        lumicraft_core::light_color_keys::CURVE_BLUE,
        Some(CurveChannel::Blue),
    );

    let mut set_band = |slot: &Option<lumicraft_core::BandAdjust>, key: &str, band: HueBand| {
        let Some(value) = slot else { return };
        if let Some(g) = blocked_group(key, light, out, source) {
            effects.push(EffectRow {
                key: key.to_string(),
                kind: EffectKind::SkippedPaused,
                group: Some(g),
            });
            return;
        }
        out.color_mix.set(band, *value);
        effects.push(EffectRow {
            key: key.to_string(),
            kind: effect_for(value.is_neutral()),
            group: None,
        });
    };
    set_band(
        &light.band_red,
        lumicraft_core::light_color_keys::BAND_RED,
        HueBand::Red,
    );
    set_band(
        &light.band_orange,
        lumicraft_core::light_color_keys::BAND_ORANGE,
        HueBand::Orange,
    );
    set_band(
        &light.band_yellow,
        lumicraft_core::light_color_keys::BAND_YELLOW,
        HueBand::Yellow,
    );
    set_band(
        &light.band_green,
        lumicraft_core::light_color_keys::BAND_GREEN,
        HueBand::Green,
    );
    set_band(
        &light.band_cyan,
        lumicraft_core::light_color_keys::BAND_CYAN,
        HueBand::Cyan,
    );
    set_band(
        &light.band_blue,
        lumicraft_core::light_color_keys::BAND_BLUE,
        HueBand::Blue,
    );
    set_band(
        &light.band_purple,
        lumicraft_core::light_color_keys::BAND_PURPLE,
        HueBand::Purple,
    );
    set_band(
        &light.band_magenta,
        lumicraft_core::light_color_keys::BAND_MAGENTA,
        HueBand::Magenta,
    );

    if let Some(value) = &light.split {
        let key = lumicraft_core::light_color_keys::SPLIT;
        if let Some(g) = blocked_group(key, light, out, source) {
            effects.push(EffectRow {
                key: key.to_string(),
                kind: EffectKind::SkippedPaused,
                group: Some(g),
            });
        } else {
            segment.split = if value.is_neutral() {
                None
            } else {
                Some(*value)
            };
            effects.push(EffectRow {
                key: key.to_string(),
                kind: effect_for(value.is_neutral()),
                group: None,
            });
        }
    }
    if let Some(value) = &light.grading {
        let key = lumicraft_core::light_color_keys::GRADING;
        if let Some(g) = blocked_group(key, light, out, source) {
            effects.push(EffectRow {
                key: key.to_string(),
                kind: EffectKind::SkippedPaused,
                group: Some(g),
            });
        } else {
            segment.grading = if value.is_neutral() {
                None
            } else {
                Some(*value)
            };
            effects.push(EffectRow {
                key: key.to_string(),
                kind: effect_for(value.is_neutral()),
                group: None,
            });
        }
    }
    if let Some(value) = &light.monochrome {
        segment.monochrome = if value.is_neutral() {
            None
        } else {
            Some(*value)
        };
        effects.push(EffectRow {
            key: lumicraft_core::light_color_keys::MONOCHROME.to_string(),
            kind: effect_for(value.is_neutral()),
            group: None,
        });
    }
    // 黑白开启暂停分级：把已选分级标注为不可见，并保留其原值供重新启用。
    if segment.monochrome.as_ref().is_some_and(|mono| mono.enabled) && segment.grading.is_some() {
        if let Some(row) = effects
            .iter_mut()
            .find(|r| r.key == lumicraft_core::light_color_keys::GRADING)
        {
            row.kind = EffectKind::InactiveByMono;
        }
    }
    out.light_color = Some(segment);
}

fn merge_groups(segment: &mut lumicraft_core::LightColorSegment, groups: &LightColorGroups) {
    segment.groups = LightColorGroups {
        base_tone: groups.base_tone,
        vibrance_saturation: groups.vibrance_saturation,
        curves: groups.curves,
        split: groups.split,
        grading: groups.grading,
        texture: groups.texture,
    };
}

fn creative_patch_keys(patch: &lumicraft_core::CreativeStylePatch) -> Vec<&'static str> {
    use lumicraft_core::{
        COLOR_DUOTONE_KEY, COLOR_FILM_TONE_KEY, COLOR_GRADIENT_KEY, COLOR_MATCH_KEY,
        COLOR_SELECTIVE_KEY, COLOR_SPLIT_TONE_KEY,
    };
    let mut keys = Vec::new();
    if patch.reference_match.is_some() {
        keys.push(COLOR_MATCH_KEY);
    }
    if patch.gradient.is_some() {
        keys.push(COLOR_GRADIENT_KEY);
    }
    if patch.duotone.is_some() {
        keys.push(COLOR_DUOTONE_KEY);
    }
    if patch.selective.is_some() {
        keys.push(COLOR_SELECTIVE_KEY);
    }
    if patch.split_tone.is_some() {
        keys.push(COLOR_SPLIT_TONE_KEY);
    }
    if patch.film_tone.is_some() {
        keys.push(COLOR_FILM_TONE_KEY);
    }
    if patch.fade.is_some() {
        keys.push("style.fx.fade");
    }
    if patch.vignette.is_some() {
        keys.push("style.fx.vignette");
    }
    if patch.soft_focus.is_some() {
        keys.push("style.fx.softFocus");
    }
    if patch.glow_ext.is_some() {
        keys.push("style.fx.glow");
    }
    keys
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::field_reassign_with_default,
        clippy::manual_assert_eq,
        reason = "夹具按基线逐项构造，逐字段赋值比巨型初始化式更易读"
    )]

    use super::*;
    use crate::patch::{PATCH_FORMAT_VERSION_V4, PatchValue};
    use lumicraft_core::{ColorGrading, MonochromeMix, ParamKey};

    fn base_with_paused_split() -> EditDocument {
        let mut doc = EditDocument::baseline();
        doc.light_color = Some(lumicraft_core::LightColorSegment {
            groups: LightColorGroups {
                split: false,
                ..LightColorGroups::default()
            },
            ..lumicraft_core::LightColorSegment::default()
        });
        doc
    }

    #[test]
    fn scalar_default_marks_reset_and_missing_is_preserved() {
        let base = EditDocument::baseline();
        let patch = AdjustmentPatch {
            creative_style: None,
            format_version: crate::patch::PATCH_FORMAT_VERSION,
            entries: [("tone.contrast".to_string(), PatchValue::UseDefault)].into(),
            ..AdjustmentPatch::default_for_v4()
        };
        let outcome =
            merge_effective(&base, &patch, &base, SourceKind::Ordinary, (100, 100)).unwrap();
        assert_eq!(outcome.effects[0].kind, EffectKind::Reset);
        assert!(
            !outcome
                .document
                .global
                .contains(&ParamKey::new(lumicraft_core::Domain::Tone, "contrast"))
        );
    }

    #[test]
    fn paused_target_group_skips_band_and_keeps_value() {
        let base = base_with_paused_split();
        let mut light = LightColorPatchParts::default();
        light.band_red = Some(lumicraft_core::BandAdjust {
            hue_shift: 1,
            saturation: 2,
            lightness: 3,
        });
        let patch = AdjustmentPatch {
            creative_style: None,
            format_version: PATCH_FORMAT_VERSION_V4,
            light_color: Some(light),
            ..AdjustmentPatch::default_for_v4()
        };
        let outcome =
            merge_effective(&base, &patch, &base, SourceKind::Ordinary, (100, 100)).unwrap();
        assert_eq!(outcome.effects[0].kind, EffectKind::SkippedPaused);
        assert_eq!(outcome.effects[0].group, Some("split"));
        assert!(outcome.document.color_mix.red.is_neutral());
    }

    #[test]
    fn selecting_group_switch_restores_then_applies_value() {
        let base = base_with_paused_split();
        let mut light = LightColorPatchParts::default();
        light.band_red = Some(lumicraft_core::BandAdjust {
            hue_shift: 1,
            saturation: 2,
            lightness: 3,
        });
        light.groups = Some(LightColorGroups {
            split: true,
            ..LightColorGroups::default()
        });
        let patch = AdjustmentPatch {
            creative_style: None,
            format_version: PATCH_FORMAT_VERSION_V4,
            light_color: Some(light),
            ..AdjustmentPatch::default_for_v4()
        };
        let outcome =
            merge_effective(&base, &patch, &base, SourceKind::Ordinary, (100, 100)).unwrap();
        assert!(outcome.document.color_mix.red.hue_shift == 1);
        // 段恢复为全开后归一化为缺段（缺段即全开），或显式保留启用状态。
        assert!(
            outcome
                .document
                .light_color
                .as_ref()
                .is_none_or(|seg| seg.groups.split)
        );
    }

    #[test]
    fn monochrome_marks_preset_grading_inactive() {
        let base = EditDocument::baseline();
        let mut light = LightColorPatchParts::default();
        light.monochrome = Some(MonochromeMix {
            enabled: true,
            ..MonochromeMix::default()
        });
        light.grading = Some(ColorGrading {
            total: lumicraft_core::GradeBand {
                saturation: 10,
                ..Default::default()
            },
            ..ColorGrading::default()
        });
        let patch = AdjustmentPatch {
            creative_style: None,
            format_version: PATCH_FORMAT_VERSION_V4,
            light_color: Some(light),
            ..AdjustmentPatch::default_for_v4()
        };
        let outcome =
            merge_effective(&base, &patch, &base, SourceKind::Ordinary, (100, 100)).unwrap();
        assert!(
            outcome
                .effects
                .iter()
                .any(|e| e.kind == EffectKind::InactiveByMono)
        );
    }

    #[test]
    fn v317_sync_preset_merge_keeps_target_refine() {
        use lumicraft_core::{BrushFootprint, LiquifyKind, Point, RefineSegment};
        let mut target = EditDocument::baseline();
        let mut seg = RefineSegment::default();
        let brush = BrushFootprint {
            center: Point::new(8.0, 8.0),
            axis_u: [3.0, 0.0],
            axis_v: [0.0, 3.0],
        };
        seg.liquify.strokes.push(lumicraft_core::RefineStroke {
            id: "target-s1".to_string(),
            kind: LiquifyKind::Push,
            anchors: vec![Point::new(6.0, 8.0), Point::new(10.0, 8.0)],
            deltas: vec![[0.5, 0.0]],
            brushes: vec![brush.clone(), brush],
            softness: 0.5,
            strength: 1.0,
            freeze_ref: 0,
            disabled: false,
        });
        target = target.with_refine(Some(seg));

        // 参考照片带自己的形变，但同步/预设只带标量；覆盖目标后目标形变仍在。
        let source = EditDocument::baseline().with_refine(Some({
            let mut s = RefineSegment::default();
            s.liquify.strokes.push(lumicraft_core::RefineStroke {
                id: "source-s1".to_string(),
                ..target.refine.as_ref().unwrap().liquify.strokes[0].clone()
            });
            s
        }));
        let patch = AdjustmentPatch::v1(
            [(
                "exposure.ev".to_string(),
                PatchValue::Set(lumicraft_core::ParamValue::F32(1.0)),
            )]
            .into(),
        );
        let outcome =
            merge_effective(&target, &patch, &source, SourceKind::Ordinary, (100, 100)).unwrap();
        let kept = outcome.document.refine.as_ref().unwrap();
        assert_eq!(
            kept.liquify.strokes[0].id, "target-s1",
            "目标形变不被参考覆盖"
        );
    }

    #[test]
    fn v312_sync_preset_merge_keeps_target_sampled_repairs() {
        use lumicraft_core::{
            GradientEnd, RepairKind, RepairShape, SAMPLED_REPAIR_OPERATOR_VERSION,
            SAMPLED_REPAIR_SEGMENT_VERSION, SampledRepair, SampledRepairSegment, SourceMode,
        };
        let target = EditDocument::baseline().with_sampled_repairs(Some(SampledRepairSegment {
            version: SAMPLED_REPAIR_SEGMENT_VERSION,
            items: vec![lumicraft_core::RepairEntry::Sampled(SampledRepair {
                id: 3,
                kind: RepairKind::Point,
                enabled: true,
                strength: 1.0,
                algorithm_version: SAMPLED_REPAIR_OPERATOR_VERSION,
                target: RepairShape::Circle {
                    center: GradientEnd { x: 10.5, y: 10.5 },
                    radius: 8.0,
                    feather: 0.4,
                },
                target_refine: lumicraft_core::CoverageRefine::default(),
                protection: None,
                boundary: None,
                protection_cover: None,
                donor_cover: None,
                target_anchor: GradientEnd { x: 10.5, y: 10.5 },
                source_anchor: GradientEnd { x: 30.5, y: 10.5 },
                source_mode: SourceMode::Manual,
                range_refs: Vec::new(),
            })],
        }));
        let patch = AdjustmentPatch::v1(
            [(
                "tone.contrast".to_string(),
                PatchValue::Set(lumicraft_core::ParamValue::F32(1.0)),
            )]
            .into(),
        );
        let outcome =
            merge_effective(&target, &patch, &target, SourceKind::Ordinary, (100, 100)).unwrap();
        assert_eq!(
            outcome.document.sampled_repairs, target.sampled_repairs,
            "同步/预设不得复制或清除本张照片的取样修复"
        );
    }
}

#[cfg(test)]
mod v322_tests {
    use super::*;
    use lumicraft_core::{
        LayerBlendMode, LayerComposition, LayerKind, LayerNode, NodeTransform, PhotoSource,
    };

    fn tree_with_photo(name: &str) -> LayerComposition {
        let mut tree = LayerComposition::new();
        tree.root.children.push(LayerNode {
            id: 2,
            name: name.into(),
            kind: LayerKind::Photo(PhotoSource::CurrentPhoto {
                instance: false,
                subject_cutout: false,
            }),
            visible: true,
            locked: false,
            opacity: 100,
            blend: LayerBlendMode::Normal,
            transform: NodeTransform::default(),
            mask: None,
            shadow: None,
            clip_to: None,
            background_for: None,
            children: Vec::new(),
        });
        tree
    }

    #[test]
    fn v322_merge_keeps_target_tree_and_excludes_source_tree() {
        let mut target =
            EditDocument::baseline().with_layer_composition(Some(tree_with_photo("target")));
        let source =
            EditDocument::baseline().with_layer_composition(Some(tree_with_photo("source")));
        // 同步只传曝光参数，不带树。
        let patch = AdjustmentPatch::v1(
            [(
                "exposure.ev".to_string(),
                PatchValue::Set(lumicraft_core::ParamValue::F32(0.5)),
            )]
            .into(),
        );
        let outcome =
            merge_effective(&target, &patch, &source, SourceKind::Ordinary, (100, 100)).unwrap();
        let kept = outcome.document.layer_composition.as_ref().unwrap();
        assert_eq!(
            kept.root.children[0].name, "target",
            "目标图层树不被参考覆盖"
        );
        // 曝光仍可复用。
        assert!(
            outcome
                .document
                .global
                .get(&lumicraft_core::ParamKey::new(
                    lumicraft_core::Domain::Exposure,
                    "ev"
                ))
                .is_some()
        );
        target
            .global
            .insert(
                &lumicraft_core::ParamKey::new(lumicraft_core::Domain::Exposure, "ev"),
                lumicraft_core::ParamValue::F32(0.5),
                SourceKind::Ordinary,
            )
            .unwrap();
        assert_eq!(outcome.document.global, target.global);
    }

    #[test]
    fn v322_tree_positioned_edits_signal() {
        assert!(!tree_with_photo("x").has_positioned_edits());
        let mut with_mask = tree_with_photo("x");
        with_mask.root.children[0].mask = Some(lumicraft_core::LayerMaskRef {
            object_id: "o".into(),
            content_id: "c".into(),
            enabled: true,
            inset: 0,
            smooth: 0,
            feather: 0,
            defringe: false,
            detached_transform: None,
        });
        assert!(with_mask.has_positioned_edits(), "定位蒙版随畸变错位");
    }
}
