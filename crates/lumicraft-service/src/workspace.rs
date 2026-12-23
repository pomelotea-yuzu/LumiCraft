//! C09 组图清单：临时、有界、稳定排序的一组照片定位。
//!
//! 清单不是第二套文档：它只持有**定位、显示名和浏览状态**。每张图的账本、会话、存档
//! 仍由 `EditorService` 单图链路管理；这里不加载像素、不创建服务实例、不写持久状态。

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::archive::SourceBinding;
use crate::error::ServiceError;

/// 单组去重后的候选上限；超限整个请求被拒，不静默截前 1000 张。
pub const MAX_GROUP_ITEMS: usize = 1000;

/// 目录浅扫时纳入候选的后缀。显式选择的路径不看后缀，按内容识别。
/// C25 起新增 heic（静态 HEIC）；tif/tiff 已在列（堆栈 TIFF）。
const CANDIDATE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "tif", "tiff", "heic", "heif",
    // V3-05/1.2：静态 WebP/AVIF 进入候选（动画/序列由内容分流拒绝）。
    "webp", "avif", "nef", "cr2", "cr3", "arw", "raf", "orf", "rw2", "dng", "nrw",
];

/// 清单里的一条。路径只留在服务侧，前端只拿到 `photo_id` 与显示名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub photo_id: String,
    pub path: PathBuf,
    pub name: String,
    /// 已知打不开的原因（稳定码），由激活失败填；不影响条目顺序。
    pub failure: Option<String>,
    /// C27：一次成功的正式验源后保留的可信绑定，切图不丢，保存项目直接复用。
    pub verified_binding: Option<SourceBinding>,
    /// C27：从项目恢复时的预期身份。实际读取前必须核对同一份字节，绝不降为普通路径。
    pub expected_binding: Option<SourceBinding>,
    /// C27：项目内稳定成员 ID；临时组为空。
    pub member_id: Option<String>,
    /// C27：目录项目内相对候选路径；逐张定位项目为空。
    pub rel_path: Option<PathBuf>,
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

/// 打开来源。决定本次星标初值：只有手选多张按去重入组条目打星；目录与单张不打星。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenSource {
    /// 单张直接开，不含组图星标。
    Single,
    /// 从目录打开：当前层候选全部入组，不自动打星。
    Directory,
    /// 显式多选文件：去重后按入组条目打本次星标。
    Files,
}

/// 一个在途组。退出即丢弃，不持久化。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub entries: Vec<WorkspaceEntry>,
    pub current: Option<String>,
    /// 本次星标的**有序**照片 ID（跟随 entries 顺序），与勾选彼此独立。
    pub stars: Vec<String>,
    /// 星标变更代次：每次实际增/删递增；出片接纳用它钉住范围代次。
    pub star_generation: u64,
    /// C27：本项目目录来源提示；逐张项目为空。目录定位只按成员的相对候选匹配。
    pub root_path: Option<PathBuf>,
    /// C27：来源项目 ID；临时组为空。
    pub project_id: Option<String>,
    /// C27：项目目录绑定代次；重连成功后递增，使旧清单准备与旧票失效。
    pub binding_generation: u64,
    /// C27：项目状态（星标／上次位置）代次，供条件写。
    pub state_generation: u64,
}

impl Workspace {
    /// 建一个临时组（无项目）。C22 现有入口统一走这里，避免逐个字段初始化漏掉 C27 新字段。
    #[must_use]
    pub fn temporary(id: String, entries: Vec<WorkspaceEntry>, current: Option<String>) -> Self {
        Self {
            id,
            entries,
            current,
            stars: Vec::new(),
            star_generation: 0,
            root_path: None,
            project_id: None,
            binding_generation: 0,
            state_generation: 0,
        }
    }

    /// 一次成功验源后把可信绑定记到成员条目；后续切图与保存项目都复用，不重读摘要。
    pub fn record_verified_binding(&mut self, photo_id: &str, binding: SourceBinding) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.photo_id == photo_id) {
            entry.verified_binding = Some(binding);
        }
    }

    #[must_use]
    pub fn wire(&self) -> serde_json::Value {
        serde_json::json!({
            "workspaceId": self.id,
            "currentPhotoId": self.current,
            "entries": self.entries.iter().map(WorkspaceEntry::wire).collect::<Vec<_>>(),
            "starIds": self.stars,
            "starGeneration": self.star_generation,
            "projectId": self.project_id,
            "bindingGeneration": self.binding_generation,
            "stateGeneration": self.state_generation,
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

    /// 按规范路径定位成员（配对共享目标按绑定归属当前清单时使用）。
    #[must_use]
    pub fn find_by_path(&self, path: &Path) -> Option<&WorkspaceEntry> {
        self.entries.iter().find(|e| e.path == path)
    }

    /// 本次星标初始化：入组条目去重且有序。只由成功开组建组时调用。
    #[must_use]
    pub fn with_initial_stars(mut self, ids: impl IntoIterator<Item = String>) -> Self {
        let id_set: std::collections::BTreeSet<String> = ids.into_iter().collect();
        self.stars = self
            .entries
            .iter()
            .filter(|e| id_set.contains(&e.photo_id))
            .map(|e| e.photo_id.clone())
            .collect();
        self.star_generation = u64::from(!self.stars.is_empty());
        self
    }

    /// 打星／取消星标：核对组与成员，实际变化才递增代次。返回是否变化。
    pub fn set_star(&mut self, photo_id: &str, starred: bool) -> bool {
        if self.find(photo_id).is_none() {
            return false;
        }
        let present = self.stars.iter().any(|id| id == photo_id);
        if present == starred {
            return false;
        }
        if starred {
            // 保持与 entries 相同的稳定顺序，不以点击顺序打乱导出与展示。
            let pos = self
                .entries
                .iter()
                .position(|e| e.photo_id == photo_id)
                .unwrap_or(usize::MAX);
            let insert_at = self
                .stars
                .iter()
                .position(|id| {
                    self.entries
                        .iter()
                        .position(|e| e.photo_id == *id)
                        .unwrap_or(usize::MAX)
                        > pos
                })
                .unwrap_or(self.stars.len());
            self.stars.insert(insert_at, photo_id.to_string());
        } else {
            self.stars.retain(|id| id != photo_id);
        }
        self.star_generation = self.star_generation.saturating_add(1);
        true
    }

    #[must_use]
    pub fn is_starred(&self, photo_id: &str) -> bool {
        self.stars.iter().any(|id| id == photo_id)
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
    discover_with_limit(paths, id_prefix, Some(MAX_GROUP_ITEMS))
}

/// V3-05/2.1：浏览入口用无硬上限的发现（大目录以分页与有界队列承载，不整批拒绝）。
/// `limit=None` 表示不设条目上限；仍保持去重、自然序与逐项错误保留。
///
/// # Errors
///
/// 候选为空、目录不可读或超过给定 `limit` 时返回错误（同 [`discover`]）。
pub fn discover_with_limit(
    paths: &[PathBuf],
    id_prefix: &str,
    limit: Option<usize>,
) -> Result<Discovery, ServiceError> {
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
    if limit.is_some_and(|max| unique.len() > max) {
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
            verified_binding: None,
            expected_binding: None,
            member_id: None,
            rel_path: None,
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
    fn c22_star_initialization_is_ordered_and_mutation_bumps_generation() {
        let root = temp_dir("stars");
        for name in ["a.png", "b.png", "c.png"] {
            file(&root, name);
        }
        let found = discover(std::slice::from_ref(&root), "w-").unwrap();
        let entries = found.entries;
        let ids: Vec<String> = entries.iter().map(|e| e.photo_id.clone()).collect();
        let empty = Workspace {
            id: "w1".into(),
            entries: entries.clone(),
            current: Some(ids[0].clone()),
            stars: Vec::new(),
            star_generation: 0,
            root_path: None,
            project_id: None,
            binding_generation: 0,
            state_generation: 0,
        };
        assert_eq!(empty.stars, Vec::<String>::new());
        assert_eq!(empty.star_generation, 0);

        // 手选多张：按入组顺序打星，与传入顺序无关，代次从 1 起。
        let seeded = Workspace {
            id: "w1".into(),
            entries: entries.clone(),
            current: Some(ids[0].clone()),
            stars: Vec::new(),
            star_generation: 0,
            root_path: None,
            project_id: None,
            binding_generation: 0,
            state_generation: 0,
        }
        .with_initial_stars([ids[2].clone(), ids[0].clone(), ids[2].clone()]);
        assert_eq!(seeded.stars, vec![ids[0].clone(), ids[2].clone()]);
        assert_eq!(seeded.star_generation, 1);
        assert!(seeded.is_starred(&ids[0]));
        assert!(!seeded.is_starred(&ids[1]));

        // 幂等点击不改代次；增删各递增一次；未知成员被拒。
        let mut seeded = seeded;
        assert!(!seeded.set_star(&ids[0], true));
        assert_eq!(seeded.star_generation, 1);
        assert!(seeded.set_star(&ids[1], true));
        assert_eq!(
            seeded.stars,
            vec![ids[0].clone(), ids[1].clone(), ids[2].clone()]
        );
        assert_eq!(seeded.star_generation, 2);
        assert!(seeded.set_star(&ids[0], false));
        assert_eq!(seeded.stars, vec![ids[1].clone(), ids[2].clone()]);
        assert_eq!(seeded.star_generation, 3);
        assert!(!seeded.set_star("missing", true));
        assert_eq!(seeded.star_generation, 3);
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
