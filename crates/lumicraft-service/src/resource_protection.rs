//! V4-21/任务11 · 渲染、出片、备份与恢复的使用保护登记。
//!
//! 从「接纳或装配依赖」开始按身份登记保护，持有期间回收确认必须保留对象；
//! 保护身份命中退休账本时拒绝新绑定，要求调用方重新准备（重新导入或换引用）。
//! 保护是进程内活动占用；持久化退休账本与引用核对仍在 `resource_reclaim`。

use std::collections::{BTreeSet, VecDeque};

use serde::Serialize;

use crate::EditorService;
use crate::error::ServiceError;

/// 活动保护上限（有界 FIFO；同 `op_id` 刷新）。
const PROTECTION_LIMIT: usize = 64;

/// 一条活动保护（对外只读投影）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtectionLeaseView {
    pub op_id: String,
    /// 来源（`backup` / `export` / `import` / `restore`）。
    pub source: String,
    /// 受保护的内容身份（摘要 / 素材前缀 / 模板或预设身份）。
    pub identities: Vec<String>,
}

/// 活动保护句柄；`release`（或 `Drop`）显式释放占用。
#[derive(Debug)]
pub struct ResourceProtection {
    op_id: String,
    released: bool,
}

impl ResourceProtection {
    /// 释放保护；重复释放幂等。
    pub fn release(mut self) {
        self.release_inner();
    }

    fn release_inner(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        if let Ok(mut queue) = SERVICE_PROTECTIONS.lock() {
            queue.retain(|lease| lease.op_id != self.op_id);
        }
    }
}

impl Drop for ResourceProtection {
    fn drop(&mut self) {
        self.release_inner();
    }
}

/// 进程内活动保护账本（与 `EditorService` 实例共存；同一进程仅有一份正式服务）。
static SERVICE_PROTECTIONS: std::sync::Mutex<VecDeque<ProtectionLeaseView>> =
    std::sync::Mutex::new(VecDeque::new());

impl EditorService {
    /// 登记活动保护；任一身份已在退休账本中则整体拒绝，要求重新准备引用。
    ///
    /// # Errors
    ///
    /// 身份为空、已登记退休或保护账本不可写。
    pub fn protect_resource_identities(
        &self,
        op_id: &str,
        source: &str,
        identities: impl IntoIterator<Item = String>,
    ) -> Result<ResourceProtection, ServiceError> {
        if op_id.trim().is_empty() {
            return Err(ServiceError::Fault("resource.protect_op_id"));
        }
        let identities: BTreeSet<String> = identities
            .into_iter()
            .map(|identity| identity.trim().to_string())
            .filter(|identity| !identity.is_empty())
            .collect();
        if let Some(root) = self.storage_data_root() {
            let retired = crate::resource_reclaim::load_retired(&root);
            for identity in &identities {
                if retired.iter().any(|entry| entry.identity == *identity) {
                    return Err(ServiceError::Fault("resource.retired"));
                }
            }
        }
        let mut queue = SERVICE_PROTECTIONS
            .lock()
            .map_err(|_| ServiceError::Fault("resource.protect_busy"))?;
        queue.retain(|lease| lease.op_id != op_id);
        queue.push_back(ProtectionLeaseView {
            op_id: op_id.to_string(),
            source: source.to_string(),
            identities: identities.iter().cloned().collect(),
        });
        while queue.len() > PROTECTION_LIMIT {
            queue.pop_front();
        }
        Ok(ResourceProtection {
            op_id: op_id.to_string(),
            released: false,
        })
    }

    /// 当前活动保护视图（回收确认与界面展示共用）。
    #[must_use]
    pub fn active_resource_protections(&self) -> Vec<ProtectionLeaseView> {
        SERVICE_PROTECTIONS
            .lock()
            .ok()
            .map(|queue| queue.iter().cloned().collect())
            .unwrap_or_default()
    }

    /// 判断一个内容身份是否正被活动占用。
    #[must_use]
    pub fn is_resource_protected(&self, identity: &str) -> bool {
        if identity.is_empty() {
            return false;
        }
        SERVICE_PROTECTIONS.lock().is_ok_and(|queue| {
            queue
                .iter()
                .any(|lease| lease.identities.iter().any(|id| id == identity))
        })
    }

    /// 测试／诊断：清空活动保护账本。
    pub fn clear_resource_protections_for_test() {
        if let Ok(mut queue) = SERVICE_PROTECTIONS.lock() {
            queue.clear();
        }
    }
}
