//! V3-26/3.2 · 分享包的显式派生与发布清单。
//!
//! 分享包只带用户点选的可复用资源：预设、LUT、模板及明确允许携带的个人素材。与本机另存
//! 模板不同，分享有**独立的显式允许集**：普通文字、节点名称、署名、标识与自有素材须逐项
//! 勾选；未选项使用占位、通用名称或移除。原片、路径、固定快照、照片专属蒙版、生成结果、
//! 自动题签值、来源笔记与导入报告一律留包外。字体与模型仅列依赖。
//!
//! 关键口径（独立审阅第 4 条）：预览、确认清单与最后载荷都绑定**同一份派生结果**。选入的
//! 图像去除个人元数据后，派生结果改绑去元数据拷贝的新内容身份，预览展示实际像素。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::resource_library::ResourceCategory;

/// 分享包格式版本。
pub const SHARE_FORMAT_VERSION: u32 = 1;

/// 可携带资源项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareItem {
    pub id: String,
    pub category: ResourceCategory,
    /// 原始内容身份（源档）。
    pub content_id: String,
    /// 派生后内容身份（去元数据拷贝；未改则为原值）。
    pub derived_content_id: String,
    /// 是否携带本体（false = 仅列依赖/引用）。
    pub carry_payload: bool,
    /// 包内路径（携带时非空）。
    pub package_path: String,
}

/// 分享包的逐项选择。默认全不携带除版式/题签结构外的私人内容。
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ShareSelection {
    /// 明确允许携带的可见文字节点 ID（模板）。
    pub keep_text_nodes: BTreeSet<u64>,
    /// 明确允许携带的节点名称（否则用通用名称）。
    pub keep_node_names: BTreeSet<u64>,
    /// 明确允许携带的标识/素材资源 ID。
    pub keep_asset_ids: BTreeSet<String>,
    /// 明确允许携带的手动题签覆盖字段（节点 ID + 字段序号）。
    pub keep_manual_overrides: BTreeSet<(u64, usize)>,
}

/// 预览与清单共用的派生结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareDerivation {
    pub format: u32,
    /// 派生资源清单（预览、确认、载荷都引用它）。
    pub items: Vec<ShareItem>,
    /// 仅列依赖、不入包的字体与模型标识。
    pub dependencies: Vec<String>,
    /// 预览摘要（稳定文案键，供界面展示）。
    pub preview_key: String,
}

/// 一个待派生的资源输入。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShareSource {
    pub id: String,
    pub category: ResourceCategory,
    pub content_id: String,
    /// 是否为可复用的版式/预设结构（这类默认携带）。
    pub structural: bool,
    /// 是否含个人元数据需要清除（图像类）。
    pub has_metadata: bool,
    /// 去元数据后的新内容身份（由调用方计算；有元数据时必须提供）。
    pub sanitized_content_id: Option<String>,
}

impl ShareDerivation {
    /// 稳定序列化：预览、清单、载荷三处共用同一份 JSON。
    ///
    /// # Errors
    ///
    /// 序列化失败（当前定义下不会发生）。
    pub fn to_json(&self) -> Result<String, crate::backup::bundle::BundleError> {
        let mut items = Vec::new();
        for item in &self.items {
            items.push(format!(
                "{{\"id\":\"{}\",\"category\":\"{}\",\"contentId\":\"{}\",\"derivedContentId\":\"{}\",\"carryPayload\":{},\"packagePath\":\"{}\"}}",
                esc(&item.id),
                item.category.as_str(),
                esc(&item.content_id),
                esc(&item.derived_content_id),
                item.carry_payload,
                esc(&item.package_path)
            ));
        }
        let mut deps = self.dependencies.clone();
        deps.sort();
        Ok(format!(
            "{{\"format\":{},\"items\":[{}],\"dependencies\":[{}],\"previewKey\":\"{}\"}}",
            self.format,
            items.join(","),
            deps.iter()
                .map(|d| format!("\"{}\"", esc(d)))
                .collect::<Vec<_>>()
                .join(","),
            esc(&self.preview_key)
        ))
    }

    /// 从 JSON 恢复派生结果；供导入与预览核对确认三方同源。
    ///
    /// # Errors
    ///
    /// JSON 非法、版本不符或字段类型错误。
    pub fn from_json(text: &str) -> Result<Self, crate::backup::bundle::BundleError> {
        use crate::backup::bundle::BundleError;
        let value: serde_json::Value =
            serde_json::from_str(text).map_err(|_| BundleError::Scan("share_json"))?;
        let format = value
            .get("format")
            .and_then(serde_json::Value::as_u64)
            .ok_or(BundleError::Scan("share_format"))?;
        if format != u64::from(SHARE_FORMAT_VERSION) {
            return Err(BundleError::Scan("share_version"));
        }
        let mut items = Vec::new();
        if let Some(arr) = value.get("items").and_then(serde_json::Value::as_array) {
            for item in arr {
                let category = match item
                    .get("category")
                    .and_then(serde_json::Value::as_str)
                    .ok_or(BundleError::Scan("share_category"))?
                {
                    "preset" => ResourceCategory::Preset,
                    "lut" => ResourceCategory::Lut,
                    "template" => ResourceCategory::Template,
                    "badge" => ResourceCategory::Badge,
                    "watermark" => ResourceCategory::Watermark,
                    "material" => ResourceCategory::Material,
                    "font" => ResourceCategory::Font,
                    _ => return Err(BundleError::Scan("share_category")),
                };
                let field = |key: &str| -> Result<String, BundleError> {
                    item.get(key)
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_string)
                        .ok_or(BundleError::Scan("share_field"))
                };
                items.push(ShareItem {
                    id: field("id")?,
                    category,
                    content_id: field("contentId")?,
                    derived_content_id: field("derivedContentId")?,
                    carry_payload: item
                        .get("carryPayload")
                        .and_then(serde_json::Value::as_bool)
                        .ok_or(BundleError::Scan("share_flag"))?,
                    package_path: field("packagePath")?,
                });
            }
        }
        let dependencies = value
            .get("dependencies")
            .and_then(serde_json::Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(serde_json::Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            format: SHARE_FORMAT_VERSION,
            items,
            dependencies,
            preview_key: value
                .get("previewKey")
                .and_then(serde_json::Value::as_str)
                .ok_or(BundleError::Scan("share_preview_key"))?
                .to_string(),
        })
    }
}

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c < '\u{20}' => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

/// 从资源输入与用户选择派生分享结果。
///
/// 规则：
/// - 结构资源（预设/LUT/模板版式）默认携带；字体只列依赖不携带。
/// - 个人素材/标识/可见文字须在选择里显式允许才携带，否则跳过（不入包）。
/// - 含元数据的图像必须提供去元数据后的 `sanitized_content_id`，派生结果改绑新身份；
///   缺失时视为未获允许（拒绝携带），避免把带私人元数据的原字节交出去。
/// - 预览键由最终携带集合稳定计算，保证预览与清单/载荷同批。
#[must_use]
pub fn derive(sources: &[ShareSource], selection: &ShareSelection) -> ShareDerivation {
    let mut items = Vec::new();
    let mut dependencies = Vec::new();
    let mut carried: BTreeSet<String> = BTreeSet::new();

    for source in sources {
        if source.category == ResourceCategory::Font {
            dependencies.push(source.content_id.clone());
            continue;
        }
        let explicitly_allowed = selection.keep_asset_ids.contains(&source.id);
        let carry = if source.structural {
            // 结构资源默认携带，但含元数据的图像仍需显式允许。
            !source.has_metadata || explicitly_allowed
        } else {
            explicitly_allowed
        };
        if !carry {
            continue;
        }
        let derived_id = if source.has_metadata {
            match &source.sanitized_content_id {
                Some(id) => id.clone(),
                None => continue, // 未提供去元数据身份 → 拒绝携带。
            }
        } else {
            source.content_id.clone()
        };
        let package_path = format!(
            "resources/{}-{}",
            source.category.as_str(),
            safe_name(&source.id)
        );
        carried.insert(source.id.clone());
        items.push(ShareItem {
            id: source.id.clone(),
            category: source.category,
            content_id: source.content_id.clone(),
            derived_content_id: derived_id,
            carry_payload: source.category != ResourceCategory::Template,
            package_path,
        });
    }

    items.sort_by(|a, b| a.id.cmp(&b.id));
    let preview_key = format!(
        "share-{}:{}",
        carried.len(),
        carried
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(",")
    );
    ShareDerivation {
        format: SHARE_FORMAT_VERSION,
        items,
        dependencies,
        preview_key,
    }
}

fn safe_name(id: &str) -> String {
    let mut out: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    out.truncate(64);
    if out.is_empty() {
        out.push_str("item");
    }
    out
}

/// 节点名与文字的清理投影：未显式允许的节点名用通用名，未允许的可见文字用占位。
///
/// 供模板分享时与派生结果配套生成，避免把私人署名/项目名带出去。
#[must_use]
pub fn sanitize_node_names(
    names: &BTreeMap<u64, String>,
    selection: &ShareSelection,
) -> BTreeMap<u64, String> {
    names
        .iter()
        .map(|(id, name)| {
            let value = if selection.keep_node_names.contains(id) {
                name.clone()
            } else {
                format!("画框 {id}")
            };
            (*id, value)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn source(id: &str, cat: ResourceCategory, cid: &str, structural: bool) -> ShareSource {
        ShareSource {
            id: id.to_string(),
            category: cat,
            content_id: cid.to_string(),
            structural,
            has_metadata: false,
            sanitized_content_id: None,
        }
    }

    #[test]
    fn structural_resources_are_carried_by_default() {
        let sources = vec![
            source("p1", ResourceCategory::Preset, "cid-p1", true),
            source("l1", ResourceCategory::Lut, "cid-l1", true),
            source("t1", ResourceCategory::Template, "cid-t1", true),
        ];
        let d = derive(&sources, &ShareSelection::default());
        assert_eq!(d.items.len(), 3);
        assert!(d.items.iter().all(|i| i.derived_content_id == i.content_id));
    }

    #[test]
    fn private_text_and_assets_require_explicit_selection() {
        let sources = vec![
            source("badge-1", ResourceCategory::Badge, "cid-b", false),
            source("mat-1", ResourceCategory::Material, "cid-m", false),
        ];
        let none = derive(&sources, &ShareSelection::default());
        assert_eq!(none.items.len(), 0);

        let mut sel = ShareSelection::default();
        sel.keep_asset_ids.insert("badge-1".to_string());
        let some = derive(&sources, &sel);
        assert_eq!(some.items.len(), 1);
        assert_eq!(some.items[0].id, "badge-1");
    }

    #[test]
    fn image_with_metadata_rebinds_sanitized_identity() {
        let mut img = source("img-1", ResourceCategory::Material, "original-cid", false);
        img.has_metadata = true;
        img.sanitized_content_id = Some("sanitized-cid".to_string());

        let mut sel = ShareSelection::default();
        sel.keep_asset_ids.insert("img-1".to_string());
        let d = derive(&[img.clone()], &sel);
        assert_eq!(d.items[0].derived_content_id, "sanitized-cid");
        assert_ne!(d.items[0].content_id, d.items[0].derived_content_id);

        // 未显式允许 → 不携带。
        assert_eq!(derive(&[img], &ShareSelection::default()).items.len(), 0);
    }

    #[test]
    fn metadata_image_without_sanitized_id_is_refused() {
        let mut img = source("img-1", ResourceCategory::Material, "cid", false);
        img.has_metadata = true;
        let mut sel = ShareSelection::default();
        sel.keep_asset_ids.insert("img-1".to_string());
        assert_eq!(derive(&[img], &sel).items.len(), 0);
    }

    #[test]
    fn fonts_are_listed_as_dependency_only() {
        let sources = vec![
            source("f1", ResourceCategory::Font, "Serif", false),
            source("p1", ResourceCategory::Preset, "cid-p", true),
        ];
        let d = derive(&sources, &ShareSelection::default());
        assert_eq!(d.dependencies, vec!["Serif"]);
        assert_eq!(d.items.len(), 1);
        assert_eq!(d.items[0].category, ResourceCategory::Preset);
    }

    #[test]
    fn preview_key_tracks_carried_set() {
        let sources = vec![
            source("p1", ResourceCategory::Preset, "cid-p", true),
            source("mat-1", ResourceCategory::Material, "cid-m", false),
        ];
        let a = derive(&sources, &ShareSelection::default());
        let mut sel = ShareSelection::default();
        sel.keep_asset_ids.insert("mat-1".to_string());
        let b = derive(&sources, &sel);
        assert_ne!(a.preview_key, b.preview_key, "选集变化必须改预览身份");
        assert_eq!(
            ShareDerivation::from_json(&a.to_json().unwrap()).unwrap(),
            a,
            "预览与清单同源稳定"
        );
    }

    #[test]
    fn node_names_sanitized_unless_explicitly_kept() {
        let mut names = BTreeMap::new();
        names.insert(1, "私人项目名".to_string());
        names.insert(2, "画框".to_string());
        let mut sel = ShareSelection::default();
        sel.keep_node_names.insert(2);
        let cleaned = sanitize_node_names(&names, &sel);
        assert_ne!(cleaned.get(&1).map(String::as_str), Some("私人项目名"));
        assert_eq!(cleaned.get(&2).map(String::as_str), Some("画框"));
    }
}
