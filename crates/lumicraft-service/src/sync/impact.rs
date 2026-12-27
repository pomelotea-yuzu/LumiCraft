//! V4-10/6 · 同步逐项影响：用实际合并前后的目标文档差异生成新增、替换、复位、保留与不适用原因。
//!
//! 状态来自真实内容差异而非"尝试应用"：同值项为保留，依赖不满足或未捕获的项为不适用。

use std::collections::BTreeSet;

use lumicraft_core::{
    BandAdjust, C05_KEYS, COLOR_DUOTONE_KEY, COLOR_FILM_TONE_KEY, COLOR_GRADIENT_KEY,
    COLOR_MATCH_KEY, COLOR_SELECTIVE_KEY, COLOR_SPLIT_TONE_KEY, CREATIVE_STYLE_SELECT_KEYS,
    ColorGrading, CreativeStylePatch, CreativeStyleSegment, CustomSplit, EditDocument,
    FILM_SELECT_KEYS, FilmStyle, LightColorGroupKind as G, MonochromeMix, ParamValue, ToneCurve,
    light_color_keys as LCK, spec_for_str,
};
use serde_json::Value;

use super::SyncJob;
use crate::patch::LUT_PATCH_KEY;
use crate::style_preflight::{EffectKind, EffectRow};
use crate::sync_segments::SegmentSkip;

/// 同步预览中的一项影响结论。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncImpactItem {
    pub key: String,
    /// add / replace / reset / keep / skip
    pub status: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

impl SyncImpactItem {
    fn skip(key: &str, reason: &'static str) -> Self {
        Self {
            key: key.to_string(),
            status: "skip",
            reason: Some(reason),
        }
    }

    fn from_compare(key: &str, before: &Value, after: &Value, baseline: &Value) -> Self {
        let status = if before == after {
            "keep"
        } else if after == baseline {
            "reset"
        } else if before == baseline {
            "add"
        } else {
            "replace"
        };
        Self {
            key: key.to_string(),
            status,
            reason: None,
        }
    }
}

/// V4-13：LUT 影响比较同时覆盖旧单槽与有序栈（任意变化都算替换/新增/保持）。
fn lut_value(document: &EditDocument) -> Value {
    if document.local_lut.is_none() && document.lut_stack.is_none() {
        return Value::Null;
    }
    serde_json::json!({
        "legacy": document.local_lut,
        "stack": document.lut_stack,
    })
}

fn to_value<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

fn opt_value<T: serde::Serialize>(value: Option<&T>) -> Value {
    value.map_or(Value::Null, to_value)
}

fn curve_value(curve: Option<&ToneCurve>) -> Value {
    opt_value(curve.filter(|curve| !curve.is_identity()))
}

fn band_value(adjust: BandAdjust) -> Value {
    if adjust.is_neutral() {
        Value::Null
    } else {
        to_value(&adjust)
    }
}

fn neutral_value<T: serde::Serialize>(value: Option<&T>, neutral: fn(&T) -> bool) -> Value {
    value.map_or(Value::Null, |item| {
        if neutral(item) {
            Value::Null
        } else {
            to_value(item)
        }
    })
}

fn is_group_switch(key: &str) -> bool {
    matches!(
        key,
        LCK::GROUP_BASE_TONE
            | LCK::GROUP_VIBRANCE
            | LCK::GROUP_CURVES
            | LCK::GROUP_SPLIT
            | LCK::GROUP_GRADING
            | LCK::GROUP_TEXTURE
    )
}

fn light_value(doc: &EditDocument, key: &str) -> Value {
    let segment = doc.light_color.clone().unwrap_or_default();
    match key {
        LCK::LUMA_CURVE => curve_value(segment.luma_curve.as_ref()),
        LCK::CURVE_RGB => curve_value(doc.curves.rgb.as_ref()),
        LCK::CURVE_RED => curve_value(doc.curves.red.as_ref()),
        LCK::CURVE_GREEN => curve_value(doc.curves.green.as_ref()),
        LCK::CURVE_BLUE => curve_value(doc.curves.blue.as_ref()),
        LCK::BAND_RED => band_value(doc.color_mix.red),
        LCK::BAND_ORANGE => band_value(doc.color_mix.orange),
        LCK::BAND_YELLOW => band_value(doc.color_mix.yellow),
        LCK::BAND_GREEN => band_value(doc.color_mix.green),
        LCK::BAND_CYAN => band_value(doc.color_mix.cyan),
        LCK::BAND_BLUE => band_value(doc.color_mix.blue),
        LCK::BAND_PURPLE => band_value(doc.color_mix.purple),
        LCK::BAND_MAGENTA => band_value(doc.color_mix.magenta),
        LCK::SPLIT => neutral_value(segment.split.as_ref(), CustomSplit::is_neutral),
        LCK::GRADING => neutral_value(segment.grading.as_ref(), ColorGrading::is_neutral),
        LCK::MONOCHROME => neutral_value(segment.monochrome.as_ref(), MonochromeMix::is_neutral),
        LCK::GROUP_BASE_TONE => Value::Bool(segment.groups.enabled(G::BaseTone)),
        LCK::GROUP_VIBRANCE => Value::Bool(segment.groups.enabled(G::VibranceSaturation)),
        LCK::GROUP_CURVES => Value::Bool(segment.groups.enabled(G::Curves)),
        LCK::GROUP_SPLIT => Value::Bool(segment.groups.enabled(G::Split)),
        LCK::GROUP_GRADING => Value::Bool(segment.groups.enabled(G::Grading)),
        LCK::GROUP_TEXTURE => Value::Bool(segment.groups.enabled(G::Texture)),
        _ => Value::Null,
    }
}

fn light_baseline(key: &str) -> Value {
    if is_group_switch(key) {
        Value::Bool(true)
    } else {
        Value::Null
    }
}

fn source_group_paused(source: &EditDocument, key: &str) -> bool {
    if is_group_switch(key) {
        return false;
    }
    let Some(group) = LCK::group_of(key) else {
        return false;
    };
    let kind = match group {
        "curves" => G::Curves,
        "split" => G::Split,
        "grading" => G::Grading,
        _ => return false,
    };
    let segment = source.light_color.clone().unwrap_or_default();
    !segment.groups.enabled(kind)
}

fn film_value(doc: &EditDocument, key: &str) -> Value {
    let style = doc.film_style.unwrap_or_else(FilmStyle::initial);
    let initial = FilmStyle::initial();
    match (style.component(key), initial.component(key)) {
        (Some(current), Some(base)) if current != base => to_value(&current),
        _ => Value::Null,
    }
}

fn creative_snapshot(segment: Option<&CreativeStyleSegment>, key: &str) -> Value {
    let Some(segment) = segment else {
        return Value::Null;
    };
    let color = segment.color.as_ref();
    let effects = segment.effects.as_ref();
    match key {
        COLOR_MATCH_KEY => opt_value(color.and_then(|c| c.reference_match.as_ref())),
        COLOR_GRADIENT_KEY => opt_value(color.and_then(|c| c.gradient.as_ref())),
        COLOR_DUOTONE_KEY => opt_value(color.and_then(|c| c.duotone.as_ref())),
        COLOR_SELECTIVE_KEY => opt_value(color.and_then(|c| c.selective.as_ref())),
        COLOR_SPLIT_TONE_KEY => opt_value(color.and_then(|c| c.split_tone.as_ref())),
        COLOR_FILM_TONE_KEY => opt_value(color.and_then(|c| c.film_tone.as_ref())),
        "style.fx.fade" => opt_value(effects.and_then(|e| e.fade.as_ref())),
        "style.fx.vignette" => opt_value(effects.and_then(|e| e.vignette.as_ref())),
        "style.fx.spot" => opt_value(effects.and_then(|e| e.spot.as_ref())),
        "style.fx.leak" => opt_value(effects.and_then(|e| e.leak.as_ref())),
        "style.fx.softFocus" => opt_value(effects.and_then(|e| e.soft_focus.as_ref())),
        "style.fx.glow" => opt_value(effects.and_then(|e| e.glow_ext.as_ref())),
        _ => Value::Null,
    }
}

fn creative_in_patch(patch: Option<&CreativeStylePatch>, key: &str) -> bool {
    let Some(patch) = patch else {
        return false;
    };
    match key {
        COLOR_MATCH_KEY => patch.reference_match.is_some(),
        COLOR_GRADIENT_KEY => patch.gradient.is_some(),
        COLOR_DUOTONE_KEY => patch.duotone.is_some(),
        COLOR_SELECTIVE_KEY => patch.selective.is_some(),
        COLOR_SPLIT_TONE_KEY => patch.split_tone.is_some(),
        COLOR_FILM_TONE_KEY => patch.film_tone.is_some(),
        "style.fx.fade" => patch.fade.is_some(),
        "style.fx.vignette" => patch.vignette.is_some(),
        "style.fx.softFocus" => patch.soft_focus.is_some(),
        "style.fx.glow" => patch.glow_ext.is_some(),
        _ => false,
    }
}

fn creative_skip_reason(source: &EditDocument, key: &str) -> &'static str {
    let Some(segment) = source.creative_style.as_ref() else {
        return "sync.item_unavailable";
    };
    let protected = key == COLOR_MATCH_KEY
        && segment
            .color
            .as_ref()
            .and_then(|color| color.reference_match.as_ref())
            .is_some_and(|matching| !matching.protect_skin_range_id.is_empty());
    if protected {
        return "style.protected";
    }
    if CreativeStylePatch::capture(Some(segment), &[key.to_string()]).is_some() {
        return "sync.item_unavailable";
    }
    if key == "style.fx.spot" || key == "style.fx.leak" {
        "style.positioned"
    } else {
        "style.scoped"
    }
}

fn raw_manual_value(doc: &EditDocument) -> Value {
    match doc.raw_develop.as_ref() {
        Some(raw)
            if raw.overrides != lumicraft_core::RawOverrides::default()
                || raw.lens != lumicraft_core::LensManuals::default() =>
        {
            to_value(&(&raw.overrides, &raw.lens))
        }
        _ => Value::Null,
    }
}

fn geometry_value(doc: &EditDocument) -> Value {
    let neutral = doc.framing.quarter_turns.is_multiple_of(4)
        && doc.framing.angle_tenths == 0
        && doc.crop.is_none()
        && doc
            .frame_extras
            .as_ref()
            .is_none_or(lumicraft_core::FrameExtras::is_neutral);
    if neutral {
        Value::Null
    } else {
        to_value(&(doc.framing, doc.crop, doc.frame_extras.as_ref()))
    }
}

fn segment_skip_reason(skips: &[SegmentSkip], raw_develop: bool) -> Option<&'static str> {
    for skip in skips {
        match (raw_develop, skip) {
            (true, SegmentSkip::RawNoManual) => return Some("raw.no_manual"),
            (true, SegmentSkip::RawTargetNotRaw) => return Some("segment.raw_target_not_raw"),
            (false, SegmentSkip::GeometryNeutral) => return Some("geometry.neutral"),
            (false, SegmentSkip::GridMismatch) => return Some("geometry.grid_mismatch"),
            _ => {}
        }
    }
    None
}

fn scalar_status(before: f32, after: f32, default: f32) -> &'static str {
    let close = |a: f32, b: f32| (a - b).abs() <= 1e-5;
    if close(before, after) {
        "keep"
    } else if close(after, default) {
        "reset"
    } else if close(before, default) {
        "add"
    } else {
        "replace"
    }
}

fn scalar_value(doc: &EditDocument, key: &str) -> Option<f32> {
    let spec = spec_for_str(key)?;
    Some(
        doc.global
            .get(&spec.key)
            .and_then(ParamValue::as_f32)
            .unwrap_or(spec.default),
    )
}

fn skip_impact(
    key: &str,
    job: &SyncJob,
    effects: &[EffectRow],
    segment_skips: &[SegmentSkip],
) -> Option<SyncImpactItem> {
    if let Some(row) = effects.iter().find(|row| row.key == key) {
        match row.kind {
            EffectKind::SkippedPaused => {
                let reason = if key == LUT_PATCH_KEY {
                    "style.lut_masked"
                } else {
                    "light.group_paused"
                };
                return Some(SyncImpactItem::skip(key, reason));
            }
            EffectKind::InactiveByMono => {
                return Some(SyncImpactItem::skip(key, "light.inactive_by_mono"));
            }
            _ => {}
        }
    }
    if key == "segment.raw_develop" {
        return segment_skip_reason(segment_skips, true)
            .map(|reason| SyncImpactItem::skip(key, reason));
    }
    if key == "segment.geometry" {
        return segment_skip_reason(segment_skips, false)
            .map(|reason| SyncImpactItem::skip(key, reason));
    }
    if CREATIVE_STYLE_SELECT_KEYS.contains(&key)
        && !creative_in_patch(job.patch.creative_style.as_ref(), key)
    {
        return Some(SyncImpactItem::skip(
            key,
            creative_skip_reason(&job.source_confirmed, key),
        ));
    }
    if LCK::ALL.contains(&key) && source_group_paused(&job.source_confirmed, key) {
        return Some(SyncImpactItem::skip(key, "light.group_paused"));
    }
    None
}

fn compare_impact(
    key: &str,
    before: &EditDocument,
    after: &EditDocument,
) -> Option<SyncImpactItem> {
    if key == LUT_PATCH_KEY {
        return Some(SyncImpactItem::from_compare(
            key,
            &lut_value(before),
            &lut_value(after),
            &Value::Null,
        ));
    }
    if key == "segment.raw_develop" {
        return Some(SyncImpactItem::from_compare(
            key,
            &raw_manual_value(before),
            &raw_manual_value(after),
            &Value::Null,
        ));
    }
    if key == "segment.geometry" {
        return Some(SyncImpactItem::from_compare(
            key,
            &geometry_value(before),
            &geometry_value(after),
            &Value::Null,
        ));
    }
    if CREATIVE_STYLE_SELECT_KEYS.contains(&key) {
        return Some(SyncImpactItem::from_compare(
            key,
            &creative_snapshot(before.creative_style.as_ref(), key),
            &creative_snapshot(after.creative_style.as_ref(), key),
            &Value::Null,
        ));
    }
    if FILM_SELECT_KEYS.contains(&key) {
        return Some(SyncImpactItem::from_compare(
            key,
            &film_value(before, key),
            &film_value(after, key),
            &Value::Null,
        ));
    }
    if LCK::ALL.contains(&key) {
        return Some(SyncImpactItem::from_compare(
            key,
            &light_value(before, key),
            &light_value(after, key),
            &light_baseline(key),
        ));
    }
    if C05_KEYS.contains(&key)
        && let (Some(spec), Some(before_value), Some(after_value)) = (
            spec_for_str(key),
            scalar_value(before, key),
            scalar_value(after, key),
        )
    {
        return Some(SyncImpactItem {
            key: key.to_string(),
            status: scalar_status(before_value, after_value, spec.default),
            reason: None,
        });
    }
    None
}

/// 按请求选中的项目顺序生成影响清单；调用方传入同一份合并结果与跳过摘要。
pub(super) fn sync_impact(
    job: &SyncJob,
    before: &EditDocument,
    after: &EditDocument,
    effects: &[EffectRow],
    segment_skips: &[SegmentSkip],
) -> Vec<SyncImpactItem> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for key in &job.impact_keys {
        if !seen.insert(key.as_str()) {
            continue;
        }
        let item = skip_impact(key, job, effects, segment_skips)
            .or_else(|| compare_impact(key, before, after))
            .unwrap_or_else(|| SyncImpactItem::skip(key, "sync.item_unavailable"));
        out.push(item);
    }
    out
}
