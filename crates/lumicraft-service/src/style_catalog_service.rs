//! V3-09 · 风格目录编排：预设/LUT 的逐文件导入、判重、报告与元数据操作。
//!
//! 只汇聚既有能力：io 读入 → 兼容性转换 → 现存档入库 → 目录元数据。导入按单文件提交，
//! 索引可见时条目已完整；判重返回已有条目，不产生半条记录。收藏/重命名只改元数据，
//! 不进任何成像指纹，也不改照片修订。

// 导入编排按"读入→转换→判重→入库→报告"顺序展开，单函数较长但每步都是一次决策。
#![allow(
    clippy::too_many_lines,
    clippy::similar_names,
    reason = "导入流水线顺序展开；name/base_name/final_name 各表不同阶段"
)]

use std::path::Path;

use lumicraft_io::develop_preset::parse_preset;
use serde::{Deserialize, Serialize};

use crate::archive::StyleKind;
use crate::error::ServiceError;
use crate::preset_convert::{ConvertedPreset, convert};
use crate::{EditorService, archive, preset};

/// 单个文件的导入结论。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportOutcome {
    /// `imported` / `duplicate` / `rejected`。
    pub status: String,
    /// 入库条目 ID（拒绝时为空）。
    pub resource_id: String,
    /// 条目类别：`preset` / `lut`。
    pub kind: String,
    /// 实际显示名（同名异内容带序号）。
    pub display_name: String,
    /// 拒绝原因稳定码；成功为空。
    pub reason: String,
    /// 逐字段兼容性报告（仅显影预设）。
    pub reports: Vec<ReportWire>,
    /// 是否有可套用项（仅显影预设）。
    pub usable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReportWire {
    pub source_key: String,
    pub compatibility: String,
    pub target_key: Option<String>,
    pub reason: Option<String>,
    pub selected_by_default: bool,
    /// V4-13：实际转换后的目标值（近似项也有）；无法转换或旧报告缺值为 `None`。
    #[serde(default)]
    pub value: Option<f64>,
}

fn converted_value(converted: &ConvertedPreset, target: &str) -> Option<f64> {
    converted
        .full_patch
        .entries
        .get(target)
        .and_then(|value| match value {
            crate::patch::PatchValue::Set(lumicraft_core::ParamValue::F32(v)) => {
                Some(f64::from(*v))
            }
            _ => None,
        })
}

pub(crate) fn report_wires(converted: &ConvertedPreset) -> Vec<ReportWire> {
    converted
        .reports
        .iter()
        .map(|r| ReportWire {
            source_key: r.source_key.clone(),
            compatibility: r.compatibility.as_str().to_string(),
            target_key: r.target_key.clone(),
            reason: r.reason.map(str::to_string),
            selected_by_default: r.selected_by_default,
            value: r
                .target_key
                .as_deref()
                .and_then(|target| converted_value(converted, target)),
        })
        .collect()
}

/// 报告里默认选中的目标键（排序去重）；判重与默认试用共用同一份口径。
pub(crate) fn default_selected_keys(reports: &[ReportWire]) -> Vec<String> {
    let mut keys: Vec<String> = reports
        .iter()
        .filter(|row| row.selected_by_default)
        .filter_map(|row| row.target_key.clone())
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

impl EditorService {
    /// 导入一份显影预设文件（`.lrtemplate` / `.xmp`）。
    ///
    /// 文件归属与参数兼容分开：逐片 XMP 等文件级拒绝在 io 层完成，字段级无法转换项
    /// 逐项报告但不阻止入库。仅含无法转换项时仍入库（供查看诊断），标 `usable=false`。
    ///
    /// # Errors
    ///
    /// 未接入存档、文件读取失败或入库 SQL 失败；文件级拒绝通过 `Ok(rejected)` 返回。
    pub fn import_develop_preset(&self, path: &Path) -> Result<ImportOutcome, ServiceError> {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("preset")
            .to_string();
        let Ok(bytes) = std::fs::read(path) else {
            return Ok(rejected(&name, "preset.unreadable", Vec::new(), false));
        };
        let parsed = match parse_preset(&bytes, &name) {
            Ok(p) => p,
            Err(e) => {
                return Ok(rejected(&name, e.stable_code(), Vec::new(), false));
            }
        };
        let converted = convert(&parsed);
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let wires = report_wires(&converted);
        if !converted.has_usable() {
            // 仅含无法转换项：不建空预设，但把逐项原因带回给界面排查。
            return Ok(rejected(&name, "preset.no_usable_items", wires, false));
        }

        // V4-13：保存全部可用转换值（含近似项）与默认选择，判重按两者组合。
        let fingerprint = preset::patch_fingerprint(&converted.full_patch);
        let defaults = default_selected_keys(&wires);
        if let Some(existing) = archive.find_preset_by_dedupe(&fingerprint, &defaults)? {
            return Ok(ImportOutcome {
                status: "duplicate".to_string(),
                resource_id: existing.id.clone(),
                kind: StyleKind::Preset.as_str().to_string(),
                display_name: existing.name.clone(),
                reason: String::new(),
                reports: wires,
                usable: converted.has_usable(),
            });
        }

        // 名称唯一：同名异内容用带序号的新名，展示实际名并可再改名。
        let base_name = sanitize_name(&converted.title);
        let final_name = archive.unique_preset_name(&base_name)?;
        let report_json = serde_json::to_string(&wires).unwrap_or_default();
        let record = match archive.create_preset_with_meta(
            &final_name,
            &converted.full_patch,
            &source_note(&name, parsed.format.as_str()),
            &report_json,
        ) {
            Ok(r) => r,
            Err(archive::ArchiveError::PresetDuplicate) => {
                return Err(ServiceError::Fault("style.preset_name_race"));
            }
            Err(e) => return Err(e.into()),
        };
        Ok(ImportOutcome {
            status: "imported".to_string(),
            resource_id: record.id,
            kind: StyleKind::Preset.as_str().to_string(),
            display_name: final_name,
            reason: String::new(),
            reports: wires,
            usable: converted.has_usable(),
        })
    }

    /// 收藏一个风格条目（预设或 LUT）。
    ///
    /// # Errors
    ///
    /// 未接入存档或 SQL 失败。
    pub fn set_style_favorite(
        &self,
        kind: StyleKind,
        resource_id: &str,
        favorite: bool,
    ) -> Result<(), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        Ok(archive.set_style_favorite(kind, resource_id, favorite)?)
    }

    /// 改条目显示名；空名恢复资源原名。只改元数据，不改成像身份。
    ///
    /// # Errors
    ///
    /// 名称非法或未接入存档。
    pub fn rename_style(
        &self,
        kind: StyleKind,
        resource_id: &str,
        display_name: &str,
    ) -> Result<(), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut meta = archive.style_meta(kind, resource_id)?;
        meta.display_name = display_name.trim().to_string();
        Ok(archive.put_style_meta(&meta)?)
    }
}

fn rejected(name: &str, reason: &str, reports: Vec<ReportWire>, usable: bool) -> ImportOutcome {
    ImportOutcome {
        status: "rejected".to_string(),
        resource_id: String::new(),
        kind: String::new(),
        display_name: name.to_string(),
        reason: reason.to_string(),
        reports,
        usable,
    }
}

pub(crate) fn sanitize_name(title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        "未命名预设".to_string()
    } else {
        trimmed.chars().take(64).collect()
    }
}

fn source_note(file_name: &str, format: &str) -> String {
    format!("{format}:{file_name}")
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use lumicraft_io::develop_preset::PresetError;

    #[test]
    fn import_outcome_wire_is_stable() {
        let out = ImportOutcome {
            status: "rejected".to_string(),
            resource_id: String::new(),
            kind: String::new(),
            display_name: "x".to_string(),
            reason: PresetError::PerPhotoBinding.stable_code().to_string(),
            reports: Vec::new(),
            usable: false,
        };
        let json = serde_json::to_string(&out).unwrap();
        assert!(json.contains("\"status\":\"rejected\""));
        assert!(json.contains("preset.per_photo"));
    }

    #[test]
    fn sanitize_name_bounds_length() {
        assert_eq!(sanitize_name("  "), "未命名预设");
        assert_eq!(sanitize_name(&"x".repeat(100)).len(), 64);
    }
}
