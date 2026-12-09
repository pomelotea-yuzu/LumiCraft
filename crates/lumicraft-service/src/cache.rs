//! 源／工作图缓存（任务 5.4、V16）。
//!
//! 键只用 [`lumicraft_core::ImagingSnapshot::imaging_id`]：它已含源内容身份、源解释版本、
//! RAW 映射版本、引擎版本和**全部已冻结参数**。换区域、尺寸、DPR 不会让工作图缓存失效
//! （那些属于 `RenderTarget`，本来就不该进编辑身份）；计划输出缓存本切片**不做**，
//! 因此不存在"按区域复用却忘了取样规则"的第二套键。
//!
//! 缓存命中不豁免导出的执行前重验：那条检查永远在缓存之前发生。

use std::collections::{HashMap, VecDeque};
use std::mem::size_of;
use std::sync::Arc;

use lumicraft_core::WorkingImage;

use crate::budget::{BudgetKind, BudgetLease, ResourceBudget};
use crate::error::ServiceError;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct CacheStats {
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub inserts: u64,
    /// 单项大到缓存上限也放不下而跳过的次数（不是质量退路，只是不缓存）。
    pub skipped: u64,
    pub bytes: u64,
}

/// 被共享持有的工作图：租约随 `Arc` 的**最后**持有者归还。
///
/// 缓存条目被驱逐时只移除自己那份引用；正在执行预览／导出的持有者仍让租约生效，
/// 不会出现"缓存说已归还、像素其实还在跑"的假释放。
pub struct CachedImage {
    pub image: WorkingImage,
    _lease: BudgetLease,
}

struct CachedWork {
    shared: Arc<CachedImage>,
    bytes: u64,
}

impl core::fmt::Debug for CachedWork {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("CachedWork")
            .field("bytes", &self.bytes)
            .field("shared", &Arc::as_ptr(&self.shared))
            .finish()
    }
}

#[derive(Debug)]
pub struct WorkCache {
    entries: HashMap<String, CachedWork>,
    lru: VecDeque<String>,
    max_bytes: u64,
    /// 驻留字节直接记在 `stats.bytes` 上，避免"内部有数、诊断读出来永远是 0"。
    stats: CacheStats,
    budget: Arc<ResourceBudget>,
}

impl WorkCache {
    #[must_use]
    pub fn new(budget: &Arc<ResourceBudget>, max_bytes: u64) -> Self {
        Self {
            entries: HashMap::new(),
            lru: VecDeque::new(),
            max_bytes,
            stats: CacheStats::default(),
            budget: Arc::clone(budget),
        }
    }

    /// 命中返回共享工作图。**只读**使用：`execute` 不修改输入，无需复制像素。
    pub fn get(&mut self, key: &str) -> Option<Arc<CachedImage>> {
        let hit = self.entries.get(key).map(|e| Arc::clone(&e.shared));
        if hit.is_some() {
            self.lru.retain(|k| k != key);
            self.lru.push_back(key.to_string());
            self.stats.hits += 1;
        } else {
            self.stats.misses += 1;
        }
        hit
    }

    /// 存入一份工作图。超过缓存上限时按 LRU 驱逐自己的条目；单项超限则只跳过缓存，
    /// 不把工作图降精度或改成预览尺寸。
    ///
    /// # Errors
    ///
    /// 预算锁损坏或实际占用估算溢出。
    pub fn insert(
        &mut self,
        key: &str,
        image: WorkingImage,
    ) -> Result<Arc<CachedImage>, ServiceError> {
        let bytes = u64::try_from(image.as_slice().len())
            .map_err(|_| ServiceError::Budget("cache_overflow"))?
            .saturating_mul(u64::try_from(size_of::<f32>()).unwrap_or(4));
        // 先驱逐自己的驻留腾出额度，再租本次额度：驱逐释放的租约供本次使用。
        self.make_room(bytes)?;
        let lease = self.budget.try_acquire(BudgetKind::Work, bytes)?;
        let shared = Arc::new(CachedImage {
            image,
            _lease: lease,
        });
        self.register(key, &shared, bytes);
        Ok(shared)
    }

    /// 存入一份**已在外层按 `lease.bytes()` 租好额度**的工作图（C31/T07）。
    ///
    /// 解码前先租、解码成功后把同一租约移交缓存持有者，消除"预检租约 drop 后
    /// 浮点图裸分配、到 insert 才补账"的窗口。租约不重复计费。
    ///
    /// # Errors
    ///
    /// 驱逐 LRU 条目的锁损坏或缓存状态异常。
    pub fn insert_with_lease(
        &mut self,
        key: &str,
        image: WorkingImage,
        lease: BudgetLease,
    ) -> Result<Arc<CachedImage>, ServiceError> {
        let bytes = lease.bytes();
        // 租约已在解码前取得：这里只驱逐**其他**驻留条目腾出驻留位置，不为本次
        // 再租（避免双重计费）。超额条目只跳过驻留，租约仍随持有者走。
        if bytes <= self.max_bytes {
            self.make_room(bytes)?;
        }
        let shared = Arc::new(CachedImage {
            image,
            _lease: lease,
        });
        self.register(key, &shared, bytes);
        Ok(shared)
    }

    /// 驱逐自己的驻留条目，为 `bytes` 腾出缓存位置（租约随条目被逐出而归还）。
    fn make_room(&mut self, bytes: u64) -> Result<(), ServiceError> {
        while self.stats.bytes > self.max_bytes.saturating_sub(bytes) && !self.lru.is_empty() {
            let victim = self
                .lru
                .pop_front()
                .ok_or(ServiceError::Fault("cache_lru"))?;
            self.drop_entry(&victim);
            self.stats.evictions += 1;
        }
        Ok(())
    }

    /// 登记一个已持有租约的共享工作图；超过上限只计入跳过，不驻留。
    fn register(&mut self, key: &str, shared: &Arc<CachedImage>, bytes: u64) {
        if bytes > self.max_bytes {
            self.stats.skipped += 1;
            return;
        }
        self.entries.insert(
            key.to_string(),
            CachedWork {
                shared: Arc::clone(shared),
                bytes,
            },
        );
        self.lru.retain(|k| k != key);
        self.lru.push_back(key.to_string());
        self.stats.bytes += bytes;
        self.stats.inserts += 1;
    }

    /// 按所需字节先驱逐 LRU，给下一次显影的短期预检租约腾出预算额度。
    ///
    /// 调用方（服务 `working_for`）在 `try_acquire(Work, needed)` **之前**调它：
    /// 缓存条目本身持有 Work 租约，若不先驱逐，预检会被自己缓存的占用挡住
    /// （真 RAW 约 315 MiB × 3 张即可占满默认上限）。驱逐后额度立即归还。
    /// 返回是否驱逐过条目；`needed` 大于缓存上限时尽力驱逐后仍可能预检失败，
    /// 那是明确的预算拒绝，不是质量退路。
    pub fn reserve(&mut self, needed: u64) -> bool {
        let mut evicted = false;
        while self.stats.bytes > self.max_bytes.saturating_sub(needed) {
            let Some(victim) = self.lru.pop_front() else {
                break;
            };
            self.drop_entry(&victim);
            self.stats.evictions += 1;
            evicted = true;
        }
        evicted
    }

    /// 主动驱逐一个键。返回是否确实移除了条目（V16 的"故意驱逐再算"入口）。
    pub fn evict(&mut self, key: &str) -> bool {
        if self.entries.contains_key(key) {
            self.drop_entry(key);
            true
        } else {
            false
        }
    }

    #[must_use]
    pub const fn stats(&self) -> CacheStats {
        self.stats
    }

    pub fn clear(&mut self) {
        let keys: Vec<String> = self.entries.keys().cloned().collect();
        for key in keys {
            self.drop_entry(&key);
        }
        self.lru.clear();
    }

    fn drop_entry(&mut self, key: &str) {
        if let Some(entry) = self.entries.remove(key) {
            self.stats.bytes = self.stats.bytes.saturating_sub(entry.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::budget::BudgetConfig;

    fn image(v: f32) -> WorkingImage {
        let mut img = WorkingImage::zeros(2, 2).unwrap();
        for y in 0..2 {
            for x in 0..2 {
                img.set_pixel(x, y, [v, v, v, 1.0]);
            }
        }
        img
    }

    #[test]
    fn reserve_frees_lease_before_budget_precheck() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig {
            max_work_bytes: 64,
            ..BudgetConfig::default()
        }));
        let mut cache = WorkCache::new(&budget, 64);
        // 单张 64 字节条目占满 Work 额度；插第二张会先驱逐旧的，额度仍满。
        let _ = cache.insert("a", image(0.25)).unwrap();
        let _ = cache.insert("b", image(0.5)).unwrap();
        assert_eq!(budget.snapshot().work, 64);
        assert!(
            budget
                .try_acquire(crate::budget::BudgetKind::Work, 32)
                .is_err()
        );

        // 服务在预检前 reserve：驱逐现存条目，租约立即归还。
        assert!(cache.reserve(32));
        assert_eq!(budget.snapshot().work, 0);
        assert!(
            budget
                .try_acquire(crate::budget::BudgetKind::Work, 32)
                .is_ok()
        );
        assert_eq!(cache.stats().evictions, 2);
    }

    #[test]
    fn keys_are_opaque_and_hits_do_not_reallocate() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let mut cache = WorkCache::new(&budget, 1024 * 1024);
        assert!(cache.get("a").is_none());
        assert_eq!(cache.stats().misses, 1);
        let first = cache.insert("a", image(0.25)).unwrap();
        let hit = cache.get("a").unwrap();
        assert!(Arc::ptr_eq(&first, &hit), "命中不应复制工作图");
        assert!(cache.get("b").is_none());
        assert_eq!(cache.stats().hits, 1);
        assert!(cache.get("a").is_some());
        assert_eq!(budget.snapshot().work, 2 * 2 * 4 * 4);
    }

    #[test]
    fn stats_report_resident_bytes_not_always_zero() {
        // W07 的真 GUI 采样发现诊断里的 `cache.bytes` 永远是 0：驻留记在结构体的
        // 私有字段上，`stats()` 返回的却是另一份计数。两边必须是同一个数。
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let per = 2 * 2 * 4 * 4;
        let mut cache = WorkCache::new(&budget, per * 4);
        assert_eq!(cache.stats().bytes, 0);
        cache.insert("a", image(0.1)).unwrap();
        assert_eq!(cache.stats().bytes, per);
        assert_eq!(
            budget.snapshot().work,
            cache.stats().bytes,
            "报告值必须等于真实持有的 Work 租约"
        );
        cache.insert("b", image(0.2)).unwrap();
        assert_eq!(cache.stats().bytes, per * 2);
        assert!(cache.evict("b"));
        assert_eq!(cache.stats().bytes, per);
        cache.clear();
        assert_eq!(cache.stats().bytes, 0);
        assert_eq!(budget.snapshot().work, 0);
    }

    #[test]
    fn eviction_reclaims_bytes_and_keeps_pixels_available() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let per = 2 * 2 * 4 * 4;
        let mut cache = WorkCache::new(&budget, per * 2);
        cache.insert("a", image(0.1)).unwrap();
        cache.insert("b", image(0.2)).unwrap();
        assert_eq!(cache.stats().evictions, 0);
        // 再插一条必须驱逐最久未用的 a
        cache.insert("c", image(0.3)).unwrap();
        assert_eq!(cache.stats().evictions, 1);
        assert!(cache.get("a").is_none());
        assert_eq!(cache.get("c").unwrap().image.pixel(0, 0).unwrap()[0], 0.3);
        assert!(cache.evict("c"));
        assert!(!cache.evict("c"));
        assert_eq!(budget.snapshot().work, per, "驱逐后只留一条工作图");
    }

    #[test]
    fn lease_follows_the_last_holder_after_eviction() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let per = 2 * 2 * 4 * 4;
        let mut cache = WorkCache::new(&budget, per * 2);
        let held = cache.insert("a", image(0.4)).unwrap();
        assert!(cache.evict("a"));
        assert_eq!(cache.stats().bytes, 0);
        assert_eq!(
            budget.snapshot().work,
            per,
            "条目被驱逐但活跃持有者还在，租约不得假释放"
        );
        drop(held);
        assert_eq!(budget.snapshot().work, 0, "最后持有者释放后才归还");
    }

    #[test]
    fn oversized_entry_is_skipped_not_degraded() {
        let per = 2 * 2 * 4 * 4;
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let mut cache = WorkCache::new(&budget, per - 1);
        let returned = cache.insert("huge", image(0.5)).unwrap();
        assert_eq!(
            returned.image.pixel(0, 0).unwrap()[0],
            0.5,
            "像素不能被降精度"
        );
        assert_eq!(cache.stats().skipped, 1);
        assert!(cache.get("huge").is_none());
    }

    /// C31/T07：解码前租好的额度移交缓存，不二次计费，退出后归还一次。
    #[test]
    fn leased_insert_transfers_without_double_counting() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let per = 2 * 2 * 4 * 4;
        let mut cache = WorkCache::new(&budget, per * 2);
        // 模拟 working_for：解码前先租。
        let lease = budget.try_acquire(BudgetKind::Work, per).unwrap();
        assert_eq!(budget.snapshot().work, per);
        // 解码成功后移交；账本仍是同一份额度，不翻倍。
        let shared = cache.insert_with_lease("a", image(0.6), lease).unwrap();
        assert_eq!(budget.snapshot().work, per, "移交不得二次计费");
        assert_eq!(shared.image.pixel(0, 0).unwrap()[0], 0.6, "像素不变");
        assert!(cache.evict("a"));
        assert_eq!(budget.snapshot().work, per, "驱逐但持有者仍在，不退租");
        drop(shared);
        assert_eq!(budget.snapshot().work, 0, "末持有者退出后归还一次");
    }
}
