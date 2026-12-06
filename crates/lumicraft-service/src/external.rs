//! BR02 外部输入绑定：定位、限量读取、解码核对与带租约的不可变对象。
//!
//! 服务不信任候选文件名或自报内容 ID；先看解释版本是否受支持，再用解码后的规范内容
//! 核对引用。原字节、解码临时量和规范表分别先租后分配，临时额度准备完即归还。

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lumicraft_core::{
    BoundInput, ExternalError, ExternalRef, ImagingSnapshot, InputLease, SUPPORTED_INTERPRETATIONS,
    SampleTable, StorageLayout, digest_bytes,
};

use crate::budget::{BudgetKind, ResourceBudget};
use crate::error::ServiceError;

/// 候选定位结果。服务仍要自己限量读取和核对，候选只给出字节与存储表示。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalCandidate {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub layout: StorageLayout,
}

/// 引用提供者。测试按「已捕获的源绑定、编辑值与修订」给引用；重绑只按原票引用定位。
pub trait ExternalProvider: fmt::Debug + Send + Sync {
    /// 从一份已经捕获的快照取引用，不读运行时的「当前资源」。
    fn refs_for(&self, snapshot: &ImagingSnapshot) -> Vec<ExternalRef>;

    /// 按引用定位候选。路径与表示只是线索，不参与身份。
    ///
    /// # Errors
    ///
    /// 定位失败或候选不可用。
    fn locate(&self, reference: &ExternalRef) -> Result<ExternalCandidate, ServiceError>;
}

/// 绑定器：额度与探针共享，预览和导出用同一个实例。
#[derive(Clone)]
pub struct ExternalBinder {
    budget: Arc<ResourceBudget>,
    provider: Arc<dyn ExternalProvider>,
    allocations: Arc<AtomicU64>,
}

impl fmt::Debug for ExternalBinder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExternalBinder")
            .field("provider", &self.provider)
            .field("allocations", &self.allocations)
            .finish_non_exhaustive()
    }
}

impl ExternalBinder {
    #[must_use]
    pub fn new(
        budget: Arc<ResourceBudget>,
        provider: Arc<dyn ExternalProvider>,
        allocations: Arc<AtomicU64>,
    ) -> Self {
        Self {
            budget,
            provider,
            allocations,
        }
    }

    /// 按捕获快照取引用，并把引用附加到这份快照；不修改任何存档字段。
    #[must_use]
    pub fn capture(&self, snapshot: &ImagingSnapshot) -> ImagingSnapshot {
        let mut captured = snapshot.clone();
        captured.external_refs = self.provider.refs_for(snapshot);
        captured
    }

    /// 为一份已捕获快照准备绑定值。慢准备发生在调用方锁外。
    ///
    /// # Errors
    ///
    /// 定位、读取、解码、内容／解释核对或额度不足。
    pub fn prepare(&self, refs: &[ExternalRef]) -> Result<Vec<Arc<BoundInput>>, ServiceError> {
        let mut out = Vec::with_capacity(refs.len());
        for reference in refs {
            out.push(Arc::new(self.bind_one(reference)?));
        }
        Ok(out)
    }

    fn bind_one(&self, reference: &ExternalRef) -> Result<BoundInput, ServiceError> {
        if !SUPPORTED_INTERPRETATIONS.contains(&reference.interpretation) {
            return Err(ServiceError::External(
                ExternalError::UnsupportedInterpretation.to_string(),
            ));
        }
        let candidate = self.provider.locate(reference)?;
        if candidate.width == 0 || candidate.height == 0 || candidate.channels == 0 {
            return Err(ServiceError::External(
                ExternalError::InvalidDimensions.to_string(),
            ));
        }
        let samples = u64::from(candidate.width)
            .checked_mul(u64::from(candidate.height))
            .and_then(|pixels| pixels.checked_mul(u64::from(candidate.channels)))
            .ok_or(ServiceError::External(
                ExternalError::InvalidDimensions.to_string(),
            ))?;
        let expect = samples.checked_mul(4).ok_or(ServiceError::External(
            ExternalError::InvalidDimensions.to_string(),
        ))?;
        if expect > self.budget.config().max_external_bytes {
            return Err(ServiceError::Budget("external"));
        }

        // 原字节租约：读之前先占额度；读取上限是期望长度 + 1，多一个字节就拒。
        let raw_lease = self.budget.try_acquire(BudgetKind::External, expect)?;
        self.allocations.fetch_add(1, Ordering::SeqCst);
        let mut bytes = Vec::with_capacity(usize::try_from(expect).unwrap_or(usize::MAX));
        let mut file = File::open(&candidate.path)
            .map_err(|_| ServiceError::External("candidate_unreadable".to_string()))?;
        file.by_ref()
            .take(expect.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| ServiceError::External("candidate_read_failed".to_string()))?;
        if u64::try_from(bytes.len()) != Ok(expect) {
            return Err(ServiceError::External(
                ExternalError::InvalidLength.to_string(),
            ));
        }
        let raw_digest = digest_bytes(&bytes);

        // 解码临时量与原字节在窄窗口重叠，峰值只算这一段；先租后分配。
        let decode_lease = self.budget.try_acquire(BudgetKind::External, expect)?;
        self.allocations.fetch_add(1, Ordering::SeqCst);
        let table = SampleTable::from_stored_bytes(
            &bytes,
            candidate.width,
            candidate.height,
            candidate.channels,
            candidate.layout,
        )
        .map_err(|error| ServiceError::External(error.to_string()))?;
        drop(bytes);
        drop(decode_lease);
        drop(raw_lease);

        let content_id = table.content_id();
        if content_id != reference.content_id {
            return Err(ServiceError::External(
                ExternalError::ContentMismatch.to_string(),
            ));
        }

        // 规范表常驻，租约随最后一个持有者释放，不按引用计数重复计费。
        let table_lease = self.budget.try_acquire(BudgetKind::External, expect)?;
        let lease = Arc::new(InputLease::new(move || drop(table_lease)));
        Ok(BoundInput {
            reference: reference.clone(),
            table: Arc::new(table),
            raw_digest,
            representation: candidate.layout.label(),
            content_id,
            lease: Some(lease),
        })
    }
}
