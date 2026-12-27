//! V3-09 · 显影预设的字段转换与兼容性报告（design §2）。
//!
//! io 层只识别文件与原始键值，这里按源键 + 处理版本解释：
//! - 直接兼容：`Exposure2012` → `exposure.ev`（同单位 EV）；
//! - 近似：Lightroom 的 `−100…100` 量表以除以 100 对应本机同名 −1…1 量，标近似；
//! - 无法转换：绝对白平衡、异义旧字段、相机配置、曲线、分色、蒙版、镜头、越界值，逐项给原因。
//!
//! 无或未知 `ProcessVersion` 时，只允许双边样本都核实过同量程同含义的 `Vibrance`、
//! `Saturation`；其余项报"处理版本无法确认"。转换结果冻结在报告里，不随应用升级改写。

// 显影字段转换是逐键规则表：量程归一化集中在一处，按项分支与数值换算天然较长。
#![allow(
    clippy::too_many_lines,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::map_unwrap_or,
    reason = "逐字段兼容性规则表集中处理，f64→f32 写入核心规格前已做范围校验"
)]

use std::collections::BTreeMap;

use lumicraft_core::ParamValue;
use lumicraft_io::develop_preset::DevelopPreset;

use crate::patch::{AdjustmentPatch, PatchValue};

/// 一项的转换归类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compatibility {
    /// 相同调整意图与单位，直接用。
    Direct,
    /// 意图相同但响应/阶段不同，近似还原。
    Approximate,
    /// 无法转换，逐项给原因。
    Unsupported,
}

impl Compatibility {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Approximate => "approximate",
            Self::Unsupported => "unsupported",
        }
    }
}

/// 一个源字段的转换结论。稳定码不携带用户数值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldReport {
    pub source_key: String,
    pub compatibility: Compatibility,
    /// 直接/近似项对应的本机 key；无法转换项为 `None`。
    pub target_key: Option<String>,
    /// 无法转换或降级的稳定原因码；可直接项为 `None`。
    pub reason: Option<&'static str>,
    /// 近似项默认不勾选；直接项默认勾选。
    pub selected_by_default: bool,
}

/// 一份显影预设的转换结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ConvertedPreset {
    pub title: String,
    pub source_format: &'static str,
    pub reports: Vec<FieldReport>,
    /// 只含可直接转换项的补丁；近似项需用户勾选后单独投影。
    pub direct_patch: AdjustmentPatch,
    /// 全部可用项（直接 + 近似）的补丁，供用户勾选投影。
    pub full_patch: AdjustmentPatch,
    /// 规则版本；冻结在报告里，升级不改已导入结果。
    pub rule_version: u32,
}

/// 转换规则版本。规则变化要递增，旧导入保留原结果。
pub const CONVERSION_RULE_VERSION: u32 = 1;

fn unsupported(reason: &'static str) -> FieldReport {
    FieldReport {
        source_key: String::new(),
        compatibility: Compatibility::Unsupported,
        target_key: None,
        reason: Some(reason),
        selected_by_default: false,
    }
}

// 近似映射：源键 → 本机 key。Lightroom −100..100 除以 100 → −1..1。
const APPROX: [(&str, &str); 10] = [
    ("Contrast2012", "tone.contrast"),
    ("Highlights2012", "tone.highlights"),
    ("Shadows2012", "tone.shadows"),
    ("Whites2012", "tone.whites"),
    ("Blacks2012", "tone.blacks"),
    ("Clarity2012", "detail.clarity"),
    ("Vibrance", "color.vibrance"),
    ("Saturation", "color.saturation"),
    ("Texture", "detail.texture"),
    ("Dehaze", "detail.dehaze"),
];

// 无处理版本时也允许的两项（双边样本核实同量程同含义）。
const VERSION_FREE: [&str; 2] = ["Vibrance", "Saturation"];

// 明确无法转换的源键类别 → 稳定原因。
fn unsupported_reason(key: &str) -> &'static str {
    match key {
        "WhiteBalance" | "Temperature" | "Tint" | "Temperature2012" | "Tint2012" => {
            "convert.absolute_white_balance"
        }
        "CameraProfile" | "Look" | "Look2012" => "convert.camera_profile",
        "ToneCurve" | "ToneCurvePV2012" | "ToneCurveRed" | "ToneCurveGreen" | "ToneCurveBlue" => {
            "convert.curve"
        }
        "HueAdjustmentHue" | "HueAdjustmentSaturation" | "HueAdjustmentLuminance" => {
            "convert.split_toning"
        }
        "LensManualDistortionAmount" | "VignetteAmount" | "Defringe" | "ChromaticAberrationR" => {
            "convert.lens"
        }
        "Mask" | "Clarity2012Mask" => "convert.mask",
        _ => "convert.unknown_field",
    }
}

/// 把一份已识别的显影预设转换为本机补丁与逐项报告。
///
/// 无论能否转换都不吞字段：每个源键都在 `reports` 里占一行。无法识别用途的键按
/// "未知字段"报告，不猜测、不截断成合法值。
#[must_use]
pub fn convert(preset: &DevelopPreset) -> ConvertedPreset {
    let pv = preset.process_version.clone();
    let has_version = pv.as_ref().is_some_and(|v| v.parse::<f32>().is_ok());
    let mut reports = Vec::new();
    let mut direct_entries = BTreeMap::new();
    let mut full_entries = BTreeMap::new();

    for (key, value) in &preset.settings {
        let mut report = match key.as_str() {
            "Exposure2012" => {
                if has_version {
                    FieldReport {
                        source_key: key.clone(),
                        compatibility: Compatibility::Direct,
                        target_key: Some("exposure.ev".to_string()),
                        reason: None,
                        selected_by_default: true,
                    }
                } else {
                    // 无/未知处理版本下 Exposure2012 的含义未经双边核实，整项拒绝。
                    FieldReport {
                        source_key: key.clone(),
                        compatibility: Compatibility::Unsupported,
                        target_key: None,
                        reason: Some("convert.process_version_unknown"),
                        selected_by_default: false,
                    }
                }
            }
            source if APPROX.iter().any(|(s, _)| *s == source) => {
                let target = APPROX
                    .iter()
                    .find(|(s, _)| *s == source)
                    .map_or("", |(_, t)| *t);
                let version_ok = has_version || VERSION_FREE.contains(&source);
                if version_ok {
                    FieldReport {
                        source_key: key.clone(),
                        compatibility: Compatibility::Approximate,
                        target_key: Some(target.to_string()),
                        reason: Some("convert.approximate_response"),
                        selected_by_default: false,
                    }
                } else {
                    FieldReport {
                        source_key: key.clone(),
                        compatibility: Compatibility::Unsupported,
                        target_key: None,
                        reason: Some("convert.process_version_unknown"),
                        selected_by_default: false,
                    }
                }
            }
            // 预设身份与处理版本属于元信息，不作为调整项报告（V4-13：避免误报部分兼容）。
            "ProcessVersion" | "PresetType" | "UUID" => continue,
            source => unsupported(unsupported_reason(source)),
        };
        if report.source_key.is_empty() {
            report.source_key.clone_from(key);
        }

        // 数值转换：只有数值字面量可写补丁；文本字面量一律无法转换。
        let Some(number) = value.as_f64() else {
            if report.compatibility != Compatibility::Unsupported {
                report.compatibility = Compatibility::Unsupported;
                report.target_key = None;
                report.reason = Some("convert.non_numeric");
                report.selected_by_default = false;
            }
            reports.push(report);
            continue;
        };
        if !number.is_finite() || number.abs() > 1_000_000.0 {
            // 越界值：不截断成合法值。
            report.compatibility = Compatibility::Unsupported;
            report.target_key = None;
            report.reason = Some("convert.out_of_range");
            report.selected_by_default = false;
            reports.push(report);
            continue;
        }
        if let Some(target) = &report.target_key {
            let converted = if report.compatibility == Compatibility::Approximate {
                number / 100.0
            } else {
                number
            };
            // 核心规格校验：越界（如 EV 超出范围）按无法转换处理，不夹值。
            let valid = lumicraft_core::spec_for_str(target).is_some_and(|spec| {
                let candidate = ParamValue::F32(converted as f32);
                spec.validate(&candidate, lumicraft_core::SourceKind::Ordinary)
                    .is_ok()
            });
            if valid {
                let entry = PatchValue::Set(ParamValue::F32(converted as f32));
                // full 含所有可用项；direct 只含直接兼容项（近似项默认不勾选）。
                full_entries.insert(target.clone(), entry.clone());
                if report.compatibility == Compatibility::Direct {
                    direct_entries.insert(target.clone(), entry);
                }
            } else {
                // 越界：整项不写补丁，标原因，不夹值。
                report.compatibility = Compatibility::Unsupported;
                report.target_key = None;
                report.reason = Some("convert.target_out_of_range");
                report.selected_by_default = false;
            }
        }
        reports.push(report);
    }

    // 直接补丁必须非空才是有效信封；无可用项时用空 v1（上层判不可用）。
    let direct_patch = if direct_entries.is_empty() {
        AdjustmentPatch::v1(BTreeMap::new())
    } else {
        AdjustmentPatch::v1(direct_entries)
    };
    let full_patch = if full_entries.is_empty() {
        AdjustmentPatch::v1(BTreeMap::new())
    } else {
        AdjustmentPatch::v1(full_entries)
    };
    ConvertedPreset {
        title: preset.title.clone(),
        source_format: preset.format.as_str(),
        reports,
        direct_patch,
        full_patch,
        rule_version: CONVERSION_RULE_VERSION,
    }
}

impl ConvertedPreset {
    /// 是否有任何可套用项（直接 + 近似）。仅含无法转换项时返回 false。
    #[must_use]
    pub fn has_usable(&self) -> bool {
        self.reports
            .iter()
            .any(|r| r.compatibility != Compatibility::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_io::develop_preset::{PresetFormat, SettingValue};

    fn preset(pv: Option<&str>, values: &[(&str, SettingValue)]) -> DevelopPreset {
        DevelopPreset {
            format: PresetFormat::Xmp,
            title: "t".to_string(),
            process_version: pv.map(str::to_string),
            settings: values
                .iter()
                .cloned()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        }
    }

    #[test]
    fn direct_exposure_selected_approx_not_selected() {
        let p = preset(
            Some("11.0"),
            &[
                ("Exposure2012", SettingValue::Number(0.5)),
                ("Contrast2012", SettingValue::Number(25.0)),
                ("Vibrance", SettingValue::Number(40.0)),
                ("CameraProfile", SettingValue::Text("Linear".to_string())),
            ],
        );
        let out = convert(&p);
        let exposure = out
            .reports
            .iter()
            .find(|r| r.source_key == "Exposure2012")
            .unwrap();
        assert_eq!(exposure.compatibility, Compatibility::Direct);
        assert!(exposure.selected_by_default);
        let contrast = out
            .reports
            .iter()
            .find(|r| r.source_key == "Contrast2012")
            .unwrap();
        assert_eq!(contrast.compatibility, Compatibility::Approximate);
        assert!(!contrast.selected_by_default);
        let profile = out
            .reports
            .iter()
            .find(|r| r.source_key == "CameraProfile")
            .unwrap();
        assert_eq!(profile.compatibility, Compatibility::Unsupported);
        // 直接补丁只有曝光；完整补丁含曝光与近似项。
        assert_eq!(out.direct_patch.entries.len(), 1);
        assert_eq!(out.full_patch.entries.len(), 3);
        assert!(out.has_usable());
    }

    #[test]
    fn approximate_scaled_to_minus_one_to_one() {
        let p = preset(
            Some("11.0"),
            &[("Contrast2012", SettingValue::Number(25.0))],
        );
        let out = convert(&p);
        let value = out.full_patch.entries.get("tone.contrast").unwrap();
        assert!(
            matches!(value, PatchValue::Set(ParamValue::F32(v)) if (*v - 0.25).abs() < f32::EPSILON)
        );
    }

    #[test]
    fn no_process_version_only_allows_vibrance_saturation() {
        let p = preset(
            None,
            &[
                ("Vibrance", SettingValue::Number(20.0)),
                ("Exposure2012", SettingValue::Number(0.5)),
                ("Contrast2012", SettingValue::Number(10.0)),
            ],
        );
        let out = convert(&p);
        assert_eq!(
            out.reports
                .iter()
                .find(|r| r.source_key == "Vibrance")
                .unwrap()
                .compatibility,
            Compatibility::Approximate
        );
        assert_eq!(
            out.reports
                .iter()
                .find(|r| r.source_key == "Exposure2012")
                .unwrap()
                .compatibility,
            Compatibility::Unsupported
        );
        assert_eq!(
            out.reports
                .iter()
                .find(|r| r.source_key == "Contrast2012")
                .unwrap()
                .compatibility,
            Compatibility::Unsupported
        );
    }

    #[test]
    fn no_usable_items_when_all_unsupported() {
        let p = preset(
            Some("11.0"),
            &[("CameraProfile", SettingValue::Text("x".into()))],
        );
        let out = convert(&p);
        assert!(!out.has_usable());
        assert!(out.direct_patch.entries.is_empty());
    }

    #[test]
    fn unknown_version_treated_as_missing() {
        let p = preset(
            Some("bogus"),
            &[("Exposure2012", SettingValue::Number(0.5))],
        );
        let out = convert(&p);
        assert_eq!(
            out.reports[0].reason,
            Some("convert.process_version_unknown")
        );
    }
}
