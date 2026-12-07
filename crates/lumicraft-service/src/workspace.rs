//! C09 组图清单：临时、有界、稳定排序的一组照片定位。
//!
//! 清单不是第二套文档：它只持有**定位、显示名和浏览状态**。每张图的账本、会话、存档
//! 仍由 `EditorService` 单图链路管理；这里不加载像素、不创建服务实例、不写持久状态。

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::error::ServiceError;

/// 单组去重后的候选上限；超限整个请求被拒，不静默截前 1000 张。
pub const MAX_GROUP_ITEMS: usize = 1000;

/// 目录浅扫时纳入候选的后缀。显式选择的路径不看后缀，按内容识别。
/// C25 起新增 heic（静态 HEIC）；tif/tiff 已在列（堆栈 TIFF）。
const CANDIDATE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "tif", "tiff", "heic", "heif", "nef", "cr2", "cr3", "arw", "raf", "orf",
    "rw2", "dng", "nrw",
];

/// 清单里的一条。路径只留在服务侧，前端只拿到 `photo_id` 与显示名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub photo_id: String,
    pub path: PathBuf,
    pub name: String,
    /// 已知打不开的原因（稳定码），由激活失败填；不影响条目顺序。
    pub failure: Option<String>,
}

/// 线上清单条目：不暴露绝对路径。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryWire {
    pub photo_id: String,
    pub name: String,
    pub failed: bool,
    pub reason: Option<String>,
}

impl WorkspaceEntry {
    #[must_use]
    pub fn wire(&self) -> EntryWire {
        EntryWire {
            photo_id: self.photo_id.clone(),
            name: self.name.clone(),
            failed: self.failure.is_some(),
            reason: self.failure.clone(),
        }
    }
}

/// 一个在途组。退出即丢弃，不持久化。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub entries: Vec<WorkspaceEntry>,
    pub current: Option<String>,
}

impl Workspace {
    #[must_use]
    pub fn wire(&self) -> serde_json::Value {
        serde_json::json!({
            "workspaceId": self.id,
            "currentPhotoId": self.current,
            "entries": self.entries.iter().map(WorkspaceEntry::wire).collect::<Vec<_>>(),
        })
    }

    #[must_use]
    pub fn clone_with_current(&self, photo_id: &str) -> Self {
        let mut next = self.clone();
        next.current = Some(photo_id.to_string());
        next
    }

    #[must_use]
    pub fn find(&self, photo_id: &str) -> Option<&WorkspaceEntry> {
        self.entries.iter().find(|e| e.photo_id == photo_id)
    }

    pub fn mark_failed(&mut self, photo_id: &str, reason: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.photo_id == photo_id) {
            entry.failure = Some(reason.to_string());
        }
    }

    pub fn clear_failure(&mut self, photo_id: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.photo_id == photo_id) {
            entry.failure = None;
        }
    }
}

/// 发现结果：清单加被拒的显式项（路径无法规范化时保留为失败项，不静默丢）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub entries: Vec<WorkspaceEntry>,
    pub rejected: Vec<(String, String)>,
}

/// 从显式文件与浅层目录建候选清单。目录只枚举当前层可见普通文件，不跟随符号链接。
///
/// # Errors
///
/// 候选为空、目录不可读或去重后超过 [`MAX_GROUP_ITEMS`] 时返回错误；超限用
/// `ServiceError::Fault("workspace.too_many")`，调用方据此提示改为选部分照片。
pub fn discover(paths: &[PathBuf], id_prefix: &str) -> Result<Discovery, ServiceError> {
    let mut candidates: Vec<(PathBuf, String)> = Vec::new();
    let mut rejected = Vec::new();
    for path in paths {
        let meta = fs::symlink_metadata(path).map_err(|_| ServiceError::Fault("workspace.open"))?;
        if meta.is_dir() {
            let read = fs::read_dir(path).map_err(|_| ServiceError::Fault("workspace.open"))?;
            for item in read.flatten() {
                let Ok(file_type) = item.file_type() else {
                    continue;
                };
                // 不跟随枚举到的符号链接：目录里的链接不作为候选。
                if !file_type.is_file() {
                    continue;
                }
                let candidate = item.path();
                if !extension_supported(&candidate) {
                    continue;
                }
                let Ok(canonical) = candidate.canonicalize() else {
                    continue;
                };
                candidates.push((canonical, item.file_name().to_string_lossy().to_string()));
            }
        } else if meta.is_file() {
            // 显式项按内容识别，后缀不挡入组；规范化失败留作失败项。
            match path.canonicalize() {
                Ok(canonical) => candidates.push((canonical, display_name(path))),
                Err(_) => rejected.push((display_name(path), "workspace.path".to_string())),
            }
        } else {
            rejected.push((display_name(path), "workspace.open".to_string()));
        }
    }

    let mut seen = std::collections::BTreeSet::new();
    let mut unique: Vec<(PathBuf, String)> = Vec::new();
    for (path, name) in candidates {
        if seen.insert(path.clone()) {
            unique.push((path, name));
        }
    }
    if unique.is_empty() {
        return Err(ServiceError::Fault("workspace.empty"));
    }
    if unique.len() > MAX_GROUP_ITEMS {
        return Err(ServiceError::Fault("workspace.too_many"));
    }
    unique.sort_by(|(a, an), (b, bn)| {
        natural_cmp(an, bn).then_with(|| a.to_string_lossy().cmp(&b.to_string_lossy()))
    });
    let entries = unique
        .into_iter()
        .enumerate()
        .map(|(i, (path, name))| WorkspaceEntry {
            photo_id: format!("{id_prefix}p{}", i + 1),
            path,
            name,
            failure: None,
        })
        .collect();
    Ok(Discovery { entries, rejected })
}

fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().to_string(),
        |s| s.to_string_lossy().to_string(),
    )
}

fn extension_supported(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            CANDIDATE_EXTENSIONS
                .iter()
                .any(|candidate| ext.eq_ignore_ascii_case(candidate))
        })
}

/// 文件名自然序：忽略大小写，数字段按数值比较；同序由完整路径打破平局。
fn natural_cmp(a: &str, b: &str) -> Ordering {
    let left: Vec<char> = a.to_lowercase().chars().collect();
    let right: Vec<char> = b.to_lowercase().chars().collect();
    let (mut i, mut j) = (0, 0);
    while i < left.len() && j < right.len() {
        if left[i].is_ascii_digit() && right[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < left.len() && left[i].is_ascii_digit() {
                i += 1;
            }
            while j < right.len() && right[j].is_ascii_digit() {
                j += 1;
            }
            let li = left[si..i]
                .iter()
                .skip_while(|c| **c == '0')
                .collect::<Vec<_>>();
            let lj = right[sj..j]
                .iter()
                .skip_while(|c| **c == '0')
                .collect::<Vec<_>>();
            let numeric = li.len().cmp(&lj.len()).then_with(|| li.cmp(&lj));
            let zeros = (i - si).cmp(&(j - sj));
            let order = numeric.then(zeros);
            if order != Ordering::Equal {
                return order;
            }
        } else {
            let order = left[i].cmp(&right[j]);
            if order != Ordering::Equal {
                return order;
            }
            i += 1;
            j += 1;
        }
    }
    left.len().cmp(&right.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lumicraft-c09-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file(dir: &Path, name: &str) {
        fs::write(dir.join(name), b"not an image").unwrap();
    }

    fn ids(discovery: &Discovery) -> Vec<String> {
        discovery.entries.iter().map(|e| e.name.clone()).collect()
    }

    #[test]
    fn natural_order_ignores_case_and_orders_numeric_runs() {
        let mut names = vec!["img10.png", "IMG2.png", "img1.png", "a.png"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, vec!["a.png", "img1.png", "IMG2.png", "img10.png"]);
    }

    #[test]
    fn shallow_directory_keeps_stable_order_and_skips_non_candidates() {
        let root = temp_dir("shallow");
        fs::create_dir_all(root.join("sub")).unwrap();
        for name in ["b10.png", "B2.JPG", "a1.tif", "notes.txt"] {
            file(&root, name);
        }
        file(&root.join("sub"), "inner.png");
        std::os::unix::fs::symlink(root.join("a1.tif"), root.join("alias.png")).unwrap();
        let found = discover(std::slice::from_ref(&root), "w1-").unwrap();
        assert_eq!(ids(&found), vec!["a1.tif", "B2.JPG", "b10.png"]);
        assert!(found.entries.iter().all(|e| e.photo_id.starts_with("w1-")));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn explicit_files_ignore_suffix_and_deduplicate_by_canonical_path() {
        let root = temp_dir("explicit");
        file(&root, "weird.dat");
        file(&root, "plain.png");
        let found = discover(
            &[
                root.join("weird.dat"),
                root.join("plain.png"),
                root.join("./weird.dat"),
            ],
            "w2-",
        )
        .unwrap();
        assert_eq!(found.entries.len(), 2);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn empty_and_over_limit_groups_are_rejected_whole() {
        let root = temp_dir("empty");
        let err = discover(std::slice::from_ref(&root), "w3-").unwrap_err();
        assert_eq!(err.stable_code(), "service.fault.workspace.empty");
        let over = temp_dir("over");
        for i in 0..=MAX_GROUP_ITEMS {
            file(&over, &format!("{i:04}.png"));
        }
        let err = discover(std::slice::from_ref(&over), "w4-").unwrap_err();
        assert_eq!(err.stable_code(), "service.fault.workspace.too_many");
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(over).unwrap();
    }
}
