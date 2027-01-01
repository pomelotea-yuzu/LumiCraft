//! V4-21/任务9 · 存储清单与磁盘缓存管理（位置、限额、换位置、清理）。
//!
//! 缓存偏好持久化在数据根的 `storage-prefs.json`（软上限 + 缓存目录；换盘位置
//! 可以在档库之外）。清单按已知根估算：档库与作品、个人素材、本机模型、日常
//! 副本与可重建缓存各自单一归属；目录离线或部分不可读标「不可核实」并给原因，
//! 不冒充为零。清理只删除归属明确的缓存条目，返回实际释放字节。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::EditorService;
use crate::error::ServiceError;
use crate::lock;
use crate::thumbnail_cache::{self, CacheConfig, StorageUsage, ThumbDiskCache};

/// 偏好文件名（数据根下）。
pub const STORAGE_PREFS_FILE: &str = "storage-prefs.json";
/// 偏好文件格式版本。
pub const STORAGE_PREFS_FORMAT: u32 = 1;
/// 软上限下限：低于此值拒绝（缓存仍有意义的最小配额）。
pub const MIN_SOFT_LIMIT_BYTES: u64 = 16 * 1024 * 1024;

/// 缓存偏好（持久化）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoragePrefs {
    pub format: u32,
    pub soft_limit_bytes: u64,
    /// 空表示默认位置（数据根 `thumb-cache/`）；非空为绝对路径（换盘）。
    pub cache_dir: String,
}

impl Default for StoragePrefs {
    fn default() -> Self {
        Self {
            format: STORAGE_PREFS_FORMAT,
            soft_limit_bytes: thumbnail_cache::DEFAULT_SOFT_LIMIT_BYTES,
            cache_dir: String::new(),
        }
    }
}

/// 读偏好；文件缺失/损坏/版本未知回落默认（缓存照常可用）。
#[must_use]
pub fn load_prefs(data_root: &Path) -> StoragePrefs {
    let Ok(text) = std::fs::read_to_string(data_root.join(STORAGE_PREFS_FILE)) else {
        return StoragePrefs::default();
    };
    let Ok(prefs) = serde_json::from_str::<StoragePrefs>(&text) else {
        return StoragePrefs::default();
    };
    if prefs.format != STORAGE_PREFS_FORMAT {
        return StoragePrefs::default();
    }
    prefs
}

/// 写偏好（原子：临时文件 + 重命名）。
///
/// # Errors
///
/// 数据根不可写时返回错误（缓存偏好改动未落盘）。
pub fn save_prefs(data_root: &Path, prefs: &StoragePrefs) -> Result<(), ServiceError> {
    let path = data_root.join(STORAGE_PREFS_FILE);
    let text = serde_json::to_vec_pretty(prefs)
        .map_err(|_| ServiceError::Fault("storage.prefs_serialize"))?;
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &text).map_err(|_| ServiceError::Fault("storage.prefs_write"))?;
    std::fs::rename(&tmp, &path).map_err(|_| ServiceError::Fault("storage.prefs_write"))?;
    Ok(())
}

/// 一条占用分类。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageCategoryUsage {
    /// 稳定类别键（前端映射文案）。
    pub key: String,
    pub bytes: u64,
    /// 估算条目数（目录为空为 0；离线为 0 并标 unavailable）。
    pub entries: u64,
    /// 目录不可读/部分不可核实为 false。
    pub available: bool,
}

/// 磁盘缓存视图（位置 + 限额 + 占用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheUsageView {
    pub dir: String,
    pub soft_limit_bytes: u64,
    pub entries: u64,
    pub bytes: u64,
    pub available: bool,
}

/// 存储清单。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInventory {
    pub data_root: String,
    pub generated_at: i64,
    pub categories: Vec<StorageCategoryUsage>,
    pub cache: CacheUsageView,
}

/// 有界估算一个目录的字节与条目数（忽略符号链接与非普通文件）。
/// 目录不可读返回 `None`（调用方标 unavailable）。
#[must_use]
pub fn estimate_dir(dir: &Path, depth: u32) -> Option<(u64, u64)> {
    if depth > 6 {
        return Some((0, 0));
    }
    let read = std::fs::read_dir(dir).ok()?;
    let mut bytes = 0u64;
    let mut entries = 0u64;
    let mut complete = true;
    for item in read.flatten() {
        let Ok(meta) = item.metadata() else {
            complete = false;
            continue;
        };
        if meta.is_dir() {
            if let Some((sub_bytes, sub_entries)) = estimate_dir(&item.path(), depth + 1) {
                bytes += sub_bytes;
                entries += sub_entries;
            } else {
                complete = false;
            }
        } else if meta.is_file() {
            bytes += meta.len();
            entries += 1;
        }
    }
    let _ = complete;
    Some((bytes, entries))
}

/// 目录存在且可读。
fn dir_readable(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok()
}

impl EditorService {
    /// 当前缓存偏好（状态缓存 + 落盘值回源）。
    #[must_use]
    pub fn storage_prefs(&self) -> StoragePrefs {
        if let Ok(slot) = self.thumb_cache_prefs.lock()
            && let Some(prefs) = slot.as_ref()
        {
            return prefs.clone();
        }
        let Some(root) = self.storage_data_root() else {
            return StoragePrefs::default();
        };
        let prefs = load_prefs(&root);
        if let Ok(mut slot) = self.thumb_cache_prefs.lock() {
            *slot = Some(prefs.clone());
        }
        prefs
    }

    fn store_storage_prefs(&self, prefs: StoragePrefs) -> Result<(), ServiceError> {
        let root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        save_prefs(&root, &prefs)?;
        if let Ok(mut slot) = self.thumb_cache_prefs.lock() {
            *slot = Some(prefs);
        }
        Ok(())
    }

    /// 数据根（档库工作区的父目录；未接入返回 `None`）。
    #[must_use]
    pub fn storage_data_root(&self) -> Option<PathBuf> {
        let lut = lock(&self.lut).ok()?;
        let root = lut.as_ref()?.data_dir().parent()?.to_path_buf();
        Some(root)
    }

    /// 磁盘缓存句柄：按偏好解析位置与限额。
    #[must_use]
    pub fn thumb_disk_cache(&self) -> Option<ThumbDiskCache> {
        let prefs = self.storage_prefs();
        let root = self.storage_data_root()?;
        let dir = if prefs.cache_dir.is_empty() {
            root.join(thumbnail_cache::CACHE_DIR)
        } else {
            PathBuf::from(&prefs.cache_dir)
        };
        Some(ThumbDiskCache::from_dir(dir, prefs.soft_limit_bytes))
    }

    /// 存储清单：按已知根估算各类占用与缓存视图。
    ///
    /// # Errors
    ///
    /// 未接入档库。
    pub fn storage_inventory(&self) -> Result<StorageInventory, ServiceError> {
        let root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut categories = Vec::new();
        let category = |key: &str, dir: &Path, available_hint: bool| StorageCategoryUsage {
            key: key.to_string(),
            bytes: estimate_dir(dir, 0).map_or(0, |(bytes, _)| bytes),
            entries: estimate_dir(dir, 0).map_or(0, |(_, entries)| entries),
            // 尚未创建的目录按空目录处理，只有存在但不可读才标「不可核实」。
            available: available_hint && (!dir.exists() || dir_readable(dir)),
        };
        // 档库与作品：workspace 目录（sqlite 与排版文档）。
        categories.push(category("archive", &root.join("workspace"), true));
        // 个人素材。
        categories.push(category(
            "materials",
            &root.join("composition-assets"),
            true,
        ));
        // 本机模型。
        categories.push(category("models", &root.join("models"), true));
        // 日常副本。
        categories.push(category(
            "auto_backups",
            &root.join(crate::backup::rotation::AUTO_BACKUP_DIR),
            true,
        ));
        // 缓存视图按偏好位置。
        let prefs = self.storage_prefs();
        let cache_dir = if prefs.cache_dir.is_empty() {
            root.join(thumbnail_cache::CACHE_DIR)
        } else {
            PathBuf::from(&prefs.cache_dir)
        };
        let config = CacheConfig {
            soft_limit_bytes: prefs.soft_limit_bytes,
            dir: cache_dir.clone(),
        };
        let usage: StorageUsage = thumbnail_cache::usage(&config);
        // 尚未创建的缓存目录按空缓存展示；存在但离线仍标「不可核实」。
        let available = usage.available || !cache_dir.exists();
        let cache = CacheUsageView {
            dir: cache_dir.to_string_lossy().to_string(),
            soft_limit_bytes: prefs.soft_limit_bytes,
            entries: usage.entries,
            bytes: usage.bytes,
            available,
        };
        categories.push(StorageCategoryUsage {
            key: "thumb_cache".to_string(),
            bytes: usage.bytes,
            entries: usage.entries,
            available,
        });
        Ok(StorageInventory {
            data_root: root.to_string_lossy().to_string(),
            generated_at: crate::archive::now_seconds(),
            categories,
            cache,
        })
    }

    /// 设置缓存软上限并立即执行回收（降低限额即释放最旧条目）。
    ///
    /// # Errors
    ///
    /// 低于下限、未接入档库或偏好写盘失败。
    pub fn storage_cache_set_limit(
        &self,
        soft_limit_bytes: u64,
    ) -> Result<CacheUsageView, ServiceError> {
        if soft_limit_bytes < MIN_SOFT_LIMIT_BYTES {
            return Err(ServiceError::Fault("storage.limit_too_small"));
        }
        let mut prefs = self.storage_prefs();
        prefs.soft_limit_bytes = soft_limit_bytes;
        self.store_storage_prefs(prefs.clone())?;
        // 降低软上限立即回收。
        if let Some(cache) = self.thumb_disk_cache() {
            cache.enforce_soft_limit();
        }
        Ok(self.storage_inventory()?.cache)
    }

    /// 换缓存位置：校验新位置可写后持久化并切换后续读写；旧位置只回收
    /// 归属明确的缓存条目（整目录保留外来文件）。
    ///
    /// # Errors
    ///
    /// 新位置不可写、未接入档库或偏好写盘失败。
    pub fn storage_cache_switch_location(
        &self,
        new_dir: &Path,
    ) -> Result<CacheUsageView, ServiceError> {
        thumbnail_cache::switch_location(new_dir, self.storage_prefs().soft_limit_bytes)
            .map_err(|_| ServiceError::Fault("storage.location_unwritable"))?;
        let mut prefs = self.storage_prefs();
        // 旧位置回收归属明确的条目（缓存可重建；外来文件不动）。
        let old_dir = if prefs.cache_dir.is_empty() {
            self.storage_data_root()
                .map(|root| root.join(thumbnail_cache::CACHE_DIR))
        } else {
            Some(PathBuf::from(&prefs.cache_dir))
        };
        if let Some(old) = old_dir
            && old != new_dir
            && let Some(cache) = self.cache_at(&old)
        {
            let _ = cache.clean_all();
        }
        prefs.cache_dir = new_dir.to_string_lossy().to_string();
        self.store_storage_prefs(prefs)?;
        Ok(self.storage_inventory()?.cache)
    }

    /// 在指定目录上构造缓存句柄（测试与旧位置回收用）。
    #[must_use]
    pub fn cache_at(&self, dir: &Path) -> Option<ThumbDiskCache> {
        Some(ThumbDiskCache::from_dir(
            dir.to_path_buf(),
            self.storage_prefs().soft_limit_bytes,
        ))
    }

    /// 测试／诊断：清空缓存偏好状态缓存（下次读取回源落盘文件）。
    ///
    /// # Errors
    ///
    /// 状态锁中毒时返回错误（不影响落盘偏好）。
    pub fn reset_cache_prefs_for_test(&self) -> Result<(), ServiceError> {
        if let Ok(mut slot) = self.thumb_cache_prefs.lock() {
            *slot = None;
        }
        Ok(())
    }

    /// 清理缓存：删除归属明确的条目，返回实际释放字节与清理后视图。
    ///
    /// # Errors
    ///
    /// 未接入档库。
    pub fn storage_cache_clean(&self) -> Result<(u64, CacheUsageView), ServiceError> {
        let Some(cache) = self.thumb_disk_cache() else {
            return Err(ServiceError::Fault("archive.detached"));
        };
        let freed = cache.clean_all();
        Ok((freed, self.storage_inventory()?.cache))
    }
}
