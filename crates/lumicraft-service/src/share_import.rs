//! V3-26/3.3 · 分享包预检与确认导入。
//!
//! 验证分享包的类型、可用字段与逐项内容身份后，预览新增、复用、同名不同内容和缺件。
//! 复用需同时匹配类型、内容与会影响结果的解释；同名异内容默认保留两份（由用户另起名称
//! 或跳过）。先准备已验载荷，再把已确认集合写入目录事务；取消或校验/写入失败时原目录
//! 不变。字体等环境依赖未满足时保留模板结构，明确显示待办步骤。

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::backup::bundle::BundleError;
use crate::resource_library::{ResourceCategory, ResourceEntry};
use crate::share_package::{ShareDerivation, ShareItem};

/// 预检出的导入决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportDecision {
    /// 新增：本机无此内容。
    Add,
    /// 复用：类型、内容身份与解释都吻合。
    Reuse,
    /// 同名异内容：默认保留两份，需用户另名或跳过。
    NameConflict,
    /// 缺依赖（字体/模型）：保留结构，标为待补齐。
    MissingDependency,
}

/// 一条预检结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRow {
    pub item: ShareItem,
    pub decision: ImportDecision,
    /// 复用到本机已有资源的 ID（仅 `Reuse`）。
    pub matched_id: Option<String>,
    /// 建议显示名（同名冲突时供用户另名）。
    pub suggested_name: String,
    /// 稳定理由码。
    pub reason: &'static str,
}

/// 导入预览。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportPreview {
    pub format: u32,
    pub rows: Vec<ImportRow>,
    /// 环境依赖（字体/模型）待办，保留结构但不阻断。
    pub pending_dependencies: Vec<String>,
    /// 预览键：由派生结果 + 决策稳定计算，确认阶段只认同键。
    pub preview_key: String,
}

/// 本机已有资源索引，键为 (类别, 内容身份) → 资源 ID；另按 (类别, 显示名) 支持同名检测。
#[derive(Debug, Clone, Default)]
pub struct LocalIndex {
    by_content: BTreeMap<(ResourceCategory, String), String>,
    by_name: BTreeMap<(ResourceCategory, String), String>,
}

impl LocalIndex {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, entry: &ResourceEntry) {
        self.by_content
            .insert((entry.category, entry.content_id.clone()), entry.id.clone());
        self.by_name.insert(
            (entry.category, entry.display_name.clone()),
            entry.id.clone(),
        );
    }

    /// 按内容身份 + 解释复用：内容身份一致即视为可复用（解释已并入 `content_id`）。
    #[must_use]
    pub fn find_by_content(&self, category: ResourceCategory, content_id: &str) -> Option<&str> {
        self.by_content
            .get(&(category, content_id.to_string()))
            .map(String::as_str)
    }

    #[must_use]
    pub fn find_by_name(&self, category: ResourceCategory, name: &str) -> Option<&str> {
        self.by_name
            .get(&(category, name.to_string()))
            .map(String::as_str)
    }
}

/// 预检一份分享派生结果。
///
/// 对每个携带项：先按 (类别, 派生内容身份) 找复用；找不到再看同名异内容；都没有则新增。
/// 环境依赖（字体/模型）单列待办，不阻断。缺依赖的模板结构仍保留。
#[must_use]
pub fn precheck(
    derivation: &ShareDerivation,
    local: &LocalIndex,
    display_names: &BTreeMap<String, String>,
) -> ImportPreview {
    let mut rows = Vec::new();
    for item in &derivation.items {
        let name = display_names
            .get(&item.id)
            .cloned()
            .unwrap_or_else(|| safe_default_name(item));
        let (decision, matched_id, suggested_name, reason) =
            if let Some(id) = local.find_by_content(item.category, &item.derived_content_id) {
                (
                    ImportDecision::Reuse,
                    Some(id.to_string()),
                    name,
                    "import.reuse",
                )
            } else if let Some(_existing) = local.find_by_name(item.category, &name) {
                (
                    ImportDecision::NameConflict,
                    None,
                    format!("{name}（导入）"),
                    "import.name_conflict",
                )
            } else {
                (ImportDecision::Add, None, name, "import.add")
            };
        rows.push(ImportRow {
            item: item.clone(),
            decision,
            matched_id,
            suggested_name,
            reason,
        });
    }
    let preview_key = format!(
        "{}:{}",
        derivation.preview_key,
        rows.iter()
            .map(|r| format!("{}={}", r.item.id, decision_str(r.decision)))
            .collect::<Vec<_>>()
            .join(",")
    );
    ImportPreview {
        format: derivation.format,
        rows,
        pending_dependencies: derivation.dependencies.clone(),
        preview_key,
    }
}

fn decision_str(decision: ImportDecision) -> &'static str {
    match decision {
        ImportDecision::Add => "add",
        ImportDecision::Reuse => "reuse",
        ImportDecision::NameConflict => "conflict",
        ImportDecision::MissingDependency => "missing",
    }
}

fn safe_default_name(item: &ShareItem) -> String {
    let base = item
        .id
        .rsplit(':')
        .next()
        .unwrap_or(&item.id)
        .chars()
        .take(60)
        .collect::<String>();
    if base.is_empty() {
        "导入资源".to_string()
    } else {
        base
    }
}

/// 确认导入：把已确认的行写入目录，取消或失败时原目录不变。
///
/// `confirmed` 是用户确认接受的行 ID 集合（同名冲突可另名加入或跳过）。复用行不写入。
/// 返回新写入的资源 ID 列表；所有校验在写入前完成，避免部分写入。
///
/// # Errors
///
/// 预览键不符（派生结果或决策已变）、确认行不在预览中或写入失败。
pub fn confirm(
    preview: &ImportPreview,
    expected_key: &str,
    confirmed: &BTreeSet<String>,
    mut apply: impl FnMut(&ImportRow) -> Result<(), BundleError>,
) -> Result<Vec<String>, BundleError> {
    if preview.preview_key != expected_key {
        return Err(BundleError::Stale("import_preview_key"));
    }
    // 只接受预览里出现过的行；确认集合里多出的 ID 被忽略，避免写入未预检内容。
    let accepted: Vec<&ImportRow> = preview
        .rows
        .iter()
        .filter(|r| confirmed.contains(&r.item.id))
        .collect();
    let mut written = Vec::new();
    for row in accepted {
        if row.decision == ImportDecision::Reuse
            || row.decision == ImportDecision::MissingDependency
        {
            continue;
        }
        apply(row)?;
        written.push(row.item.id.clone());
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::share_package::ShareDerivation;

    fn share_item(id: &str, cat: ResourceCategory, cid: &str) -> ShareItem {
        ShareItem {
            id: id.to_string(),
            category: cat,
            content_id: cid.to_string(),
            derived_content_id: cid.to_string(),
            carry_payload: true,
            package_path: format!("resources/{id}"),
        }
    }

    fn local_entry(id: &str, cat: ResourceCategory, cid: &str, name: &str) -> ResourceEntry {
        let mut e = ResourceEntry::new(cat, id, cid, name);
        e.id = id.to_string();
        e
    }

    #[test]
    fn precheck_reuses_same_content() {
        let d = ShareDerivation {
            format: 1,
            items: vec![share_item("p1", ResourceCategory::Preset, "cid-p")],
            dependencies: vec![],
            preview_key: "share-a".to_string(),
        };
        let mut local = LocalIndex::new();
        local.insert(&local_entry(
            "local-p",
            ResourceCategory::Preset,
            "cid-p",
            "同名预设",
        ));
        let names = BTreeMap::new();
        let preview = precheck(&d, &local, &names);
        assert_eq!(preview.rows[0].decision, ImportDecision::Reuse);
        assert_eq!(preview.rows[0].matched_id.as_deref(), Some("local-p"));
    }

    #[test]
    fn same_name_different_content_is_conflict() {
        let d = ShareDerivation {
            format: 1,
            items: vec![share_item("l1", ResourceCategory::Lut, "new-cid")],
            dependencies: vec![],
            preview_key: "share-b".to_string(),
        };
        let mut local = LocalIndex::new();
        local.insert(&local_entry(
            "local-l",
            ResourceCategory::Lut,
            "old-cid",
            "电影 LUT",
        ));
        let names = BTreeMap::from([("l1".to_string(), "电影 LUT".to_string())]);
        let preview = precheck(&d, &local, &names);
        assert_eq!(preview.rows[0].decision, ImportDecision::NameConflict);
        assert_eq!(preview.rows[0].suggested_name, "电影 LUT（导入）");
    }

    #[test]
    fn new_content_is_added_and_font_is_pending_dependency() {
        let d = ShareDerivation {
            format: 1,
            items: vec![share_item("t1", ResourceCategory::Template, "cid-t")],
            dependencies: vec!["Serif".to_string()],
            preview_key: "share-c".to_string(),
        };
        let preview = precheck(&d, &LocalIndex::new(), &BTreeMap::new());
        assert_eq!(preview.rows[0].decision, ImportDecision::Add);
        assert_eq!(preview.pending_dependencies, vec!["Serif"]);
    }

    #[test]
    fn confirm_rejects_stale_preview_key() {
        let d = ShareDerivation {
            format: 1,
            items: vec![share_item("p1", ResourceCategory::Preset, "cid-p")],
            dependencies: vec![],
            preview_key: "share-d".to_string(),
        };
        let preview = precheck(&d, &LocalIndex::new(), &BTreeMap::new());
        let confirmed = BTreeSet::from(["p1".to_string()]);
        let result = confirm(&preview, "wrong-key", &confirmed, |_| Ok(()));
        assert!(matches!(
            result,
            Err(BundleError::Stale("import_preview_key"))
        ));
    }

    #[test]
    fn confirm_writes_only_accepted_rows() {
        let d = ShareDerivation {
            format: 1,
            items: vec![
                share_item("p1", ResourceCategory::Preset, "cid-p"),
                share_item("l1", ResourceCategory::Lut, "cid-l"),
            ],
            dependencies: vec![],
            preview_key: "share-e".to_string(),
        };
        let preview = precheck(&d, &LocalIndex::new(), &BTreeMap::new());
        let confirmed = BTreeSet::from(["p1".to_string()]);
        let mut written = Vec::new();
        let result = confirm(&preview, &preview.preview_key.clone(), &confirmed, |row| {
            written.push(row.item.id.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(result, vec!["p1"]);
        assert_eq!(written, vec!["p1"]);
    }

    #[test]
    fn preview_key_changes_with_decisions() {
        let d = ShareDerivation {
            format: 1,
            items: vec![share_item("p1", ResourceCategory::Preset, "cid-p")],
            dependencies: vec![],
            preview_key: "share-f".to_string(),
        };
        let a = precheck(&d, &LocalIndex::new(), &BTreeMap::new());
        let mut local = LocalIndex::new();
        local.insert(&local_entry(
            "local",
            ResourceCategory::Preset,
            "cid-p",
            "n",
        ));
        let b = precheck(&d, &local, &BTreeMap::new());
        assert_ne!(a.preview_key, b.preview_key);
    }
}
