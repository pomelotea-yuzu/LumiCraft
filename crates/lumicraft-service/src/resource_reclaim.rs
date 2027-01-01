//! V4-21/任务11 · 有明确归属且无引用受管对象的永久回收。
//!
//! 口径（设计 §6）：回收前引用核对必须全部核清且无任何引用（含活动占用保护与
//! 备份中未自带载荷的快照依赖）；**先登记退休**（数据根 `resource-retired.json`，
//! 含内容指纹），再清理归属明确的文件与目录行；重试时核对退休记录与现有文件
//! 身份——对象被重新导入（身份不同）则跳过不删。外部文件与字体只提供隐藏，
//! 拒绝回收。操作按 `op_id` 记录，回执丢失可按身份查询，重复提交复用原结果；
//! 退休账本持久化使重开可显示回收状态与实际释放量。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::EditorService;
use crate::error::ServiceError;

/// 退休账本文件名（数据根下，原子替换更新）。
pub const RETIRED_LEDGER_FILE: &str = "resource-retired.json";
/// 回收操作记录上限（进程内有界 FIFO）。
const RECLAIM_LOG_LIMIT: usize = 64;

/// 一条退休记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RetiredEntry {
    /// 触发退休的操作 ID（删除失败时按同一 `op_id` 续跑）。
    pub op_id: String,
    pub entry_id: String,
    /// 内容指纹（LUT 摘要 / 素材 24 位前缀 / 模板 `asset_id` / 预设 id）。
    pub identity: String,
    pub retired_at: i64,
    /// `registered`（已退休待删）/ `reclaimed`（已释放）/ `failed`（删除失败，可重试）。
    pub state: String,
    /// 已实际释放字节（仅 `reclaimed` 有值）。
    pub freed_bytes: u64,
}

/// 读退休账本；缺失/损坏回落空账本（保守：重试按现地身份核对）。
#[must_use]
pub fn load_retired(data_root: &Path) -> Vec<RetiredEntry> {
    let Ok(text) = std::fs::read_to_string(data_root.join(RETIRED_LEDGER_FILE)) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

/// 原子替换退休账本。
///
/// # Errors
///
/// 数据根不可写时返回错误（退休未登记则不得开始删除）。
pub fn save_retired(data_root: &Path, entries: &[RetiredEntry]) -> Result<(), ServiceError> {
    let text = serde_json::to_vec_pretty(entries)
        .map_err(|_| ServiceError::Fault("resource.retired_serialize"))?;
    let path = data_root.join(RETIRED_LEDGER_FILE);
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &text).map_err(|_| ServiceError::Fault("resource.retired_write"))?;
    std::fs::rename(&tmp, &path).map_err(|_| ServiceError::Fault("resource.retired_write"))?;
    Ok(())
}

/// 登记或更新一条退休记录（同 `entry_id` 去重）。
///
/// # Errors
///
/// 账本写盘失败时返回错误。
pub fn upsert_retired(data_root: &Path, mut entry: RetiredEntry) -> Result<(), ServiceError> {
    let mut entries = load_retired(data_root);
    entries.retain(|existing| existing.entry_id != entry.entry_id);
    if entry.retired_at == 0 {
        entry.retired_at = crate::archive::now_seconds();
    }
    entries.push(entry);
    save_retired(data_root, &entries)
}

/// 回收结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimOutcome {
    pub op_id: String,
    /// 已回收：`entry_id` → 实际释放字节。
    pub reclaimed: Vec<(String, u64)>,
    /// 跳过（重新导入身份不符 / 非受管 / 引用未核清）。
    pub skipped: Vec<(String, String)>,
    pub freed_bytes: u64,
    /// `reclaimed` / `partial` / `blocked`。
    pub status: String,
}

/// 回收请求。
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReclaimRequest {
    pub op_id: String,
    pub entry_ids: Vec<String>,
}

/// 目录字节估算（回收量核对）。
fn dir_size(dir: &Path) -> Option<u64> {
    let read = std::fs::read_dir(dir).ok()?;
    let mut total = 0u64;
    for item in read.flatten() {
        if let Ok(meta) = item.metadata() {
            if meta.is_file() {
                total += meta.len();
            } else if meta.is_dir() {
                total += dir_size(&item.path()).unwrap_or(0);
            }
        }
    }
    Some(total)
}

/// LUT 受管对象根（与目录投影同一位置）。
fn lut_dir(service: &EditorService, data_root: &Path) -> PathBuf {
    service.lut_snapshot().ok().flatten().map_or_else(
        || data_root.join("workspace"),
        |lut| lut.data_dir().to_path_buf(),
    )
}

/// 一条待回收受管实体的解析结果。
struct ManagedTarget {
    identity: String,
    /// 归属明确的受管文件/目录（删除前后可衡量实际释放字节）；目录行删除另计。
    owned_paths: Vec<PathBuf>,
    bytes: u64,
    delete: fn(&EditorService, &str) -> Result<bool, ServiceError>,
}

fn delete_lut(service: &EditorService, id: &str) -> Result<bool, ServiceError> {
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let changed = archive.delete_lut_asset(id)?;
    let _ = archive.delete_style_meta(crate::archive::StyleKind::Lut, id);
    Ok(changed)
}

fn delete_preset(service: &EditorService, id: &str) -> Result<bool, ServiceError> {
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    let changed = archive.delete_preset(id)?;
    let _ = archive.delete_style_meta(crate::archive::StyleKind::Preset, id);
    Ok(changed)
}

fn delete_template(service: &EditorService, id: &str) -> Result<bool, ServiceError> {
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    archive.delete_layout_asset(id)?;
    let _ = archive.delete_style_meta(crate::archive::StyleKind::Template, id);
    Ok(true)
}

fn delete_watermark(service: &EditorService, id: &str) -> Result<bool, ServiceError> {
    let archive = service
        .archive_handle()
        .ok_or(ServiceError::Fault("archive.detached"))?;
    Ok(archive.delete_watermark_resource(id)?)
}

/// 解析一条受管实体的内容身份、归属路径与删除动作。
fn resolve_target(
    service: &EditorService,
    data_root: &Path,
    category: &str,
    resource_id: &str,
) -> Result<Option<ManagedTarget>, ServiceError> {
    match category {
        "lut" => {
            let archive = service
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let Some(asset) = archive.lut_asset(resource_id)? else {
                return Ok(None);
            };
            // 只删受管对象目录，不触碰 location 可能携带的旧外部路径。
            let object_dir = lut_dir(service, data_root)
                .join(crate::archive::LUT_ASSET_DIR)
                .join(resource_id);
            let bytes = dir_size(&object_dir).unwrap_or(asset.size_bytes);
            Ok(Some(ManagedTarget {
                identity: asset.content_sha256.clone(),
                owned_paths: vec![object_dir],
                bytes,
                delete: delete_lut,
            }))
        }
        "material" | "badge" => {
            let object = data_root
                .join("composition-assets")
                .join(format!("{resource_id}.png"));
            if !object.is_file() {
                return Ok(None);
            }
            let bytes = std::fs::metadata(&object).map_or(0, |meta| meta.len());
            Ok(Some(ManagedTarget {
                identity: resource_id.to_string(),
                owned_paths: vec![object],
                bytes,
                delete: |_, _| Ok(true),
            }))
        }
        "template" => {
            let archive = service
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let Some(record) = archive.load_layout_asset(resource_id)? else {
                return Ok(None);
            };
            let bytes = serde_json::to_vec(&record.document)
                .map_or(0, |bytes| u64::try_from(bytes.len()).unwrap_or(0));
            Ok(Some(ManagedTarget {
                identity: resource_id.to_string(),
                owned_paths: Vec::new(),
                bytes,
                delete: delete_template,
            }))
        }
        "preset" => {
            let archive = service
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let record = archive.load_preset(resource_id)?;
            let bytes = crate::patch::to_json(&record.patch)
                .map_or(0, |text| u64::try_from(text.len()).unwrap_or(0));
            Ok(Some(ManagedTarget {
                identity: crate::preset::patch_fingerprint(&record.patch),
                owned_paths: Vec::new(),
                bytes,
                delete: delete_preset,
            }))
        }
        "watermark" => {
            let archive = service
                .archive_handle()
                .ok_or(ServiceError::Fault("archive.detached"))?;
            let Some(record) = archive
                .list_watermark_resources()?
                .into_iter()
                .find(|wm| wm.watermark_id == resource_id)
            else {
                return Ok(None);
            };
            Ok(Some(ManagedTarget {
                identity: record.content_id(),
                owned_paths: Vec::new(),
                bytes: 0,
                delete: delete_watermark,
            }))
        }
        _ => Ok(None),
    }
}

impl EditorService {
    /// 保留回收结果（有界 FIFO；重复提交复用原结果）。
    pub(crate) fn remember_reclaim_outcome(&self, outcome: &ReclaimOutcome) {
        let Ok(mut queue) = self.reclaim_log.lock() else {
            return;
        };
        queue.retain(|(op, _)| op != &outcome.op_id);
        queue.push_back((outcome.op_id.clone(), outcome.clone()));
        while queue.len() > RECLAIM_LOG_LIMIT {
            queue.pop_front();
        }
    }

    /// 按 `op_id` 取回已记录的回收结果（回执丢失核对）。
    #[must_use]
    pub fn resource_reclaim_recorded(&self, op_id: &str) -> Option<ReclaimOutcome> {
        self.reclaim_log
            .lock()
            .ok()?
            .iter()
            .find(|(op, _)| op == op_id)
            .map(|(_, outcome)| outcome.clone())
    }

    /// 回收操作历史（重开后由持久退休账本重建，显示状态与实际释放量）。
    #[must_use]
    pub fn resource_reclaim_history(&self) -> Vec<ReclaimOutcome> {
        let mut outcomes: Vec<ReclaimOutcome> = self
            .reclaim_log
            .lock()
            .ok()
            .map(|queue| queue.iter().map(|(_, outcome)| outcome.clone()).collect())
            .unwrap_or_default();
        let mut by_op: std::collections::BTreeMap<String, (Vec<(String, u64)>, u64)> =
            std::collections::BTreeMap::new();
        for entry in self.resource_retired_entries() {
            if entry.state == "reclaimed" {
                let slot = by_op.entry(entry.op_id).or_default();
                slot.0.push((entry.entry_id, entry.freed_bytes));
                slot.1 += entry.freed_bytes;
            }
        }
        for (op_id, (mut reclaimed, freed_bytes)) in by_op {
            if outcomes.iter().any(|item| item.op_id == op_id) {
                continue;
            }
            reclaimed.sort();
            outcomes.push(ReclaimOutcome {
                op_id,
                reclaimed,
                skipped: Vec::new(),
                freed_bytes,
                status: "reclaimed".to_string(),
            });
        }
        outcomes.sort_by(|a, b| a.op_id.cmp(&b.op_id));
        outcomes
    }

    /// 持久化退休账本（重开可核对已退休身份与释放量）。
    #[must_use]
    pub fn resource_retired_entries(&self) -> Vec<RetiredEntry> {
        self.storage_data_root()
            .map(|root| load_retired(&root))
            .unwrap_or_default()
    }

    /// 永久回收：逐条目核对引用 → 登记退休 → 确认复核 → 清理文件与目录行。
    ///
    /// # Errors
    ///
    /// 条目身份不合法、非受管类别、退休登记失败或删除失败（记录留在账本可续跑）。
    #[allow(
        clippy::too_many_lines,
        reason = "逐类别回收集中一处：引用核对、退休登记、确认复核与清理各有明确失败边界"
    )]
    pub fn resource_reclaim(
        &self,
        request: &ReclaimRequest,
    ) -> Result<ReclaimOutcome, ServiceError> {
        if request.op_id.trim().is_empty() {
            return Err(ServiceError::Fault("resource.reclaim_op_id"));
        }
        // 回执丢失：重复提交复用原结果。
        if let Some(recorded) = self.resource_reclaim_recorded(&request.op_id) {
            return Ok(recorded);
        }
        let data_root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let retired_before = load_retired(&data_root);
        let mut reclaimed = Vec::new();
        let mut skipped = Vec::new();
        let mut freed_total = 0u64;

        for entry_id in &request.entry_ids {
            let Some((category, resource_id)) = entry_id.split_once(':') else {
                skipped.push((entry_id.clone(), "resource.entry_id".to_string()));
                continue;
            };
            if !matches!(
                category,
                "lut" | "material" | "badge" | "template" | "preset" | "watermark"
            ) || (category == "preset" && resource_id.parse::<i64>().is_err())
            {
                // 外部文件、系统字体与随应用附带的内置风格只提供隐藏，拒绝回收。
                skipped.push((entry_id.clone(), "resource.hide_only".to_string()));
                continue;
            }
            let Some(target) = resolve_target(self, &data_root, category, resource_id)? else {
                skipped.push((entry_id.clone(), "resource.entry_missing".to_string()));
                continue;
            };
            // 重试核对退休账本：同身份才可续删；已重新导入的新对象跳过不碰。
            if let Some(prior) = retired_before
                .iter()
                .find(|entry| entry.entry_id == *entry_id && entry.state != "blocked")
                && prior.identity != target.identity
            {
                skipped.push((entry_id.clone(), "resource.reimported".to_string()));
                continue;
            }
            // 引用核对：全部核清且无任何引用（含活动保护与备份快照）才允许回收。
            let check = self.resource_references(entry_id)?;
            if !check.scan_complete
                || check
                    .sources
                    .iter()
                    .any(|view| !view.checked || !view.hits.is_empty())
            {
                skipped.push((entry_id.clone(), "resource.still_referenced".to_string()));
                continue;
            }
            // 保护先登记：在相关写入协调范围内标记已退休与目录变更。
            let mut ledger = load_retired(&data_root);
            ledger.retain(|entry| entry.entry_id != *entry_id);
            ledger.push(RetiredEntry {
                op_id: request.op_id.clone(),
                entry_id: entry_id.clone(),
                identity: target.identity.clone(),
                retired_at: crate::archive::now_seconds(),
                state: "registered".to_string(),
                freed_bytes: 0,
            });
            save_retired(&data_root, &ledger)?;

            // 确认复核：再次核对引用与活动占用（覆盖扫描后新接纳的冻结票/占用）。
            let recheck = self.resource_references(entry_id)?;
            if !recheck.scan_complete
                || recheck
                    .sources
                    .iter()
                    .any(|view| !view.checked || !view.hits.is_empty())
            {
                ledger.retain(|entry| entry.entry_id != *entry_id);
                save_retired(&data_root, &ledger)?;
                skipped.push((entry_id.clone(), "resource.reference_changed".to_string()));
                continue;
            }
            // 身份复核：当前对象仍与退休登记一致。
            let Some(current) = resolve_target(self, &data_root, category, resource_id)? else {
                ledger.retain(|entry| entry.entry_id != *entry_id);
                save_retired(&data_root, &ledger)?;
                skipped.push((entry_id.clone(), "resource.entry_missing".to_string()));
                continue;
            };
            if current.identity != target.identity {
                ledger.retain(|entry| entry.entry_id != *entry_id);
                save_retired(&data_root, &ledger)?;
                skipped.push((entry_id.clone(), "resource.reimported".to_string()));
                continue;
            }

            // 归属明确才删文件：只删除受管路径（目录或文件），外部位置永不触碰。
            let mut freed = 0u64;
            for path in &target.owned_paths {
                let size = if path.is_dir() {
                    dir_size(path).unwrap_or(0)
                } else {
                    std::fs::metadata(path).map_or(0, |meta| meta.len())
                };
                let removed = if path.is_dir() {
                    std::fs::remove_dir_all(path)
                } else if path.is_file() {
                    std::fs::remove_file(path)
                } else {
                    Ok(())
                };
                if let Err(error) = removed {
                    if let Some(record) =
                        ledger.iter_mut().find(|entry| entry.entry_id == *entry_id)
                    {
                        record.state = "failed".to_string();
                    }
                    let _ = save_retired(&data_root, &ledger);
                    return Err(ServiceError::Fault(match error.kind() {
                        std::io::ErrorKind::PermissionDenied => "resource.delete_denied",
                        _ => "resource.reclaim_delete",
                    }));
                }
                freed += size;
            }
            // 目录行最后删除；失败同样留下 failed 退休记录供续跑。
            if (target.delete)(self, resource_id).is_err() {
                if let Some(record) = ledger.iter_mut().find(|entry| entry.entry_id == *entry_id) {
                    record.state = "failed".to_string();
                }
                let _ = save_retired(&data_root, &ledger);
                return Err(ServiceError::Fault("resource.reclaim_delete"));
            }
            freed += target.bytes;
            if let Some(record) = ledger.iter_mut().find(|entry| entry.entry_id == *entry_id) {
                record.state = "reclaimed".to_string();
                record.freed_bytes = freed;
            }
            save_retired(&data_root, &ledger)?;
            reclaimed.push((entry_id.clone(), freed));
            freed_total += freed;
        }

        let status = if reclaimed.is_empty() {
            "blocked"
        } else if skipped.is_empty() {
            "reclaimed"
        } else {
            "partial"
        };
        let outcome = ReclaimOutcome {
            op_id: request.op_id.clone(),
            reclaimed,
            skipped,
            freed_bytes: freed_total,
            status: status.to_string(),
        };
        self.remember_reclaim_outcome(&outcome);
        Ok(outcome)
    }
}
