//! V4-03 · 私有暂存的所有权登记与启动清理。
//!
//! 预览清单、创建完整包与副本创建都会在 `backup-staging` 下产生临时快照或目录。
//! 每个操作开始前写一份 `.owner.json`，记录本次档库身份、操作号与可确认归属的路径；
//! 正常退出、取消、失败由 [`OwnedStage`] 的 `Drop` 清理，异常退出留下的记录在启动时
//! 持有工作区锁时统一核对归属并回收。只删除能证明属于本档库、且位于暂存根内部的路径。

use std::path::{Path, PathBuf};

use super::BackupError;

pub const STAGE_DIR: &str = "backup-staging";
pub const OWNER_SUFFIX: &str = ".owner.json";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OwnershipRecord {
    pub op_id: String,
    pub kind: String,
    /// 本档库工作区的规范路径，用于证明归属。
    pub workspace: String,
    pub created_at: i64,
    pub paths: Vec<String>,
}

/// 一次操作拥有的暂存。丢弃即清理；发布接管后调用 [`OwnedStage::release_ownership`]。
#[derive(Debug)]
pub struct OwnedStage {
    stage_root: PathBuf,
    owner_file: PathBuf,
    record: OwnershipRecord,
    released: bool,
}

impl OwnedStage {
    /// 登记一次新的暂存操作。`workspace` 必须是本档库工作区。
    ///
    /// # Errors
    ///
    /// 暂存目录不可创建或归属记录不可写。
    pub fn begin(workspace: &Path, op_id: &str, kind: &str) -> Result<Self, BackupError> {
        let stage_root = workspace.join(STAGE_DIR);
        std::fs::create_dir_all(&stage_root).map_err(|_| BackupError::Io("stage_create"))?;
        let canonical = workspace
            .canonicalize()
            .unwrap_or_else(|_| workspace.to_path_buf());
        let owner_file = stage_root.join(format!("{op_id}{OWNER_SUFFIX}"));
        let record = OwnershipRecord {
            op_id: op_id.to_string(),
            kind: kind.to_string(),
            workspace: canonical.to_string_lossy().to_string(),
            created_at: super::flow::now_secs(),
            paths: Vec::new(),
        };
        let text =
            serde_json::to_string(&record).map_err(|_| BackupError::Io("stage_serialize"))?;
        std::fs::write(&owner_file, text).map_err(|_| BackupError::Io("stage_owner_write"))?;
        Ok(Self {
            stage_root,
            owner_file,
            record,
            released: false,
        })
    }

    /// 登记一个本操作创建的暂存路径；只接受暂存根内部的路径。
    pub fn track(&mut self, path: &Path) {
        if is_within_stage(&self.stage_root, path) {
            let text = path.to_string_lossy().to_string();
            if !self.record.paths.contains(&text) {
                self.record.paths.push(text);
            }
            self.flush();
        }
    }

    /// 最终发布已接管暂存：只删归属记录，不再删除已发布内容。
    pub fn release_ownership(&mut self) {
        self.released = true;
        let _ = std::fs::remove_file(&self.owner_file);
    }

    /// 清理本次归属的全部暂存路径与归属记录。
    pub fn cleanup(&self) {
        for raw in &self.record.paths {
            let path = PathBuf::from(raw);
            if !is_within_stage(&self.stage_root, &path) {
                continue;
            }
            remove_owned(&path);
        }
        let _ = std::fs::remove_file(&self.owner_file);
    }

    fn flush(&self) {
        if let Ok(text) = serde_json::to_string(&self.record) {
            let _ = std::fs::write(&self.owner_file, text);
        }
    }
}

impl Drop for OwnedStage {
    fn drop(&mut self) {
        if !self.released {
            self.cleanup();
        }
    }
}

fn is_within_stage(stage_root: &Path, path: &Path) -> bool {
    path != stage_root && path.starts_with(stage_root)
}

fn remove_owned(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

/// 启动时回收可证明属于本档库已结束操作的遗留暂存；返回清理的路径数。
/// 调用方必须已持有工作区独占锁，确保没有并发操作还在登记路径。
#[must_use]
pub fn cleanup_startup(workspace: &Path) -> usize {
    let stage_root = workspace.join(STAGE_DIR);
    let Ok(entries) = std::fs::read_dir(&stage_root) else {
        return 0;
    };
    let canonical = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf())
        .to_string_lossy()
        .to_string();
    let mut removed = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.ends_with(OWNER_SUFFIX) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            continue;
        };
        let Ok(record) = serde_json::from_str::<OwnershipRecord>(&text) else {
            continue;
        };
        if record.workspace != canonical || record.op_id.is_empty() {
            continue;
        }
        for raw in &record.paths {
            let owned = PathBuf::from(raw);
            if !is_within_stage(&stage_root, &owned) {
                continue;
            }
            remove_owned(&owned);
            removed += 1;
        }
        let _ = std::fs::remove_file(&path);
    }
    removed
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "lc-v403-stage-{tag}-{}-{}",
            std::process::id(),
            super::super::flow::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn dropped_stage_removes_only_its_owned_paths() {
        let root = temp("drop");
        let foreign = root.join(STAGE_DIR).join("foreign.sqlite3");
        std::fs::create_dir_all(foreign.parent().unwrap()).unwrap();
        std::fs::write(&foreign, b"keep").unwrap();
        let snapshot = root.join(STAGE_DIR).join("mine.sqlite3");
        {
            let mut stage = OwnedStage::begin(&root, "op-1", "inventory").unwrap();
            std::fs::write(&snapshot, b"temp").unwrap();
            stage.track(&snapshot);
            stage.track(&root.join("outside.sqlite3"));
        }
        assert!(!snapshot.exists(), "丢弃时回收本次暂存");
        assert!(foreign.exists(), "不碰其他操作的暂存");
        assert_eq!(
            std::fs::read_dir(root.join(STAGE_DIR))
                .unwrap()
                .filter(|e| e
                    .as_ref()
                    .unwrap()
                    .path()
                    .extension()
                    .is_some_and(|x| x == "json"))
                .count(),
            0
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn startup_cleanup_checks_workspace_identity() {
        let root = temp("startup");
        let other = temp("other");
        let stage_root = root.join(STAGE_DIR);
        std::fs::create_dir_all(&stage_root).unwrap();
        let owned = stage_root.join("leftover.sqlite3");
        std::fs::write(&owned, b"temp").unwrap();
        let record = OwnershipRecord {
            op_id: "op-2".into(),
            kind: "inventory".into(),
            workspace: other.to_string_lossy().to_string(),
            created_at: 1,
            paths: vec![owned.to_string_lossy().to_string()],
        };
        std::fs::write(
            stage_root.join(format!("op-2{OWNER_SUFFIX}")),
            serde_json::to_string(&record).unwrap(),
        )
        .unwrap();
        assert_eq!(cleanup_startup(&root), 0, "归属不是本档库时保留文件");
        assert!(owned.exists());
        let mut record = record;
        record.workspace = root.canonicalize().unwrap().to_string_lossy().to_string();
        std::fs::write(
            stage_root.join(format!("op-2{OWNER_SUFFIX}")),
            serde_json::to_string(&record).unwrap(),
        )
        .unwrap();
        assert_eq!(cleanup_startup(&root), 1);
        assert!(!owned.exists());
        std::fs::remove_dir_all(&root).unwrap();
        std::fs::remove_dir_all(&other).unwrap();
    }
}
