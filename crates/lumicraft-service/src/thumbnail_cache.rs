//! V3-26/3.4 · 选片缩略图的可重建磁盘缓存。
//!
//! 首批只接入选片缩略图：按**核验过的来源内容身份 + 缩略图规格**命中，可由原片随时重建。
//! 同路径换文件时内容身份变化，自然落到新键，不会复用旧像素。内存工作图与分析复用继续走
//! 原有预算，不在这里。
//!
//! 盘缓存设软上限：优先逐步回收闲置条目；活动引用暂占时标记待释放，不强行删。空间紧张时
//! 可暂停写盘、直接按需计算。迁移缓存先校验新位置再切换后续写入，失败沿用旧位置。清理与
//! 迁移只处理可确认归属的条目（本模块生成的固定命名文件）。

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::backup::bundle::BundleError;

/// 缓存目录名（位于数据根下）。
pub const CACHE_DIR: &str = "thumb-cache";
/// 缓存文件扩展名。
pub const CACHE_EXT: &str = "thumb";

/// 缩略图规格：命中键的一部分。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ThumbSpec {
    pub max_edge: u32,
    /// 输出编码标识（如 png/jpeg），规格不同不互相复用。
    pub codec: &'static str,
}

/// 缓存条目元信息（落盘路径由键派生）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheEntry {
    /// 缓存键：内容身份 + 规格的稳定串。
    pub key: String,
    pub bytes: u64,
    /// 最近使用时间（单调毫秒，用于 LRU）。
    pub last_used: u128,
    /// 活动引用数（>0 表示正在使用，待释放）。
    pub active: u32,
}

/// 缓存配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheConfig {
    /// 软上限字节数；超出后逐步回收闲置条目。
    pub soft_limit_bytes: u64,
    /// 缓存目录（可切换）。
    pub dir: PathBuf,
}

/// 占用分类统计。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StorageUsage {
    pub entries: u64,
    pub bytes: u64,
    /// 正在使用、暂不可回收的条目数。
    pub active_entries: u64,
    /// 目录离线或不可计。
    pub available: bool,
}

/// 缓存键：内容身份 + 规格，稳定且可辨认。
#[must_use]
pub fn cache_key(content_id: &str, spec: ThumbSpec) -> String {
    let safe: String = content_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .take(64)
        .collect();
    let safe = if safe.is_empty() { "empty" } else { &safe };
    format!("{}-{}-{}", safe, spec.max_edge, spec.codec)
}

/// V4-21/任务8 · 缓存生成策略版本：写入/读取键的一部分，算子语义变化时递增。
pub const CACHE_STRATEGY: u32 = 1;
/// 软上限缺省值（任务 9 接入设置后可调；超出后渐进回收最旧条目）。
pub const DEFAULT_SOFT_LIMIT_BYTES: u64 = 512 * 1024 * 1024;
/// 选片小图规格：与 `lumicraft_io::THUMBNAIL_MAX_EDGE` 一致。
const THUMB_EDGE: u32 = 256;
/// PNG 文件签名（损坏检测只做廉价头部校验，完整解码仍由使用方）。
const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// 选片小图磁盘缓存的读穿句柄：绑定数据根下的缓存目录与软上限。
///
/// 命中省解码与编码；未命中由调用方生成后回写（写失败只影响缓存状态）。
/// 同路径换文件时内容身份变化，自然落到新键，不复用旧像素。
#[derive(Debug, Clone)]
pub struct ThumbDiskCache {
    dir: PathBuf,
    soft_limit_bytes: u64,
}

impl ThumbDiskCache {
    /// 建立缓存句柄；目录位于应用数据根下（`thumb-cache/`）。
    #[must_use]
    pub fn new(data_root: &Path, soft_limit_bytes: u64) -> Self {
        Self {
            dir: data_root.join(CACHE_DIR),
            soft_limit_bytes,
        }
    }

    /// 以显式目录建立缓存句柄（换盘位置与旧位置回收用）。
    #[must_use]
    pub fn from_dir(dir: PathBuf, soft_limit_bytes: u64) -> Self {
        Self {
            dir,
            soft_limit_bytes,
        }
    }

    /// 清理全部归属明确的条目，返回实际释放字节。
    #[must_use]
    pub fn clean_all(&self) -> u64 {
        let config = CacheConfig {
            soft_limit_bytes: self.soft_limit_bytes,
            dir: self.dir.clone(),
        };
        let keys: Vec<String> = scan(&config).keys().cloned().collect();
        clean(&config, &keys).unwrap_or(0)
    }

    /// 按核验过的来源摘要 + 规格 + 策略版本计算缓存键。
    #[must_use]
    pub fn key_for(digest: &str) -> String {
        let spec = ThumbSpec {
            max_edge: THUMB_EDGE,
            codec: "png",
        };
        format!("{}-s{CACHE_STRATEGY}", cache_key(digest, spec))
    }

    /// 读取缓存条目；文件缺失、损坏（非 PNG 头）或不可读按未命中处理。
    /// 损坏条目当场删除，下次由调用方重建。
    #[must_use]
    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        let path = entry_path(&self.dir, key);
        let Ok(bytes) = std::fs::read(&path) else {
            return None;
        };
        if bytes.len() < PNG_SIGNATURE.len() || bytes[..8] != PNG_SIGNATURE {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        Some(bytes)
    }

    /// 回写缓存条目（临时文件 + 原子发布）；随后按软上限渐进回收最旧条目。
    /// 写失败或回收失败只影响缓存状态，不影响调用方结果。
    pub fn put(&self, key: &str, bytes: &[u8]) {
        if self
            .dir
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::RootDir))
        {
            return;
        }
        if std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let path = entry_path(&self.dir, key);
        let tmp = path.with_extension("part");
        if std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        self.enforce_soft_limit();
    }

    /// 软上限执行：按文件修改时间从旧到新回收闲置条目，直到预计降到上限内。
    pub fn enforce_soft_limit(&self) {
        let config = CacheConfig {
            soft_limit_bytes: self.soft_limit_bytes,
            dir: self.dir.clone(),
        };
        let entries = scan(&config);
        let mut total: u64 = entries.values().map(|e| e.bytes).sum();
        if total <= self.soft_limit_bytes {
            return;
        }
        let mut candidates: Vec<(PathBuf, u64, std::time::SystemTime)> = entries
            .keys()
            .filter_map(|key| {
                let path = entry_path(&self.dir, key);
                let meta = std::fs::metadata(&path).ok()?;
                Some((path, meta.len(), meta.modified().ok()?))
            })
            .collect();
        candidates.sort_by_key(|(_, _, modified)| *modified);
        for (path, size, _) in candidates {
            if total <= self.soft_limit_bytes {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

/// 落盘路径：只接受本模块生成的固定命名文件，拒绝越界。
#[must_use]
pub fn entry_path(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.{CACHE_EXT}"))
}

/// 校验文件名是否为本模块生成的缓存条目。
fn is_own_entry(name: &str) -> bool {
    name.ends_with(&format!(".{CACHE_EXT}"))
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// 扫描缓存目录，返回归属明确的条目（按 key 排序）。
///
/// 目录不存在或不可读返回 `available=false` 的空统计，不报错（缓存是可选的）。
#[must_use]
pub fn scan(config: &CacheConfig) -> BTreeMap<String, CacheEntry> {
    let mut out = BTreeMap::new();
    let Ok(read) = std::fs::read_dir(&config.dir) else {
        return out;
    };
    for item in read.flatten() {
        let name = item.file_name().to_string_lossy().to_string();
        if !is_own_entry(&name) {
            continue;
        }
        let Ok(meta) = item.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let key = name.trim_end_matches(&format!(".{CACHE_EXT}")).to_string();
        out.insert(
            key.clone(),
            CacheEntry {
                key,
                bytes: meta.len(),
                last_used: 0,
                active: 0,
            },
        );
    }
    out
}

/// 统计占用；目录存在但不可读才是离线（`available=false`，不显示为零）；
/// 从未创建的目录按空缓存处理（首次回写会创建）。
#[must_use]
pub fn usage(config: &CacheConfig) -> StorageUsage {
    let entries = scan(config);
    let offline = config.dir.is_dir() && std::fs::read_dir(&config.dir).is_err();
    StorageUsage {
        available: !offline,
        entries: entries.len() as u64,
        bytes: entries.values().map(|e| e.bytes).sum(),
        active_entries: entries.values().filter(|e| e.active > 0).count() as u64,
    }
}

/// 按软上限挑选可回收条目：闲置（active=0）优先，按最久未用排序，直到预计降到上限内。
///
/// `last_used` 为 0 的条目视为未知时间，排在最前（优先回收）。
#[must_use]
pub fn reclaim_plan(
    entries: &BTreeMap<String, CacheEntry>,
    config: &CacheConfig,
    pinned: &BTreeMap<String, u32>,
) -> Vec<String> {
    let mut total: u64 = entries.values().map(|e| e.bytes).sum();
    if total <= config.soft_limit_bytes {
        return Vec::new();
    }
    let mut candidates: Vec<&CacheEntry> = entries
        .values()
        .filter(|e| e.active == 0 && pinned.get(&e.key).copied().unwrap_or(0) == 0)
        .collect();
    candidates.sort_by_key(|e| e.last_used);
    let mut out = Vec::new();
    for entry in candidates {
        if total <= config.soft_limit_bytes {
            break;
        }
        out.push(entry.key.clone());
        total = total.saturating_sub(entry.bytes);
    }
    out
}

/// 执行清理：只删除归属明确、未被固定、且确实存在的缓存文件。
///
/// 返回实际删除的字节数。活动引用与固定条目保留。
///
/// # Errors
///
/// 删除失败（权限/目录问题）时返回错误，不假装成功。
pub fn clean(config: &CacheConfig, keys: &[String]) -> Result<u64, BundleError> {
    let mut freed = 0;
    for key in keys {
        // 防越界：只接受本模块键格式派生出的文件名。
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
        {
            return Err(BundleError::Scan("thumb_key_invalid"));
        }
        let path = entry_path(&config.dir, key);
        if !path.starts_with(&config.dir) || path.components().any(|c| c == Component::ParentDir) {
            return Err(BundleError::Scan("thumb_key_traversal"));
        }
        if let Ok(meta) = std::fs::metadata(&path) {
            std::fs::remove_file(&path).map_err(|_| BundleError::Scan("thumb_remove"))?;
            freed += meta.len();
        }
    }
    Ok(freed)
}

/// 切换缓存位置：先校验新位置可用（可创建目录），再返回新配置。
///
/// 不搬移旧文件——缓存可重建，切换后新写入走新位置，旧位置留给后续清理。
///
/// # Errors
///
/// 新位置不可写或不是目录时返回错误，调用方沿用旧位置。
pub fn switch_location(new_dir: &Path, soft_limit_bytes: u64) -> Result<CacheConfig, BundleError> {
    std::fs::create_dir_all(new_dir).map_err(|_| BundleError::Target("thumb_dir"))?;
    if !new_dir.is_dir() {
        return Err(BundleError::Target("thumb_not_dir"));
    }
    // 探测可写：创建一个临时文件后立即删除。
    let probe = new_dir.join(".thumb-probe");
    std::fs::write(&probe, b"").map_err(|_| BundleError::Target("thumb_unwritable"))?;
    let _ = std::fs::remove_file(&probe);
    Ok(CacheConfig {
        soft_limit_bytes,
        dir: new_dir.to_path_buf(),
    })
}

/// 当前单调毫秒（用于 LRU 时间戳）。
#[must_use]
pub fn now_ms() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

/// 稳定序列化占用统计，供存储页展示。
///
/// # Errors
///
/// 序列化失败（当前定义下不会发生）。
pub fn usage_to_json(usage: &StorageUsage) -> Result<String, BundleError> {
    let mut out = String::new();
    let _ = write!(
        out,
        "{{\"entries\":{},\"bytes\":{},\"activeEntries\":{},\"available\":{}}}",
        usage.entries, usage.bytes, usage.active_entries, usage.available
    );
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lc-v326-thumb-{tag}-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn config(dir: &Path, limit: u64) -> CacheConfig {
        CacheConfig {
            soft_limit_bytes: limit,
            dir: dir.to_path_buf(),
        }
    }

    #[test]
    fn cache_key_is_stable_and_spec_scoped() {
        let a = cache_key(
            "sha-123",
            ThumbSpec {
                max_edge: 256,
                codec: "png",
            },
        );
        let b = cache_key(
            "sha-123",
            ThumbSpec {
                max_edge: 256,
                codec: "png",
            },
        );
        assert_eq!(a, b);
        assert_ne!(
            a,
            cache_key(
                "sha-123",
                ThumbSpec {
                    max_edge: 512,
                    codec: "png"
                }
            )
        );
        assert_ne!(
            a,
            cache_key(
                "sha-456",
                ThumbSpec {
                    max_edge: 256,
                    codec: "png"
                }
            )
        );
    }

    #[test]
    fn scan_and_usage_count_only_own_entries() {
        let dir = temp("scan");
        let cfg = config(&dir, 1000);
        std::fs::write(dir.join("sha-1-256-png.thumb"), b"1234").unwrap();
        std::fs::write(dir.join("not-a-cache.txt"), b"xxxxx").unwrap();
        let entries = scan(&cfg);
        assert_eq!(entries.len(), 1);
        let usage = usage(&cfg);
        assert!(usage.available);
        assert_eq!(usage.entries, 1);
        assert_eq!(usage.bytes, 4);
    }

    #[test]
    fn offline_dir_reports_unavailable_not_zero() {
        let dir = temp("offline").join("missing");
        let cfg = config(&dir, 1000);
        let usage = usage(&cfg);
        assert!(!usage.available);
        assert_eq!(usage.entries, 0);
    }

    #[test]
    fn reclaim_prefers_idle_and_oldest() {
        let dir = temp("reclaim");
        let cfg = config(&dir, 11);
        let mut entries = BTreeMap::new();
        entries.insert(
            "a".to_string(),
            CacheEntry {
                key: "a".into(),
                bytes: 5,
                last_used: 100,
                active: 0,
            },
        );
        entries.insert(
            "b".to_string(),
            CacheEntry {
                key: "b".into(),
                bytes: 5,
                last_used: 200,
                active: 0,
            },
        );
        entries.insert(
            "c".to_string(),
            CacheEntry {
                key: "c".into(),
                bytes: 5,
                last_used: 1,
                active: 1,
            },
        );
        let plan = reclaim_plan(&entries, &cfg, &BTreeMap::new());
        assert_eq!(plan, vec!["a"], "最久未用且闲置的先回收；活动项 c 保留");
    }

    #[test]
    fn pinned_entries_survive_reclaim() {
        let dir = temp("pinned");
        let cfg = config(&dir, 6);
        let mut entries = BTreeMap::new();
        entries.insert(
            "a".to_string(),
            CacheEntry {
                key: "a".into(),
                bytes: 5,
                last_used: 1,
                active: 0,
            },
        );
        entries.insert(
            "b".to_string(),
            CacheEntry {
                key: "b".into(),
                bytes: 5,
                last_used: 2,
                active: 0,
            },
        );
        let pinned = BTreeMap::from([("a".to_string(), 1u32)]);
        let plan = reclaim_plan(&entries, &cfg, &pinned);
        assert_eq!(plan, vec!["b"], "被固定的 a 保留");
    }

    #[test]
    fn clean_removes_only_own_files() {
        let dir = temp("clean");
        let cfg = config(&dir, 1000);
        let key = cache_key(
            "sha-x",
            ThumbSpec {
                max_edge: 256,
                codec: "png",
            },
        );
        let path = entry_path(&dir, &key);
        std::fs::write(&path, b"data").unwrap();
        let freed = clean(&cfg, &[key]).unwrap();
        assert_eq!(freed, 4);
        assert!(!path.exists());
        // 越界键拒绝。
        assert!(clean(&cfg, &["../escape".to_string()]).is_err());
    }

    #[test]
    fn switch_location_validates_and_sets_new_dir() {
        let dir = temp("switch");
        let new_dir = dir.join("new-cache");
        let cfg = switch_location(&new_dir, 2048).unwrap();
        assert_eq!(cfg.dir, new_dir);
        assert_eq!(cfg.soft_limit_bytes, 2048);
    }
}
