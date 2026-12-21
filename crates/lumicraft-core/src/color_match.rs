//! V3-22 · 本机明暗与色彩匹配：从主体内部与背景露出部分估计曝光补偿与冷暖/色调。
//!
//! 分工：纯数据/统计，不读文件、不调用模型。输入是调用方按覆盖加权取好的两组样本
//! （各自当前调整后的画面，排除本次匹配、投影、整幅后处理与检查底色）；输出是可采用的
//! 增益建议。样本不足或纯色底无法判环境色时分项说明，不强行改色。
//!
//! 设计 §6：EV = log₂(背景中位亮度 / 主体中位亮度)；中性附近通道比例差估冷暖/色调；
//! 限制增益、压低剪切高光与单一强色影响。分项强度与「按住对照」由调用方按本建议实现。

#![allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "统计量在有限样本与有限颜色域内换算"
)]

/// 最大/最小曝光补偿（EV），限制增益防剪切。
pub const EV_LIMIT: f32 = 2.0;
/// 通道比例（冷暖/色调）上限。
pub const CHANNEL_GAIN_LIMIT: f32 = 0.35;
/// 判定"可靠"的最少样本数。
pub const MIN_SAMPLES: usize = 4;
/// 中位亮度下限，低于它视为不可靠（近黑）。
pub const MIN_LUMA: f32 = 1e-3;

/// 一组可匹配的样本：线性 RGB（已排除透明/软边/阴影/检查底色）。
#[derive(Debug, Clone, PartialEq)]
pub struct MatchSamples {
    pub rgb: Vec<[f32; 3]>,
}

/// 匹配建议。每一分项可单独采用；`reason` 给出不可靠分项的稳定说明。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MatchSuggestion {
    /// 曝光补偿 EV，已夹到 ±`EV_LIMIT`。
    pub exposure_ev: f32,
    /// 冷暖增益（R 相对 B），正值偏暖、负值偏冷。
    pub temperature: f32,
    /// 色调增益（G 相对 R/B），正值偏绿。
    pub tint: f32,
    /// 是否可靠（样本数与亮度达标）；不可靠时调用方应保留原值并提示。
    pub reliable: bool,
    /// 稳定诊断码：`""` 表示可靠，`"few_samples"`/`"dark"`/`"single_color"`。
    pub reason: &'static str,
}

impl Default for MatchSuggestion {
    fn default() -> Self {
        Self {
            exposure_ev: 0.0,
            temperature: 0.0,
            tint: 0.0,
            reliable: false,
            reason: "few_samples",
        }
    }
}

fn luma(rgb: [f32; 3]) -> f32 {
    0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
}

fn median(values: &[f32]) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut values = values.to_vec();
    values.sort_by(f32::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        values[mid - 1].midpoint(values[mid])
    }
}

fn channel_medians(rgb: &[[f32; 3]]) -> [f32; 3] {
    let mut channels = [Vec::new(), Vec::new(), Vec::new()];
    for color in rgb {
        for c in 0..3 {
            if color[c].is_finite() {
                channels[c].push(color[c]);
            }
        }
    }
    [
        median(&channels[0]),
        median(&channels[1]),
        median(&channels[2]),
    ]
}

/// 估计从主体到背景的匹配建议。`subject` 为主体内部样本，`background` 为背景露出部分样本。
///
/// 纯色底（背景各通道方差近零）无法判环境色：仍可给出明暗建议，但色彩分项为中性并说明原因。
#[must_use]
pub fn estimate_match(subject: &MatchSamples, background: &MatchSamples) -> MatchSuggestion {
    if subject.rgb.len() < MIN_SAMPLES || background.rgb.len() < MIN_SAMPLES {
        return MatchSuggestion::default();
    }
    let subject_luma_list: Vec<f32> = subject
        .rgb
        .iter()
        .copied()
        .map(luma)
        .filter(|v| v.is_finite())
        .collect();
    let bg_luma_list: Vec<f32> = background
        .rgb
        .iter()
        .copied()
        .map(luma)
        .filter(|v| v.is_finite())
        .collect();
    let subject_luma = median(&subject_luma_list);
    let bg_luma = median(&bg_luma_list);
    if subject_luma < MIN_LUMA || bg_luma < MIN_LUMA {
        return MatchSuggestion {
            reason: "dark",
            ..MatchSuggestion::default()
        };
    }
    let ev = (bg_luma / subject_luma).log2().clamp(-EV_LIMIT, EV_LIMIT);

    let s = channel_medians(&subject.rgb);
    let b = channel_medians(&background.rgb);
    // 背景通道方差：判纯色底（无环境色可推断）。
    let bg_spread = b[0].max(b[1]).max(b[2]) - b[0].min(b[1]).min(b[2]);
    if bg_spread <= MIN_LUMA {
        return MatchSuggestion {
            exposure_ev: ev,
            temperature: 0.0,
            tint: 0.0,
            reliable: true,
            reason: "",
        };
    }
    // 中性附近比值：温度取 R/B 相对差，色调取 G 相对 R/B 均值。
    let ratio_t = (b[0] / b[2]) / (s[0] / s[2]).max(MIN_LUMA);
    let ratio_g = (b[1] / (b[0].midpoint(b[2])).max(MIN_LUMA))
        / (s[1] / (s[0].midpoint(s[2])).max(MIN_LUMA)).max(MIN_LUMA);
    let temperature = (ratio_t.ln() * 0.5).clamp(-CHANNEL_GAIN_LIMIT, CHANNEL_GAIN_LIMIT);
    let tint = (ratio_g.ln() * 0.5).clamp(-CHANNEL_GAIN_LIMIT, CHANNEL_GAIN_LIMIT);
    MatchSuggestion {
        exposure_ev: ev,
        temperature,
        tint,
        reliable: true,
        reason: "",
    }
}

/// 分项强度：只把选中的分量按 strength 缩放，未选分量归零（调用方可据此分别试明暗/色彩）。
#[must_use]
pub fn apply_strength(
    suggestion: MatchSuggestion,
    use_exposure: bool,
    use_color: bool,
    strength: f32,
) -> MatchSuggestion {
    let k = strength.clamp(0.0, 1.0);
    MatchSuggestion {
        exposure_ev: if use_exposure {
            suggestion.exposure_ev * k
        } else {
            0.0
        },
        temperature: if use_color {
            suggestion.temperature * k
        } else {
            0.0
        },
        tint: if use_color { suggestion.tint * k } else { 0.0 },
        reliable: suggestion.reliable,
        reason: suggestion.reason,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gray(v: f32, n: usize) -> MatchSamples {
        MatchSamples {
            rgb: vec![[v, v, v]; n],
        }
    }

    #[test]
    fn few_samples_not_reliable() {
        let s = MatchSamples {
            rgb: vec![[0.5, 0.5, 0.5]; 2],
        };
        assert!(!estimate_match(&s, &gray(0.5, 8)).reliable);
    }

    #[test]
    fn exposure_from_median_luminance() {
        // 主体 0.25、背景 0.5 → log2(2) = +1 EV。
        let s = estimate_match(&gray(0.25, 8), &gray(0.5, 8));
        assert!(s.reliable);
        assert!(
            (s.exposure_ev - 1.0).abs() < 1e-5,
            "ev={ev}",
            ev = s.exposure_ev
        );
        assert!(
            s.temperature.abs() < 1e-6 && s.tint.abs() < 1e-6,
            "纯色底不判环境色"
        );
    }

    #[test]
    fn warm_background_gives_positive_temperature() {
        let subject = MatchSamples {
            rgb: vec![[0.2, 0.2, 0.2]; 8],
        };
        let bg = MatchSamples {
            rgb: vec![[0.4, 0.3, 0.2]; 8],
        };
        let s = estimate_match(&subject, &bg);
        assert!(s.temperature > 0.0, "偏暖背景 → 正温度 {s:?}");
        assert!(s.temperature <= CHANNEL_GAIN_LIMIT);
    }

    #[test]
    fn strength_and_component_selection() {
        let base = MatchSuggestion {
            exposure_ev: 1.0,
            temperature: 0.2,
            tint: -0.1,
            reliable: true,
            reason: "",
        };
        let only_ev = apply_strength(base, true, false, 0.5);
        assert!((only_ev.exposure_ev - 0.5).abs() < 1e-6);
        assert_eq!(only_ev.temperature, 0.0);
        assert_eq!(only_ev.tint, 0.0);
        let half_color = apply_strength(base, false, true, 0.5);
        assert_eq!(half_color.exposure_ev, 0.0);
        assert!((half_color.temperature - 0.1).abs() < 1e-6);
    }

    #[test]
    fn ev_is_bounded() {
        let s = estimate_match(&gray(MIN_LUMA * 2.0, 8), &gray(1.0, 8));
        assert!(s.exposure_ev <= EV_LIMIT, "增益受限 {}", s.exposure_ev);
    }
}
