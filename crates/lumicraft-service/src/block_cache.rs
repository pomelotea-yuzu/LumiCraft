//! C31 · 有界目标块复用缓存（D1、T05）。
//!
//! 与 [`WorkCache`](crate::cache::WorkCache) 分工明确：
//! - `WorkCache` 缓存**显影工作图**，键是显影键，跨目标恒定；
//! - 本缓存缓存**准确目标块**和 **S 上的 LUT 前前缀块**，键是 [`WorkKey`]，
//!   比较完整规范依赖（摘要只作索引），随采样格、块位置、局部贡献变化。
//!
//! 两者共用同一个 [`ResourceBudget`] 的 `Work` 分项，不另建全局预算。
//! 命中返回 `Arc` 共享只读块，租约随**最后持有者**归还；缓存驱逐只移除自己的
//! 引用，正在消费的预览／出片不会因此提前退租（与 `CachedImage` 同口径）。
//!
//! 只查询与交付窗口相交的块；完整块只为后续复用而计算，预算紧时可不缓存，
//! 不把块降精度或省略效果换命中。

use std::collections::HashMap;
use std::mem::size_of;
use std::sync::Arc;

use lumicraft_core::{InputFootprint, WorkKey, WorkingImage};

use crate::budget::{BudgetKind, BudgetLease, ResourceBudget};
use crate::error::ServiceError;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BlockCacheStats {
    /// 完整依赖命中次数。
    pub hits: u64,
    /// 未命中（需要实际执行）次数。
    pub misses: u64,
    /// LRU 驱逐次数。
    pub evictions: u64,
    /// 成功驻留次数。
    pub inserts: u64,
    /// 单项超过缓存上限、只借租约不驻留的次数。
    pub skipped: u64,
    /// 当前驻留字节。
    pub bytes: u64,
}

/// 一个可共享的已缓存块：像素只读，租约随最后持有者归还。
pub struct CachedBlock {
    pub image: WorkingImage,
    /// 反查足迹，供诊断与失效核对；不参与像素求值。
    pub footprint: InputFootprint,
    _lease: BudgetLease,
}

/// 桶内一项：保存**完整键**用于判等，摘要相同但依赖不同必须判未命中。
struct Entry {
    key: WorkKey,
    shared: Arc<CachedBlock>,
    bytes: u64,
}

impl core::fmt::Debug for Entry {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("BlockEntry")
            .field("key", &self.key.index())
            .field("bytes", &self.bytes)
            .field("shared", &Arc::as_ptr(&self.shared))
            .finish()
    }
}

/// 有界、进程内的块复用缓存。所有操作都在调用方的短临界区内完成；
/// 缓存锁不包围解码、运算或编码（D3）。
#[derive(Debug)]
pub struct BlockCache {
    /// 按 `(kind, 摘要)` 分桶；桶内以完整 `WorkKey` 判等，摘要只作索引。
    buckets: HashMap<(String, String), Vec<Entry>>,
    /// LRU 顺序：最久未用在前。每项保存完整键以便定位桶与判等。
    lru: Vec<WorkKey>,
    max_bytes: u64,
    stats: BlockCacheStats,
    budget: Arc<ResourceBudget>,
}

impl BlockCache {
    #[must_use]
    pub fn new(budget: &Arc<ResourceBudget>, max_bytes: u64) -> Self {
        Self {
            buckets: HashMap::new(),
            lru: Vec::new(),
            max_bytes,
            stats: BlockCacheStats::default(),
            budget: Arc::clone(budget),
        }
    }

    /// 用完整依赖查找：先按 `(kind, index)` 定位桶，再逐项比较完整依赖。
    ///
    /// 摘要相同但依赖不同必须判为未命中——短键不代替等价校验（D1、C31-R06）。
    pub fn get(&mut self, key: &WorkKey) -> Option<Arc<CachedBlock>> {
        let slot = (key.kind.to_string(), key.index().to_string());
        let hit = self.buckets.get(&slot).and_then(|bucket| {
            bucket
                .iter()
                .find(|entry| &entry.key == key)
                .map(|entry| Arc::clone(&entry.shared))
        });
        if hit.is_some() {
            self.lru.retain(|k| k != key);
            self.lru.push(key.clone());
            self.stats.hits += 1;
        } else {
            self.stats.misses += 1;
        }
        hit
    }

    /// 存入一个块。超过上限时按 LRU 驱逐自己的条目；单项超限只跳过驻留，
    /// 但仍让租约跟着返回的共享块走，不降精度、不省略效果。
    ///
    /// # Errors
    ///
    /// 预算锁损坏或字节换算溢出。
    pub fn insert(
        &mut self,
        key: WorkKey,
        image: WorkingImage,
        footprint: InputFootprint,
    ) -> Result<Arc<CachedBlock>, ServiceError> {
        let bytes = image_bytes(&image)?;
        // C31/T09：分配前先租额度，再把同一租约随块移交，执行期预租与缓存驻留
        // 不重复计费（D3/R14）。预算不足时在分配/驻留之前就失败。
        let lease = self.budget.try_acquire(BudgetKind::Work, bytes)?;
        let shared = Arc::new(CachedBlock {
            image,
            footprint,
            _lease: lease,
        });
        self.resident(key, &shared, bytes);
        Ok(shared)
    }

    /// 存入一个**已在外层按 `lease.bytes()` 租好额度**的块：租约直接移交，
    /// 不在缓存内部二次计费。供块执行前先预租、成功后再移交的路径使用（T09）。
    pub fn insert_with_lease(
        &mut self,
        key: WorkKey,
        image: WorkingImage,
        footprint: InputFootprint,
        lease: BudgetLease,
    ) -> Arc<CachedBlock> {
        let bytes = lease.bytes();
        let shared = Arc::new(CachedBlock {
            image,
            footprint,
            _lease: lease,
        });
        self.resident(key, &shared, bytes);
        shared
    }

    /// 把已持有租约的共享块登记为驻留项；超过上限则只计入跳过，不驱逐别人的块。
    fn resident(&mut self, key: WorkKey, shared: &Arc<CachedBlock>, bytes: u64) {
        if bytes > self.max_bytes {
            self.stats.skipped += 1;
            return;
        }
        let slot = (key.kind.to_string(), key.index().to_string());
        while self.stats.bytes > self.max_bytes.saturating_sub(bytes) && !self.lru.is_empty() {
            let victim = self.lru.remove(0);
            self.drop_entry(&victim);
            self.stats.evictions += 1;
        }
        self.buckets.entry(slot).or_default().push(Entry {
            key: key.clone(),
            shared: Arc::clone(shared),
            bytes,
        });
        self.lru.retain(|k| k != &key);
        self.lru.push(key);
        self.stats.bytes += bytes;
        self.stats.inserts += 1;
    }

    /// 驱逐一个键。返回是否确实移除了驻留条目。
    pub fn evict(&mut self, key: &WorkKey) -> bool {
        let before = self.stats.bytes;
        self.drop_entry(key);
        let removed = self.stats.bytes != before;
        if removed {
            self.lru.retain(|k| k != key);
        }
        removed
    }

    /// 清空驻留条目；活跃持有者的租约不受影响。
    pub fn clear(&mut self) {
        self.buckets.clear();
        self.lru.clear();
        self.stats.bytes = 0;
    }

    #[must_use]
    pub const fn stats(&self) -> BlockCacheStats {
        self.stats
    }

    /// 驻留上限字节数，供调用方在预算紧时决定是否走块复用。
    #[must_use]
    pub const fn max_bytes(&self) -> u64 {
        self.max_bytes
    }

    fn drop_entry(&mut self, key: &WorkKey) {
        let slot = (key.kind.to_string(), key.index().to_string());
        if let Some(bucket) = self.buckets.get_mut(&slot)
            && let Some(pos) = bucket.iter().position(|entry| &entry.key == key)
        {
            let entry = bucket.remove(pos);
            self.stats.bytes = self.stats.bytes.saturating_sub(entry.bytes);
            if bucket.is_empty() {
                self.buckets.remove(&slot);
            }
        }
    }
}

fn image_bytes(image: &WorkingImage) -> Result<u64, ServiceError> {
    u64::try_from(image.as_slice().len())
        .map_err(|_| ServiceError::Budget("block_cache_overflow"))?
        .checked_mul(u64::try_from(size_of::<f32>()).unwrap_or(4))
        .ok_or(ServiceError::Budget("block_cache_overflow"))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::budget::BudgetConfig;
    use lumicraft_core::{FootprintKind, PixelRegion};

    fn block(v: f32) -> (WorkingImage, InputFootprint) {
        let mut img = WorkingImage::zeros(2, 2).unwrap();
        for y in 0..2 {
            for x in 0..2 {
                img.set_pixel(x, y, [v, v, v, 1.0]);
            }
        }
        let fp = InputFootprint {
            tile: PixelRegion {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
            source: PixelRegion {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
            kind: FootprintKind::PerPixel,
            conservative: false,
        };
        (img, fp)
    }

    #[test]
    fn hit_requires_full_dependency_not_just_digest() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let mut cache = BlockCache::new(&budget, 1024 * 1024);
        // 两个不同依赖，即便同 kind，也不能命中彼此。
        let a = WorkKey::new("target", vec!["dep:a".into()]);
        let b = WorkKey::new("target", vec!["dep:b".into()]);
        let (img, fp) = block(0.5);
        cache.insert(a.clone(), img, fp).unwrap();
        assert!(cache.get(&a).is_some());
        assert!(cache.get(&b).is_none());
        assert_eq!(cache.stats().hits, 1);
        assert_eq!(cache.stats().misses, 1);
    }

    #[test]
    fn eviction_reclaims_residency_but_holder_keeps_lease() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let per = 2 * 2 * 4 * 4;
        let mut cache = BlockCache::new(&budget, per * 2);
        let k1 = WorkKey::new("target", vec!["1".into()]);
        let k2 = WorkKey::new("target", vec!["2".into()]);
        let (i1, f1) = block(0.1);
        let (i2, f2) = block(0.2);
        let held = cache.insert(k1.clone(), i1, f1).unwrap();
        cache.insert(k2.clone(), i2, f2).unwrap();
        let (i3, f3) = block(0.3);
        let k3 = WorkKey::new("target", vec!["3".into()]);
        cache.insert(k3.clone(), i3, f3).unwrap();
        assert_eq!(cache.stats().evictions, 1);
        assert!(cache.get(&k1).is_none());
        // 缓存驻留 k2+k3 两块，加上仍被持有的 k1：共三份租约，不提前归还。
        assert_eq!(budget.snapshot().work, per * 3);
        drop(held);
        assert_eq!(budget.snapshot().work, per * 2);
    }

    #[test]
    fn oversized_block_is_not_resident_but_keeps_pixels_and_lease() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let per = 2 * 2 * 4 * 4;
        let mut cache = BlockCache::new(&budget, per - 1);
        let k = WorkKey::new("target", vec!["huge".into()]);
        let (img, fp) = block(0.75);
        let returned = cache.insert(k.clone(), img, fp).unwrap();
        assert_eq!(returned.image.pixel(0, 0).unwrap()[0], 0.75);
        assert_eq!(cache.stats().skipped, 1);
        assert!(cache.get(&k).is_none());
        assert_eq!(budget.snapshot().work, per);
    }

    #[test]
    fn distinct_kinds_do_not_collide() {
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let mut cache = BlockCache::new(&budget, 1024 * 1024);
        let prefix = WorkKey::new("prefix", vec!["same".into()]);
        let target = WorkKey::new("target", vec!["same".into()]);
        let (i1, f1) = block(0.1);
        let (i2, f2) = block(0.2);
        cache.insert(prefix.clone(), i1, f1).unwrap();
        cache.insert(target.clone(), i2, f2).unwrap();
        assert_eq!(
            cache.get(&prefix).unwrap().image.pixel(0, 0).unwrap()[0],
            0.1
        );
        assert_eq!(
            cache.get(&target).unwrap().image.pixel(0, 0).unwrap()[0],
            0.2
        );
    }

    #[test]
    fn digest_collision_still_compares_full_dependency() {
        // 构造两个依赖不同但 digest 索引相同的键：靠 index 分桶后必须逐项判等。
        let budget = Arc::new(ResourceBudget::new(BudgetConfig::default()));
        let mut cache = BlockCache::new(&budget, 1024 * 1024);
        let a = WorkKey::new("t", vec!["alpha".into(), "beta".into()]);
        let b = WorkKey::new("t", vec!["alphab".into(), "eta".into()]);
        // 这两个串拼接等价，digest 相同（分隔符参与哈希，故索引也可能相同）。
        let (i1, f1) = block(0.3);
        cache.insert(a.clone(), i1, f1).unwrap();
        let got = cache.get(&b);
        // 无论索引是否碰撞，完整依赖不同就必须未命中。
        assert!(got.is_none());
    }
}
