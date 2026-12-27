//! V4-13 · 统一风格目录：个人预设、LUT 与自研内置风格共用卡片、分类、搜索、收藏与分页。
//!
//! 列表只读元数据（档库行与内置表），不打开 LUT 对象文件，也不逐条核验内容；
//! 分类、搜索、收藏与身份稳定排序都在分页前完成，重名以资源身份打破相等。

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use lumicraft_core::ParamValue;

use crate::archive::{StyleKind, StyleMeta};
use crate::error::ServiceError;
use crate::patch::{AdjustmentPatch, PatchValue};
use crate::style_catalog_service::{ReportWire, default_selected_keys};
use crate::{EditorService, preset};

/// 随应用附的自研参数预设（稳定内置身份 + 有版本的补丁）。
pub struct BuiltinStyle {
    pub key: &'static str,
    pub name: &'static str,
}

/// 内置风格清单；键带版本后缀，参数语义变化时发布新键。
pub const BUILTIN_STYLES: [BuiltinStyle; 3] = [
    BuiltinStyle {
        key: "soft-warm.v1",
        name: "柔和暖调",
    },
    BuiltinStyle {
        key: "cool-clear.v1",
        name: "清透冷调",
    },
    BuiltinStyle {
        key: "mono-contrast.v1",
        name: "黑白反差",
    },
];

/// 内置风格的版本化参数补丁。
#[must_use]
pub fn builtin_patch(key: &str) -> Option<AdjustmentPatch> {
    let entries: &[(&str, f32)] = match key {
        "soft-warm.v1" => &[
            ("exposure.ev", 0.10),
            ("color.temperature", 0.12),
            ("tone.contrast", -0.06),
            ("tone.highlights", -0.10),
            ("tone.shadows", 0.12),
            ("color.vibrance", -0.05),
        ],
        "cool-clear.v1" => &[
            ("exposure.ev", 0.05),
            ("color.temperature", -0.12),
            ("tone.contrast", 0.08),
            ("tone.highlights", -0.12),
            ("tone.shadows", 0.10),
            ("color.vibrance", 0.08),
        ],
        "mono-contrast.v1" => &[
            ("tone.contrast", 0.18),
            ("tone.highlights", 0.06),
            ("tone.blacks", -0.08),
            ("color.saturation", -1.0),
        ],
        _ => return None,
    };
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        map.insert((*key).to_string(), PatchValue::Set(ParamValue::F32(*value)));
    }
    let patch = AdjustmentPatch::v1(map);
    crate::patch::validate(&patch).ok()?;
    Some(patch)
}

/// 内置风格显示名。
#[must_use]
pub fn builtin_name(key: &str) -> Option<&'static str> {
    BUILTIN_STYLES
        .iter()
        .find(|style| style.key == key)
        .map(|style| style.name)
}

/// 目录条目 wire。
#[allow(
    clippy::struct_excessive_bools,
    reason = "目录条目是只读投影，布尔标记直接对应界面徽章"
)]
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleCatalogEntry {
    /// 目录稳定身份：`preset:<id>` / `lut:<assetId>` / `builtin:<key>`。
    pub id: String,
    /// `preset` / `lut` / `builtin`。
    pub kind: String,
    /// 底层资源 ID（预设数字 ID、LUT asset ID、内置键）。
    pub resource_id: String,
    pub name: String,
    pub original_name: String,
    pub categories: Vec<String>,
    pub favorite: bool,
    pub short_digest: String,
    pub digest: String,
    pub patch_id: String,
    pub usable: bool,
    pub reason: Option<String>,
    /// 导入预设的默认选择键（空数组表示无默认选择信息，沿用全部）。
    pub default_keys: Vec<String>,
    /// 旧导入条目存在可用但未保存的转换值（需重导原文件）。
    pub missing_values: bool,
    /// 部分兼容（存在无法转换项）。
    pub partial: bool,
}

/// 目录条目详情（含逐项兼容报告）。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleCatalogDetail {
    #[serde(flatten)]
    pub entry: StyleCatalogEntry,
    pub reports: Vec<ReportWire>,
}

/// 分页目录页。
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleCatalogPage {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub entries: Vec<StyleCatalogEntry>,
    /// 全目录可用分类（不随当前筛选缩减）。
    pub categories: Vec<String>,
    pub favorite_count: usize,
}

/// 目录查询：分类、搜索、收藏都在分页前过滤。
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StyleCatalogRequest {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub favorites_only: bool,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub offset: usize,
    #[serde(default)]
    pub limit: Option<usize>,
}

const DEFAULT_PAGE_LIMIT: usize = 32;
const MAX_PAGE_LIMIT: usize = 200;
const CATEGORY_PRESET: &str = "显影预设";
const CATEGORY_LUT: &str = "LUT";
const CATEGORY_BUILTIN: &str = "自研风格";
const CATEGORY_ALL: &str = "全部";

fn parse_report(report_json: &str) -> Vec<ReportWire> {
    serde_json::from_str(report_json).unwrap_or_default()
}

fn meta_name(meta: Option<&StyleMeta>, original: &str) -> String {
    meta.filter(|meta| !meta.display_name.trim().is_empty())
        .map_or_else(|| original.to_string(), |meta| meta.display_name.clone())
}

fn meta_favorite(meta: Option<&StyleMeta>) -> bool {
    meta.is_some_and(|meta| meta.favorite)
}

fn preset_entry(
    entry: &crate::archive::PresetListEntry,
    meta: Option<&StyleMeta>,
) -> (StyleCatalogEntry, Vec<ReportWire>) {
    let reports = meta.map_or_else(Vec::new, |meta| parse_report(&meta.import_report));
    let default_keys = default_selected_keys(&reports);
    let missing_values = reports.iter().any(|report| {
        report.compatibility != "unsupported"
            && report
                .target_key
                .as_ref()
                .is_some_and(|target| !entry.keys.iter().any(|key| key == target))
    });
    let partial = reports
        .iter()
        .any(|report| report.compatibility == "unsupported");
    let mut categories = vec![CATEGORY_PRESET.to_string()];
    categories.extend(entry.categories.iter().cloned());
    categories.sort();
    categories.dedup();
    (
        StyleCatalogEntry {
            id: format!("preset:{}", entry.id),
            kind: "preset".to_string(),
            resource_id: entry.id.clone(),
            name: meta_name(meta, &entry.name),
            original_name: entry.name.clone(),
            categories,
            favorite: meta_favorite(meta),
            short_digest: String::new(),
            digest: String::new(),
            patch_id: entry.patch_id.clone(),
            usable: entry.usable,
            reason: entry.reason.map(str::to_string),
            default_keys,
            missing_values,
            partial,
        },
        reports,
    )
}

fn lut_entry(asset: &crate::archive::LutAsset, meta: Option<&StyleMeta>) -> StyleCatalogEntry {
    StyleCatalogEntry {
        id: format!("lut:{}", asset.asset_id),
        kind: "lut".to_string(),
        resource_id: asset.asset_id.clone(),
        name: meta_name(meta, &asset.name),
        original_name: asset.name.clone(),
        categories: vec![CATEGORY_LUT.to_string()],
        favorite: meta_favorite(meta),
        short_digest: crate::lut::short_digest(&asset.content_sha256),
        digest: asset.content_sha256.clone(),
        patch_id: String::new(),
        usable: true,
        reason: None,
        default_keys: Vec::new(),
        missing_values: false,
        partial: false,
    }
}

fn builtin_entry(style: &BuiltinStyle, meta: Option<&StyleMeta>) -> StyleCatalogEntry {
    let Some(patch) = builtin_patch(style.key) else {
        return StyleCatalogEntry {
            id: format!("builtin:{}", style.key),
            kind: "builtin".to_string(),
            resource_id: style.key.to_string(),
            name: style.name.to_string(),
            original_name: style.name.to_string(),
            categories: vec![CATEGORY_BUILTIN.to_string()],
            favorite: meta_favorite(meta),
            short_digest: String::new(),
            digest: String::new(),
            patch_id: String::new(),
            usable: false,
            reason: Some("style.builtin.invalid".to_string()),
            default_keys: Vec::new(),
            missing_values: false,
            partial: false,
        };
    };
    let mut categories = vec![CATEGORY_BUILTIN.to_string()];
    categories.extend(preset::groups_for_patch(&patch));
    categories.sort();
    categories.dedup();
    StyleCatalogEntry {
        id: format!("builtin:{}", style.key),
        kind: "builtin".to_string(),
        resource_id: style.key.to_string(),
        name: meta_name(meta, style.name),
        original_name: style.name.to_string(),
        categories,
        favorite: meta_favorite(meta),
        short_digest: String::new(),
        digest: String::new(),
        patch_id: preset::patch_fingerprint(&patch),
        usable: true,
        reason: None,
        default_keys: Vec::new(),
        missing_values: false,
        partial: false,
    }
}

struct CatalogRow {
    entry: StyleCatalogEntry,
    reports: Vec<ReportWire>,
}

impl EditorService {
    /// 读取全目录元数据（不读 LUT 对象文件、不核验内容），按稳定身份排序。
    fn catalog_rows(&self) -> Result<Vec<CatalogRow>, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut meta_map: BTreeMap<(String, String), StyleMeta> = BTreeMap::new();
        for meta in archive.list_style_meta()? {
            meta_map.insert(
                (meta.kind.as_str().to_string(), meta.resource_id.clone()),
                meta,
            );
        }
        let mut rows = Vec::new();
        for entry in archive.list_presets()? {
            let meta = meta_map.get(&("preset".to_string(), entry.id.clone()));
            let (catalog, reports) = preset_entry(&entry, meta);
            rows.push(CatalogRow {
                entry: catalog,
                reports,
            });
        }
        for asset in archive.all_lut_assets()? {
            let meta = meta_map.get(&("lut".to_string(), asset.asset_id.clone()));
            rows.push(CatalogRow {
                entry: lut_entry(&asset, meta),
                reports: Vec::new(),
            });
        }
        for style in &BUILTIN_STYLES {
            let meta = meta_map.get(&("builtin".to_string(), style.key.to_string()));
            rows.push(CatalogRow {
                entry: builtin_entry(style, meta),
                reports: Vec::new(),
            });
        }
        rows.sort_by(|a, b| {
            let left = (
                a.entry.name.to_lowercase(),
                a.entry.name.clone(),
                a.entry.id.clone(),
            );
            let right = (
                b.entry.name.to_lowercase(),
                b.entry.name.clone(),
                b.entry.id.clone(),
            );
            left.cmp(&right)
        });
        Ok(rows)
    }

    /// 分页目录：分类、搜索、收藏在分页前过滤；只读元数据。
    ///
    /// # Errors
    ///
    /// 未接入档库或 SQL 失败。
    pub fn style_catalog_list(
        &self,
        req: &StyleCatalogRequest,
    ) -> Result<StyleCatalogPage, ServiceError> {
        let rows = self.catalog_rows()?;
        let mut categories = BTreeSet::new();
        let mut favorite_count = 0usize;
        for row in &rows {
            if row.entry.favorite {
                favorite_count += 1;
            }
            for category in &row.entry.categories {
                categories.insert(category.clone());
            }
        }
        let needle = req.query.trim().to_lowercase();
        let category = req.category.trim();
        let kind = req.kind.trim();
        let filtered: Vec<CatalogRow> = rows
            .into_iter()
            .filter(|row| {
                if req.favorites_only && !row.entry.favorite {
                    return false;
                }
                if !kind.is_empty() && row.entry.kind != kind {
                    return false;
                }
                if !category.is_empty()
                    && category != CATEGORY_ALL
                    && !row.entry.categories.iter().any(|item| item == category)
                {
                    return false;
                }
                if !needle.is_empty() && !row.entry.name.to_lowercase().contains(&needle) {
                    return false;
                }
                true
            })
            .collect();
        let total = filtered.len();
        let limit = req
            .limit
            .unwrap_or(DEFAULT_PAGE_LIMIT)
            .clamp(1, MAX_PAGE_LIMIT);
        let entries = filtered
            .into_iter()
            .skip(req.offset)
            .take(limit)
            .map(|row| row.entry)
            .collect();
        Ok(StyleCatalogPage {
            total,
            offset: req.offset,
            limit,
            entries,
            categories: categories.into_iter().collect(),
            favorite_count,
        })
    }

    /// 读取单个目录条目详情（预设含逐项兼容报告与转换值）。
    ///
    /// # Errors
    ///
    /// 条目不存在或 SQL 失败。
    pub fn style_catalog_detail(&self, item_id: &str) -> Result<StyleCatalogDetail, ServiceError> {
        let rows = self.catalog_rows()?;
        let row = rows
            .into_iter()
            .find(|row| row.entry.id == item_id)
            .ok_or(ServiceError::Fault("style.item_missing"))?;
        Ok(StyleCatalogDetail {
            entry: row.entry,
            reports: row.reports,
        })
    }

    /// 收藏/取消收藏一个目录条目（只改元数据，不进成像身份）。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、未接入档库或 SQL 失败。
    pub fn set_catalog_favorite(&self, item_id: &str, favorite: bool) -> Result<(), ServiceError> {
        let (kind, resource_id) = split_item_id(item_id)?;
        self.set_style_favorite(kind, &resource_id, favorite)
    }

    /// 改名一个目录条目；空名恢复资源原名。只改元数据，不改成像身份。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、名称非法或 SQL 失败。
    pub fn rename_catalog_item(
        &self,
        item_id: &str,
        display_name: &str,
    ) -> Result<(), ServiceError> {
        let (kind, resource_id) = split_item_id(item_id)?;
        self.rename_style(kind, &resource_id, display_name)
    }
}

/// 解析目录身份为元数据类别与底层资源 ID。
fn split_item_id(item_id: &str) -> Result<(StyleKind, String), ServiceError> {
    match item_id.split_once(':') {
        Some(("preset", rest)) if !rest.is_empty() => Ok((StyleKind::Preset, rest.to_string())),
        Some(("lut", rest)) if !rest.is_empty() => Ok((StyleKind::Lut, rest.to_string())),
        Some(("builtin", rest)) if !rest.is_empty() => Ok((StyleKind::Builtin, rest.to_string())),
        _ => Err(ServiceError::Fault("style.item_id")),
    }
}
