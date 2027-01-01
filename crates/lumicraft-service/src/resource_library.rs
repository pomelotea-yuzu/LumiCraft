//! V3-26/3.1 · 个人资源目录的统一投影与元数据操作。
//!
//! 一个目录汇聚预设、LUT、模板、标识、水印、自有素材与字体引用。这里只做**投影与元数据**
//! 逻辑：分类、搜索、收藏、重命名、可用性状态。名称与收藏是目录元数据，改动只影响投影，
//! 绝不改内容身份（`content_id` / 摘要 / 修订），因此已有作品、历史与冻结工作票仍按原身份
//! 打开。字体是本机引用、模型链接到既有入口，不作为可复制资源。
//!
//! 纯逻辑模块：不碰 SQLite/DOM，调用方把各来源条目投影进来，操作后写回现有元数据表。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 资源类别。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceCategory {
    Preset,
    Lut,
    Template,
    Badge,
    Watermark,
    Material,
    Font,
}

impl ResourceCategory {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Preset => "preset",
            Self::Lut => "lut",
            Self::Template => "template",
            Self::Badge => "badge",
            Self::Watermark => "watermark",
            Self::Material => "material",
            Self::Font => "font",
        }
    }

    /// 是否可作为分享包的可携带资源（字体是本机引用，不带）。
    #[must_use]
    pub const fn shareable(self) -> bool {
        !matches!(self, Self::Font)
    }
}

/// 可用性状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Availability {
    /// 可用。
    Ready,
    /// 只读试用（预览可用，不可改）。
    TrialOnly,
    /// 缺失（无法定位或核验）。
    Missing,
    /// 存在已知引用条件未满足。
    NeedsDependency,
    /// V4-21：无法核验（离线、权限或目录层不跑重核验时）。
    Unverifiable,
    /// V4-21：格式不受支持或记录损坏（按条目标注，不清库）。
    Unsupported,
}

/// 目录中的一条资源。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceEntry {
    /// 稳定 ID：`<category>:<resource_id>`，跨来源唯一。
    pub id: String,
    pub category: ResourceCategory,
    /// 内容身份（摘要 / `content_id` / 修订），重命名不触碰。
    pub content_id: String,
    /// 用户显示名（元数据，可改）。
    pub display_name: String,
    pub favorite: bool,
    pub availability: Availability,
    /// 来源说明（不含完整路径）。
    pub source_note: String,
    /// 已知引用数（用于删除影响预览）。
    pub reference_count: u64,
    /// 是否可复制携带（字体为 false）。
    pub portable: bool,
}

impl ResourceEntry {
    #[must_use]
    pub fn new(
        category: ResourceCategory,
        resource_id: impl Into<String>,
        content_id: impl Into<String>,
        display_name: impl Into<String>,
    ) -> Self {
        let resource_id = resource_id.into();
        Self {
            id: format!("{}:{}", category.as_str(), resource_id),
            category,
            content_id: content_id.into(),
            display_name: display_name.into(),
            favorite: false,
            availability: Availability::Ready,
            source_note: String::new(),
            reference_count: 0,
            portable: category.shareable(),
        }
    }
}

/// 目录：按稳定 ID 索引的条目集合。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ResourceLibrary {
    entries: BTreeMap<String, ResourceEntry>,
}

impl ResourceLibrary {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 加入或替换一条资源；同 ID 覆盖（投影刷新）。
    pub fn upsert(&mut self, entry: ResourceEntry) {
        self.entries.insert(entry.id.clone(), entry);
    }

    /// 读取一条资源。
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&ResourceEntry> {
        self.entries.get(id)
    }

    /// 按类别与搜索词投影，结果按类别、收藏优先、名称稳定排序。
    #[must_use]
    pub fn list(&self, category: Option<ResourceCategory>, query: &str) -> Vec<&ResourceEntry> {
        let needle = query.trim().to_ascii_lowercase();
        let mut items: Vec<&ResourceEntry> = self
            .entries
            .values()
            .filter(|e| category.is_none_or(|c| e.category == c))
            .filter(|e| {
                needle.is_empty()
                    || e.display_name.to_ascii_lowercase().contains(&needle)
                    || e.source_note.to_ascii_lowercase().contains(&needle)
            })
            .collect();
        items.sort_by(|a, b| {
            a.category
                .cmp(&b.category)
                .then_with(|| b.favorite.cmp(&a.favorite))
                .then_with(|| a.display_name.cmp(&b.display_name))
                .then_with(|| a.id.cmp(&b.id))
        });
        items
    }

    /// 切换收藏，返回新状态；不存在的 ID 返回 `None`。
    /// 只改元数据，内容身份与引用不变。
    pub fn toggle_favorite(&mut self, id: &str) -> Option<bool> {
        let entry = self.entries.get_mut(id)?;
        entry.favorite = !entry.favorite;
        Some(entry.favorite)
    }

    /// 重命名，仅改显示名；内容身份与引用不变。
    ///
    /// 空名或超长名拒绝（稳定投影口径）。
    ///
    /// # Errors
    ///
    /// 名称非法返回 `resource.invalid_name`，ID 不存在返回 `resource.not_found`。
    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), &'static str> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 120 {
            return Err("resource.invalid_name");
        }
        let entry = self.entries.get_mut(id).ok_or("resource.not_found")?;
        entry.display_name = name.to_string();
        Ok(())
    }

    /// 目录里所有类别（按枚举顺序），非空才有值。
    #[must_use]
    pub fn categories(&self) -> Vec<ResourceCategory> {
        let mut set: Vec<ResourceCategory> = self.entries.values().map(|e| e.category).collect();
        set.sort();
        set.dedup();
        set
    }

    /// 统计可用资源数，供界面摘要。
    #[must_use]
    pub fn usable_count(&self) -> usize {
        self.entries
            .values()
            .filter(|e| {
                matches!(
                    e.availability,
                    Availability::Ready | Availability::TrialOnly
                )
            })
            .count()
    }

    /// V4-21 · 稳定条目 ID 是否合法：`<category>:<resource_id>` 两侧非空且无空白。
    #[must_use]
    pub fn is_valid_entry_id(id: &str) -> bool {
        let Some((category, resource_id)) = id.split_once(':') else {
            return false;
        };
        !category.is_empty()
            && !resource_id.is_empty()
            && !id.chars().any(char::is_whitespace)
            && Self::parse_category(category).is_some()
    }

    /// 类别键 → 枚举（目录条目 ID 与元数据路由共用）。
    #[must_use]
    pub fn parse_category(key: &str) -> Option<ResourceCategory> {
        match key {
            "preset" => Some(ResourceCategory::Preset),
            "lut" => Some(ResourceCategory::Lut),
            "template" => Some(ResourceCategory::Template),
            "badge" => Some(ResourceCategory::Badge),
            "watermark" => Some(ResourceCategory::Watermark),
            "material" => Some(ResourceCategory::Material),
            "font" => Some(ResourceCategory::Font),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn library() -> ResourceLibrary {
        let mut lib = ResourceLibrary::new();
        let mut a = ResourceEntry::new(ResourceCategory::Preset, "p1", "cid-p1", "胶片");
        a.source_note = "导入自 X".to_string();
        lib.upsert(a);
        lib.upsert(ResourceEntry::new(
            ResourceCategory::Lut,
            "l1",
            "digest-l1",
            "电影 LUT",
        ));
        lib.upsert(ResourceEntry::new(
            ResourceCategory::Font,
            "f1",
            "Serif",
            "衬线字体",
        ));
        lib
    }

    #[test]
    fn categories_and_search() {
        let lib = library();
        assert_eq!(
            lib.categories(),
            vec![
                ResourceCategory::Preset,
                ResourceCategory::Lut,
                ResourceCategory::Font
            ]
        );
        let found = lib.list(None, "film"); // 中文名不匹配，source_note 是中文
        assert_eq!(found.len(), 0);
        let found = lib.list(None, "LUT");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].category, ResourceCategory::Lut);
        let found = lib.list(Some(ResourceCategory::Preset), "胶片");
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn favorite_and_rename_only_touch_metadata() {
        let mut lib = library();
        let id = "preset:p1";
        let content_before = lib.get(id).unwrap().content_id.clone();
        let refs_before = lib.get(id).unwrap().reference_count;
        assert_eq!(lib.toggle_favorite(id), Some(true));
        lib.rename(id, "新胶片").unwrap();
        let entry = lib.get(id).unwrap();
        assert!(entry.favorite);
        assert_eq!(entry.display_name, "新胶片");
        assert_eq!(entry.content_id, content_before, "内容身份不变");
        assert_eq!(entry.reference_count, refs_before, "引用不变");
    }

    #[test]
    fn rename_rejects_empty_and_missing() {
        let mut lib = library();
        assert_eq!(lib.rename("preset:p1", "  "), Err("resource.invalid_name"));
        assert_eq!(lib.rename("missing", "x"), Err("resource.not_found"));
    }

    #[test]
    fn font_is_not_portable_and_excluded_from_shareable() {
        let lib = library();
        let font = lib.get("font:f1").unwrap();
        assert!(!font.portable);
        assert!(!ResourceCategory::Font.shareable());
        assert!(ResourceCategory::Template.shareable());
    }

    #[test]
    fn favorite_entries_sort_first_within_category() {
        let mut lib = library();
        lib.upsert(ResourceEntry::new(
            ResourceCategory::Lut,
            "l2",
            "cid-l2",
            "A LUT",
        ));
        lib.toggle_favorite("lut:l2");
        let list = lib.list(Some(ResourceCategory::Lut), "");
        assert_eq!(list[0].display_name, "A LUT", "收藏项排前");
    }

    #[test]
    fn usable_count_excludes_missing_and_needs_dependency() {
        let mut lib = library();
        let mut missing = ResourceEntry::new(ResourceCategory::Template, "t1", "cid-t1", "模板");
        missing.availability = Availability::Missing;
        lib.upsert(missing);
        assert_eq!(lib.usable_count(), 3);
    }
}
