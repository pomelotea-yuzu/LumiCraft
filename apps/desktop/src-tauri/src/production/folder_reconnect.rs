// V3-05/4.2 · 文件夹浏览范围重连：路径/文件名只用来找候选，内容摘要决定是否接回。
// 指纹在打开成功时记录（相对路径 + 内容摘要），目录搬移后按相对路径在新根下核对，
// 逐项区分 match / mismatch / missing / unverified，确认后只更新最近使用入口的路径引用。
// 不建编辑档案、不改标记与配对、不写修图历史。

use super::*;
use lumicraft_io::{ReadOnlyInput, VerifiedBytes};
use serde::{Deserialize, Serialize};

/// 一名成员的指纹（相对目录根的原生路径文本 + 内容摘要十六进制）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderMember {
    pub rel: String,
    pub sha256: String,
}

fn sha_of(path: &Path) -> Result<String, String> {
    let input = ReadOnlyInput::open(path, lumicraft_io::DEFAULT_MAX_SOURCE_BYTES)
        .map_err(|e| format!("{e:?}"))?;
    Ok(VerifiedBytes::establish(input).identity().as_hex())
}

/// 纯逻辑：按相对路径把旧成员与新目录成员对齐，给出逐项核对结果。
/// `new_index` 为相对路径 → 新摘要；旧成员摘要缺失视为未核实（unverified）。
fn plan_match(
    old: &[FolderMember],
    new_index: &std::collections::BTreeMap<String, String>,
) -> Vec<serde_json::Value> {
    old.iter()
        .map(|m| {
            let outcome = if m.sha256.is_empty() {
                "unverified"
            } else {
                match new_index.get(&m.rel) {
                    None => "missing",
                    Some(sha) if sha.eq_ignore_ascii_case(&m.sha256) => "match",
                    Some(_) => "mismatch",
                }
            };
            serde_json::json!({
                "rel": m.rel,
                "sha256": m.sha256,
                "outcome": outcome,
            })
        })
        .collect()
}

/// 记录文件夹时取一份成员指纹（只取目录浅层候选，逐项算摘要）。
/// 供 Tauri 命令与「重连后重取指纹」共用。
pub(crate) fn fingerprint(path: &str) -> Result<Vec<FolderMember>, String> {
    let root = std::fs::canonicalize(path).map_err(|e| format!("{e:?}"))?;
    let discovery = lumicraft_service::discover(std::slice::from_ref(&root), "fp-")
        .map_err(|e| format!("{e:?}"))?;
    let mut members = Vec::new();
    for entry in &discovery.entries {
        if entry.failure.is_some() {
            continue;
        }
        let rel = entry
            .path
            .strip_prefix(&root)
            .unwrap_or(&entry.path)
            .to_string_lossy()
            .to_string();
        match sha_of(&entry.path) {
            Ok(sha) => members.push(FolderMember { rel, sha256: sha }),
            // 单个读失败留未核实占位，不让整份指纹失败。
            Err(_) => members.push(FolderMember {
                rel,
                sha256: String::new(),
            }),
        }
    }
    Ok(members)
}

/// 记录文件夹时取成员指纹（Tauri 命令包装）。
#[tauri::command]
pub fn prod_folder_fingerprint(
    _state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    serde_json::to_value(fingerprint(&path)?).map_err(|e| e.to_string())
}

/// 定位新目录后按相对路径核对旧指纹，返回逐项结果供界面确认（只读、不提交）。
#[tauri::command]
pub fn prod_folder_reconnect_plan(
    state: State<'_, ProdState>,
    members: Vec<FolderMember>,
    new_root: String,
) -> Result<serde_json::Value, String> {
    let _ = &state;
    let root = std::fs::canonicalize(&new_root).map_err(|e| format!("{e:?}"))?;
    let discovery = lumicraft_service::discover(std::slice::from_ref(&root), "rc-")
        .map_err(|e| format!("{e:?}"))?;
    let mut index = std::collections::BTreeMap::new();
    for entry in &discovery.entries {
        if entry.failure.is_some() {
            continue;
        }
        let rel = entry
            .path
            .strip_prefix(&root)
            .unwrap_or(&entry.path)
            .to_string_lossy()
            .to_string();
        // 目标冲突：同一相对路径出现两份，按不匹配处理，绝不任选其一。
        match index.entry(rel) {
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(sha_of(&entry.path).unwrap_or_default());
            }
            std::collections::btree_map::Entry::Occupied(mut o) => {
                o.insert(String::new());
            }
        }
    }
    let results = plan_match(&members, &index);
    let matched = results.iter().filter(|r| r["outcome"] == "match").count();
    Ok(serde_json::json!({
        "newRoot": root.to_string_lossy().to_string(),
        "results": results,
        "matched": matched,
        "total": members.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_distinguishes_match_mismatch_missing_unverified() {
        let old = vec![
            FolderMember {
                rel: "a.jpg".into(),
                sha256: "AA".into(),
            },
            FolderMember {
                rel: "b.jpg".into(),
                sha256: "BB".into(),
            },
            FolderMember {
                rel: "c.jpg".into(),
                sha256: "CC".into(),
            },
            FolderMember {
                rel: "d.jpg".into(),
                sha256: "".into(),
            },
        ];
        let mut new = std::collections::BTreeMap::new();
        new.insert("a.jpg".into(), "aa".into()); // 大小写不敏感命中
        new.insert("b.jpg".into(), "XX".into()); // 内容变了
        // c 缺失；d 旧摘要空
        let out = plan_match(&old, &new);
        assert_eq!(out[0]["outcome"], "match");
        assert_eq!(out[1]["outcome"], "mismatch");
        assert_eq!(out[2]["outcome"], "missing");
        assert_eq!(out[3]["outcome"], "unverified");
    }
}
