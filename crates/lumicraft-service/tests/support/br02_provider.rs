//! BR02 隔离测试接线：按已捕获快照取引用，按原引用定位候选。
//! 不在存档里落任何字段；候选、解释、屏障与调用计数都由测试显式设置。

#![allow(dead_code, clippy::cast_possible_truncation)]

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Barrier, Mutex};

use lumicraft_core::{ExternalRef, ImagingSnapshot, InputSlot, SampleTable};
use lumicraft_service::ServiceError;
use lumicraft_service::external::{ExternalCandidate, ExternalProvider};

use crate::inputs::{Representation, SLOT};

#[derive(Debug, Clone)]
struct Candidate {
    path: PathBuf,
    representation: Representation,
}

#[derive(Debug, Default)]
struct Inner {
    candidates: HashMap<String, Candidate>,
    source_overrides: HashMap<String, String>,
    dimensions: HashMap<String, (u32, u32, u32)>,
    barriers: HashMap<String, Arc<Barrier>>,
    calls: HashMap<String, usize>,
    notify: Option<Sender<String>>,
}

#[derive(Clone)]
pub struct TestExternalProvider {
    base_id: String,
    later_id: String,
    interpretation: Arc<AtomicU32>,
    inner: Arc<Mutex<Inner>>,
}

impl fmt::Debug for TestExternalProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TestExternalProvider")
            .field("base_id", &self.base_id)
            .field("later_id", &self.later_id)
            .finish_non_exhaustive()
    }
}

impl TestExternalProvider {
    pub fn new(base: &SampleTable, later: &SampleTable) -> Self {
        Self {
            base_id: base.content_id(),
            later_id: later.content_id(),
            interpretation: Arc::new(AtomicU32::new(1)),
            inner: Arc::new(Mutex::new(Inner::default())),
        }
    }

    pub fn base_id(&self) -> String {
        self.base_id.clone()
    }

    pub fn later_id(&self) -> String {
        self.later_id.clone()
    }

    pub fn set_interpretation(&self, version: u32) {
        self.interpretation.store(version, Ordering::SeqCst);
    }

    /// 按快照的源身份钉住引用；用于一批里让不同照片绑定不同内容。
    pub fn set_source_content(&self, source_hex: &str, content_id: String) {
        self.inner
            .lock()
            .unwrap()
            .source_overrides
            .insert(source_hex.to_string(), content_id);
    }

    /// 让候选声明非法维度；服务必须在读字节之前拒绝。
    pub fn set_dimensions(&self, content_id: &str, dims: Option<(u32, u32, u32)>) {
        let mut inner = self.inner.lock().unwrap();
        match dims {
            Some(dims) => {
                inner.dimensions.insert(content_id.to_string(), dims);
            }
            None => {
                inner.dimensions.remove(content_id);
            }
        }
    }

    pub fn set_candidate(&self, content_id: &str, path: PathBuf, rep: Representation) {
        self.inner.lock().unwrap().candidates.insert(
            content_id.to_string(),
            Candidate {
                path,
                representation: rep,
            },
        );
    }

    pub fn remove_candidate(&self, content_id: &str) {
        self.inner.lock().unwrap().candidates.remove(content_id);
    }

    /// 只让这条引用的定位停在一次屏障上，用于构造确定性的慢准备交错。
    pub fn set_barrier(&self, content_id: &str, barrier: Option<Arc<Barrier>>) {
        let mut inner = self.inner.lock().unwrap();
        match barrier {
            Some(barrier) => {
                inner.barriers.insert(content_id.to_string(), barrier);
            }
            None => {
                inner.barriers.remove(content_id);
            }
        }
    }

    /// 每次定位都通知一次：测试据此确认新请求已经越过登记点。
    pub fn set_notify(&self, notify: Option<Sender<String>>) {
        self.inner.lock().unwrap().notify = notify;
    }

    pub fn calls(&self, content_id: &str) -> usize {
        *self
            .inner
            .lock()
            .unwrap()
            .calls
            .get(content_id)
            .unwrap_or(&0)
    }

    fn reference(&self, snapshot: &ImagingSnapshot) -> ExternalRef {
        let override_id = self
            .inner
            .lock()
            .unwrap()
            .source_overrides
            .get(snapshot.source.as_hex())
            .cloned();
        let content_id = if let Some(content_id) = override_id {
            content_id
        } else if snapshot.revision >= 1 {
            self.later_id.clone()
        } else {
            self.base_id.clone()
        };
        ExternalRef {
            slot: InputSlot(SLOT),
            content_id,
            interpretation: self.interpretation.load(Ordering::SeqCst),
        }
    }
}

impl ExternalProvider for TestExternalProvider {
    fn refs_for(&self, snapshot: &ImagingSnapshot) -> Vec<ExternalRef> {
        vec![self.reference(snapshot)]
    }

    fn locate(&self, reference: &ExternalRef) -> Result<ExternalCandidate, ServiceError> {
        let (candidate, barrier) = {
            let mut inner = self.inner.lock().unwrap();
            if let Some(notify) = &inner.notify {
                let _ = notify.send(reference.content_id.clone());
            }
            let candidate = inner
                .candidates
                .get(&reference.content_id)
                .cloned()
                .ok_or_else(|| ServiceError::External("candidate_missing".to_string()))?;
            let count = inner.calls.entry(reference.content_id.clone()).or_insert(0);
            *count += 1;
            (
                candidate,
                inner.barriers.get(&reference.content_id).cloned(),
            )
        };
        if let Some(barrier) = barrier {
            // 第一次同步「旧请求确实停在绑定里」，第二次由测试确认新请求登记后再放行。
            barrier.wait();
            barrier.wait();
        }
        let (width, height, channels) = self
            .inner
            .lock()
            .unwrap()
            .dimensions
            .get(&reference.content_id)
            .copied()
            .unwrap_or_else(crate::inputs::dimensions);
        Ok(ExternalCandidate {
            path: candidate.path,
            width,
            height,
            channels,
            layout: candidate.representation.into(),
        })
    }
}

impl From<Representation> for lumicraft_core::StorageLayout {
    fn from(value: Representation) -> Self {
        use lumicraft_core::{AxisOrder, ByteOrder};
        Self {
            axis: match value.axis {
                crate::inputs::Axis::Row => AxisOrder::RowMajor,
                crate::inputs::Axis::Column => AxisOrder::ColumnMajor,
            },
            byte_order: match value.endian {
                crate::inputs::Endian::Little => ByteOrder::Little,
                crate::inputs::Endian::Big => ByteOrder::Big,
            },
        }
    }
}
