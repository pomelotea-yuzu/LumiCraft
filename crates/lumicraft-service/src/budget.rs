//! 已知工作集的分项预算与按实际占用收账（任务 5.5、V17）。
//!
//! 每一项都有独立上限：源字节、工作图、预览帧、IPC 拷贝、编码缓冲和并发导出槽。
//! [`BudgetLease`] 在 `Drop` 时归还，**成功与失败路径共用同一个归还点**；
//! 分配前先做 checked 估算，拒绝时不留下任何已占额度。
//!
//! 这是进程内计数，不承诺覆盖平台解码器／WebContent 的私有分配；那部分在 6.3／V22 另测。

use std::sync::{Arc, Mutex};

use lumicraft_core::estimate_bytes;

use crate::error::ServiceError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BudgetKind {
    Source,
    /// BR02 外部输入：原字节、解码临时量与规范表共用同一分项额度。
    External,
    Work,
    PreviewFrame,
    IpcCopy,
    Encode,
    ExportSlot,
}

impl BudgetKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::External => "external",
            Self::Work => "work",
            Self::PreviewFrame => "preview_frame",
            Self::IpcCopy => "ipc_copy",
            Self::Encode => "encode",
            Self::ExportSlot => "export_slot",
        }
    }
}

/// 本切片的默认上限。来源：1.2 登记的样机尺寸与本项目控制的工作缓冲；
/// 6.3／V22 的 Release 观测可以据此调整，但不拿 C02 原型的 RSS 当门槛。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BudgetConfig {
    pub max_source_bytes: u64,
    /// 默认 64 MiB：一类合成样点表，峰值只允许原字节与解码临时量重叠。
    pub max_external_bytes: u64,
    pub max_pixels: u64,
    pub max_work_bytes: u64,
    pub max_frame_bytes: u64,
    pub max_ipc_bytes: u64,
    pub max_encode_bytes: u64,
    pub max_exports: u64,
}

impl Default for BudgetConfig {
    fn default() -> Self {
        Self {
            max_source_bytes: 512 * 1024 * 1024,
            max_external_bytes: 64 * 1024 * 1024,
            max_pixels: 200_000_000,
            // 5568×3712 单张 f32 RGBA 约 315 MiB：留下工作图 + 一次执行副本的余量
            max_work_bytes: 1_100_000_000,
            max_frame_bytes: 96 * 1024 * 1024,
            max_ipc_bytes: 96 * 1024 * 1024,
            max_encode_bytes: 256 * 1024 * 1024,
            max_exports: 1,
        }
    }
}

impl BudgetConfig {
    const fn limit(self, kind: BudgetKind) -> u64 {
        match kind {
            BudgetKind::Source => self.max_source_bytes,
            BudgetKind::External => self.max_external_bytes,
            BudgetKind::Work => self.max_work_bytes,
            BudgetKind::PreviewFrame => self.max_frame_bytes,
            BudgetKind::IpcCopy => self.max_ipc_bytes,
            BudgetKind::Encode => self.max_encode_bytes,
            BudgetKind::ExportSlot => self.max_exports,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BudgetSnapshot {
    pub source: u64,
    pub external: u64,
    pub work: u64,
    pub preview_frame: u64,
    pub ipc_copy: u64,
    pub encode: u64,
    pub export_slot: u64,
    pub peak_external: u64,
    pub peak_work: u64,
    pub peak_frame: u64,
    pub peak_ipc: u64,
    pub rejects: u64,
}

impl BudgetSnapshot {
    fn used(self, kind: BudgetKind) -> u64 {
        match kind {
            BudgetKind::Source => self.source,
            BudgetKind::External => self.external,
            BudgetKind::Work => self.work,
            BudgetKind::PreviewFrame => self.preview_frame,
            BudgetKind::IpcCopy => self.ipc_copy,
            BudgetKind::Encode => self.encode,
            BudgetKind::ExportSlot => self.export_slot,
        }
    }

    fn add(&mut self, kind: BudgetKind, bytes: u64) {
        match kind {
            BudgetKind::Source => self.source += bytes,
            BudgetKind::External => {
                self.external += bytes;
                self.peak_external = self.peak_external.max(self.external);
            }
            BudgetKind::Work => {
                self.work += bytes;
                self.peak_work = self.peak_work.max(self.work);
            }
            BudgetKind::PreviewFrame => {
                self.preview_frame += bytes;
                self.peak_frame = self.peak_frame.max(self.preview_frame);
            }
            BudgetKind::IpcCopy => {
                self.ipc_copy += bytes;
                self.peak_ipc = self.peak_ipc.max(self.ipc_copy);
            }
            BudgetKind::Encode => self.encode += bytes,
            BudgetKind::ExportSlot => self.export_slot += bytes,
        }
    }

    fn sub(&mut self, kind: BudgetKind, bytes: u64) {
        let used = self.used(kind);
        debug_assert!(used >= bytes, "预算归还超过已占用额度");
        match kind {
            BudgetKind::Source => self.source = used - bytes,
            BudgetKind::External => self.external = used - bytes,
            BudgetKind::Work => self.work = used - bytes,
            BudgetKind::PreviewFrame => self.preview_frame = used - bytes,
            BudgetKind::IpcCopy => self.ipc_copy = used - bytes,
            BudgetKind::Encode => self.encode = used - bytes,
            BudgetKind::ExportSlot => self.export_slot = used - bytes,
        }
    }
}

#[derive(Debug, Default)]
struct BudgetState {
    snapshot: BudgetSnapshot,
}

#[derive(Debug, Clone)]
pub struct ResourceBudget {
    config: BudgetConfig,
    state: Arc<Mutex<BudgetState>>,
}

impl ResourceBudget {
    #[must_use]
    pub fn new(config: BudgetConfig) -> Self {
        Self {
            config,
            state: Arc::new(Mutex::new(BudgetState::default())),
        }
    }

    #[must_use]
    pub const fn config(&self) -> &BudgetConfig {
        &self.config
    }

    /// 分配前先算 `w×h×16`；溢出与零尺寸都在核心层被拒。
    ///
    /// # Errors
    ///
    /// 尺寸非法或算术溢出时报 [`ServiceError::Budget`]。
    pub fn estimate_work_bytes(width: u32, height: u32) -> Result<u64, ServiceError> {
        estimate_bytes(width, height)
            .map(|v| v as u64)
            .map_err(|_| ServiceError::Budget("work_overflow"))
    }

    /// 占用一类资源；失败时只增加拒绝计数，不改动任何已占额度。
    ///
    /// C25 D4：单项字节超过该类硬上限时报 [`ServiceError::BudgetOverLimit`]
    /// （不可重试的明确超限）；能装入上限但被现有占用挡住时报
    /// [`ServiceError::Budget`]（可重试的暂时挤占）。
    ///
    /// # Errors
    ///
    /// 超过分项上限、字节数溢出或内部锁损坏。
    pub fn try_acquire(&self, kind: BudgetKind, bytes: u64) -> Result<BudgetLease, ServiceError> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| ServiceError::Fault("budget_lock"))?;
        let limit = self.config.limit(kind);
        let used = guard.snapshot.used(kind);
        if bytes > limit {
            guard.snapshot.rejects += 1;
            return Err(ServiceError::BudgetOverLimit(kind.as_str()));
        }
        if bytes > limit.saturating_sub(used) {
            guard.snapshot.rejects += 1;
            return Err(ServiceError::Budget(kind.as_str()));
        }
        guard.snapshot.add(kind, bytes);
        drop(guard);
        Ok(BudgetLease {
            kind,
            bytes,
            budget: Arc::clone(&self.state),
        })
    }

    #[must_use]
    pub fn snapshot(&self) -> BudgetSnapshot {
        self.state
            .lock()
            .map_or(BudgetSnapshot::default(), |g| g.snapshot)
    }

    /// 该类资源当前还可租的字节数（上限减实际占用），供驱逐后复核实际退租（D3/T09）。
    #[must_use]
    pub fn available(&self, kind: BudgetKind) -> u64 {
        self.state.lock().map_or(0, |g| {
            self.config
                .limit(kind)
                .saturating_sub(g.snapshot.used(kind))
        })
    }

    /// 单类资源硬上限，供分配前判断"装不下"是暂时挤占还是明确超限。
    #[must_use]
    pub const fn limit(&self, kind: BudgetKind) -> u64 {
        self.config.limit(kind)
    }
}

/// 一份已占额度。离开作用域即归还，失败路径无需额外的清理分支。
#[derive(Debug)]
pub struct BudgetLease {
    kind: BudgetKind,
    bytes: u64,
    budget: Arc<Mutex<BudgetState>>,
}

impl BudgetLease {
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }
}

impl Drop for BudgetLease {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.budget.lock() {
            guard.snapshot.sub(self.kind, self.bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn leases_return_on_success_and_failure_paths() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            ..BudgetConfig::default()
        });
        {
            let a = budget.try_acquire(BudgetKind::Work, 60).unwrap();
            assert_eq!(budget.snapshot().work, 60);
            assert_eq!(a.bytes(), 60);
            let e = budget.try_acquire(BudgetKind::Work, 50).unwrap_err();
            assert_eq!(e, ServiceError::Budget("work"));
            assert_eq!(budget.snapshot().rejects, 1);
        }
        assert_eq!(budget.snapshot().work, 0, "租约离开作用域必须归还");
        assert!(budget.try_acquire(BudgetKind::Work, 100).is_ok());
        assert_eq!(budget.snapshot().peak_work, 100);
    }

    /// C25 D4：单项超硬上限与暂时挤占必须是两类错误。
    #[test]
    fn single_item_over_hard_limit_is_distinct_from_temporary_squeeze() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_work_bytes: 100,
            ..BudgetConfig::default()
        });
        // 单项 150 > 上限 100：硬超限，不可重试
        assert_eq!(
            budget.try_acquire(BudgetKind::Work, 150).unwrap_err(),
            ServiceError::BudgetOverLimit("work")
        );
        // 能装入上限但被暂时占用：可重试的预算错
        let hold = budget.try_acquire(BudgetKind::Work, 80).unwrap();
        assert_eq!(
            budget.try_acquire(BudgetKind::Work, 30).unwrap_err(),
            ServiceError::Budget("work")
        );
        drop(hold);
        assert!(
            budget.try_acquire(BudgetKind::Work, 30).is_ok(),
            "释放后重试成功"
        );
    }

    #[test]
    fn work_estimate_rejects_overflow_before_allocation() {
        assert!(ResourceBudget::estimate_work_bytes(u32::MAX, u32::MAX).is_err());
        assert!(ResourceBudget::estimate_work_bytes(0, 10).is_err());
        assert_eq!(
            ResourceBudget::estimate_work_bytes(2, 3).unwrap(),
            2 * 3 * 4 * 4
        );
    }

    #[test]
    fn external_input_leases_track_overlap_and_peak() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_external_bytes: 100,
            ..BudgetConfig::default()
        });
        {
            let raw = budget.try_acquire(BudgetKind::External, 60).unwrap();
            let decoded = budget.try_acquire(BudgetKind::External, 40).unwrap();
            assert_eq!(budget.snapshot().external, 100);
            assert_eq!(budget.snapshot().peak_external, 100);
            assert!(matches!(
                budget.try_acquire(BudgetKind::External, 1),
                Err(ServiceError::Budget("external"))
            ));
            drop(decoded);
            assert_eq!(budget.snapshot().external, 60);
            drop(raw);
        }
        assert_eq!(budget.snapshot().external, 0);
        assert_eq!(budget.snapshot().peak_external, 100);
    }

    #[test]
    fn export_slot_is_a_separate_limit() {
        let budget = ResourceBudget::new(BudgetConfig {
            max_exports: 1,
            ..BudgetConfig::default()
        });
        let one = budget.try_acquire(BudgetKind::ExportSlot, 1).unwrap();
        assert!(matches!(
            budget.try_acquire(BudgetKind::ExportSlot, 1),
            Err(ServiceError::Budget("export_slot"))
        ));
        drop(one);
        assert!(budget.try_acquire(BudgetKind::ExportSlot, 1).is_ok());
    }
}
