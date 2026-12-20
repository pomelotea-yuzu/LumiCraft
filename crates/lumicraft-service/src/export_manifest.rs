//! FIX05 · 正式「所选／整组」出片的只读确认清单。
//!
//! 清单独立于批次工作位：准备只做有界的分块摘要与表头核对，不占批位、不持久化、不
//! 留源字节。新意图一到达就淘汰旧代次，旧准备的迟到成功与错误都不能发布。接纳时
//! 只认这里发布过的一次性 ID，并沿清单里的确切身份冻结。

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::archive::{SourceBinding, StrictHeader};
use crate::batch_export::ExportScope;
use crate::error::ServiceError;
use crate::workspace::{MAX_GROUP_ITEMS, Workspace};
use crate::{EditorService, lock};

/// 面板发起的一次准备意图。序号由前端在同一会话内单调递增。
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportManifestRequest {
    pub workspace_id: String,
    pub current_photo_id: String,
    pub activation_id: u64,
    pub scope: ExportScope,
    pub intent: u64,
}

/// 面板展示的一行。`kind` 区分会话确认、存档确认、正常无档与不可用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestRow {
    pub photo_id: String,
    pub name: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub variant_name: Option<String>,
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision_token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'static str>,
}

/// 一次性清单：表头固定权威上下文，行固定用户实际看到的确切身份。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportManifest {
    pub manifest_id: u64,
    pub workspace_id: String,
    pub current_photo_id: String,
    pub activation_id: u64,
    pub base_revision: u64,
    pub variant_id: Option<String>,
    pub revision_token: Option<String>,
    pub scope: serde_json::Value,
    /// C22 D3/R15：星标范围准备时钉住的星标代次；仅 Stars 范围为 `Some`。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub star_generation: Option<u64>,
    pub rows: Vec<ManifestRow>,
    pub intent: u64,
}

impl ExportManifest {
    /// 服务的有序范围；只来自准备时的工作区顺序。
    #[must_use]
    pub fn photo_ids(&self) -> Vec<String> {
        self.rows.iter().map(|row| row.photo_id.clone()).collect()
    }

    /// 面板展示过的确切行；接纳只按它冻结，不回读实时状态。
    #[must_use]
    pub fn row(&self, photo_id: &str) -> Option<&ManifestRow> {
        self.rows.iter().find(|row| row.photo_id == photo_id)
    }
}

/// 服务内的清单代次与一次性核验位。
#[derive(Debug, Default)]
pub(crate) struct ManifestState {
    pub(crate) current: Option<ExportManifest>,
    /// 与 `rows` 同序的服务内部源绑定；`None` 表示准备时原片不可读（Stars 不可用行）。
    pub(crate) bindings: Vec<Option<SourceBinding>>,
    pub(crate) preparing_intent: Option<u64>,
    pub(crate) intent_high: u64,
    pub(crate) seq: u64,
    /// 同一服务只允许一份所选／整组接纳准备；不占 `ActiveBatch`。
    pub verifying: bool,
}

fn scope_wire(scope: &ExportScope, ids: &[String]) -> serde_json::Value {
    match scope {
        ExportScope::Current => serde_json::json!({ "scope": "current" }),
        ExportScope::Selected { .. } => {
            serde_json::json!({ "scope": "selected", "selected_ids": ids })
        }
        ExportScope::All => serde_json::json!({ "scope": "all" }),
        ExportScope::Stars => serde_json::json!({ "scope": "stars" }),
    }
}

/// 严格展开范围：越组、重复、空、超限在展开时拒绝，不静默去重。
pub(crate) fn strict_scope_ids(
    group: &Workspace,
    current: &str,
    scope: &ExportScope,
) -> Result<Vec<String>, ServiceError> {
    if group.find(current).is_none() {
        return Err(ServiceError::Fault("workspace.photo"));
    }
    let raw: Vec<String> = match scope {
        ExportScope::Current => vec![current.to_string()],
        ExportScope::Selected { selected_ids } => selected_ids.clone(),
        ExportScope::All => group.entries.iter().map(|e| e.photo_id.clone()).collect(),
        ExportScope::Stars => group.stars.clone(),
    };
    if raw.is_empty() || raw.len() > MAX_GROUP_ITEMS {
        return Err(ServiceError::Fault("export.empty"));
    }
    let mut seen = std::collections::BTreeSet::new();
    for id in &raw {
        if group.find(id).is_none() || !seen.insert(id.as_str()) {
            return Err(ServiceError::Fault("export.scope"));
        }
    }
    let order: Vec<&str> = group.entries.iter().map(|e| e.photo_id.as_str()).collect();
    let mut ids = raw;
    ids.sort_by_key(|id| {
        order
            .iter()
            .position(|x| *x == id.as_str())
            .unwrap_or(usize::MAX)
    });
    Ok(ids)
}

/// 有界分块摘要：逐块读、逐块检查代次，立刻释放额度；不显影、不驻留全组字节。
pub(crate) fn digest_bounded(
    path: &Path,
    max_bytes: u64,
    still_current: &impl Fn() -> bool,
) -> Result<(PathBuf, String), ServiceError> {
    let canonical = path
        .canonicalize()
        .map_err(|_| ServiceError::Fault("source.unavailable"))?;
    let declared = std::fs::metadata(&canonical)
        .map_err(|_| ServiceError::Fault("source.unavailable"))?
        .len();
    if declared > max_bytes {
        return Err(ServiceError::Budget("source.limit"));
    }
    let mut file = File::open(&canonical).map_err(|_| ServiceError::Fault("source.unavailable"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        if !still_current() {
            return Err(ServiceError::Stale("manifest.intent"));
        }
        let read = file
            .read(&mut buffer)
            .map_err(|_| ServiceError::Fault("source.unavailable"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in &digest {
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok((canonical, hex))
}

impl EditorService {
    /// 发布一份只读确认清单。新意图到达即淘汰旧清单；迟到结果不得覆盖新代次。
    ///
    /// # Errors
    ///
    /// 意图过期、范围非法、会话失配、原片不可用或存档不可用。
    pub fn prepare_export_manifest(
        &self,
        req: &ExportManifestRequest,
    ) -> Result<ExportManifest, ServiceError> {
        self.prepare_export_manifest_mode(req, false)
    }

    /// Prepare a desktop export while preserving unreadable non-current rows.
    ///
    /// # Errors
    ///
    /// Stale context, unavailable current source or unavailable archive.
    pub fn prepare_desktop_export_manifest(
        &self,
        req: &ExportManifestRequest,
    ) -> Result<ExportManifest, ServiceError> {
        self.prepare_export_manifest_mode(req, true)
    }

    fn prepare_export_manifest_mode(
        &self,
        req: &ExportManifestRequest,
        keep_bad_rows: bool,
    ) -> Result<ExportManifest, ServiceError> {
        {
            let mut state = lock(&self.manifest)?;
            if req.intent <= state.intent_high {
                return Err(ServiceError::Stale("manifest.intent"));
            }
            state.intent_high = req.intent;
            state.preparing_intent = Some(req.intent);
            state.current = None;
        }
        let result = self.prepare_manifest_inner(req, keep_bad_rows);
        let mut state = lock(&self.manifest)?;
        if state.preparing_intent != Some(req.intent) {
            return Err(ServiceError::Stale("manifest.intent"));
        }
        state.preparing_intent = None;
        let (manifest, bindings) = result?;
        state.current = Some(manifest.clone());
        state.bindings = bindings;
        Ok(manifest)
    }

    #[allow(
        clippy::too_many_lines,
        reason = "清单准备按固定顺序完成权威核对、验源与严格表头"
    )]
    fn prepare_manifest_inner(
        &self,
        req: &ExportManifestRequest,
        keep_bad_rows: bool,
    ) -> Result<(ExportManifest, Vec<Option<SourceBinding>>), ServiceError> {
        if matches!(req.scope, ExportScope::Current) {
            return Err(ServiceError::Fault("manifest.scope"));
        }
        let still_current =
            || lock(&self.manifest).is_ok_and(|state| state.preparing_intent == Some(req.intent));
        let (group, current, activation, revision, variant_id, token, current_sha, star_generation) = {
            let state = lock(&self.state)?;
            let group = state
                .workspace
                .clone()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            let current = group
                .current
                .clone()
                .ok_or(ServiceError::Fault("workspace.current"))?;
            if group.id != req.workspace_id || current != req.current_photo_id {
                return Err(ServiceError::Stale("manifest.workspace"));
            }
            if state.activation_id != req.activation_id {
                return Err(ServiceError::Stale("manifest.activation"));
            }
            let ledger = state.ledger.as_ref().ok_or(ServiceError::NoSession)?;
            if ledger.is_frozen() {
                return Err(ServiceError::Stale("manifest.revision"));
            }
            let star_generation = if matches!(req.scope, ExportScope::Stars) {
                Some(group.star_generation)
            } else {
                None
            };
            (
                group,
                current,
                state.activation_id,
                ledger.revision(),
                state.variant.as_ref().map(|v| v.variant_id.clone()),
                state.variant.as_ref().map(|v| v.revision_token.clone()),
                state.binding.as_ref().map(|b| b.sha256.clone()),
                star_generation,
            )
        };
        let ids = strict_scope_ids(&group, &current, &req.scope)?;
        let entries = ids
            .iter()
            .map(|id| {
                group
                    .find(id)
                    .cloned()
                    .ok_or(ServiceError::Fault("workspace.photo"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let max_bytes = self.budget.config().max_source_bytes;
        // C22 D3/R16：Stars 清单里准备时不可读的**非当前**原片保留原位与稳定原因，
        // 不生成源绑定、不成失败整单；其它范围沿用原严格失败策略。
        let tolerate_unreadable = keep_bad_rows || matches!(req.scope, ExportScope::Stars);
        let mut digests: Vec<Option<SourceBinding>> = Vec::with_capacity(entries.len());
        let mut unreadable: Vec<Option<&'static str>> = vec![None; entries.len()];
        for (index, entry) in entries.iter().enumerate() {
            match digest_bounded(&entry.path, max_bytes, &still_current) {
                Ok((canonical, sha)) => {
                    let is_current = entry.photo_id == current;
                    if is_current && current_sha.as_deref().is_some_and(|known| known != sha) {
                        return Err(ServiceError::Stale("manifest.current"));
                    }
                    digests.push(Some(SourceBinding::new(canonical, sha)));
                }
                Err(error) => {
                    if tolerate_unreadable && entry.photo_id != current {
                        unreadable[index] = Some(match error.stable_code().as_str() {
                            "service.budget.source.limit" => "source.limit",
                            _ => "source.unavailable",
                        });
                        digests.push(None);
                    } else {
                        return Err(error);
                    }
                }
            }
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let noncurrent: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| (entry.photo_id != current).then_some(index))
            .filter(|i| digests[*i].is_some())
            .collect();
        let bindings: Vec<SourceBinding> = noncurrent
            .iter()
            .filter_map(|i| digests[*i].clone())
            .collect();
        let headers = if bindings.is_empty() {
            Vec::new()
        } else {
            archive.strict_headers(&bindings)?
        };
        if !still_current() {
            return Err(ServiceError::Stale("manifest.intent"));
        }
        let mut header_iter = headers.into_iter();
        let mut rows = Vec::with_capacity(entries.len());
        for (index, entry) in entries.iter().enumerate() {
            let row = if entry.photo_id == current {
                ManifestRow {
                    photo_id: entry.photo_id.clone(),
                    name: entry.name.clone(),
                    kind: "currentConfirmed",
                    variant_id: variant_id.clone(),
                    variant_name: None,
                    revision,
                    revision_token: token.clone(),
                    reason: None,
                }
            } else if let Some(reason) = unreadable[index] {
                // 准备时原片不可读：保留原位置和稳定原因，不消耗表头、不成可出项。
                ManifestRow {
                    photo_id: entry.photo_id.clone(),
                    name: entry.name.clone(),
                    kind: "unavailable",
                    variant_id: None,
                    variant_name: None,
                    revision: 0,
                    revision_token: None,
                    reason: Some(reason),
                }
            } else {
                match header_iter
                    .next()
                    .unwrap_or(StrictHeader::Unavailable("archive.unreadable"))
                {
                    StrictHeader::Confirmed {
                        variant_id: id,
                        variant_name,
                        revision,
                        revision_token,
                    } => ManifestRow {
                        photo_id: entry.photo_id.clone(),
                        name: entry.name.clone(),
                        kind: "archiveConfirmed",
                        variant_id: Some(id),
                        variant_name: Some(variant_name),
                        revision,
                        revision_token: Some(revision_token),
                        reason: None,
                    },
                    StrictHeader::NoRecord => ManifestRow {
                        photo_id: entry.photo_id.clone(),
                        name: entry.name.clone(),
                        kind: "noRecord",
                        variant_id: None,
                        variant_name: None,
                        revision: 0,
                        revision_token: None,
                        reason: None,
                    },
                    StrictHeader::Unavailable(reason) => ManifestRow {
                        photo_id: entry.photo_id.clone(),
                        name: entry.name.clone(),
                        kind: "unavailable",
                        variant_id: None,
                        variant_name: None,
                        revision: 0,
                        revision_token: None,
                        reason: Some(reason),
                    },
                }
            };
            rows.push(row);
        }
        let manifest_id = {
            let mut state = lock(&self.manifest)?;
            state.seq += 1;
            state.seq
        };
        Ok((
            ExportManifest {
                manifest_id,
                workspace_id: group.id,
                current_photo_id: current,
                activation_id: activation,
                base_revision: revision,
                variant_id,
                revision_token: token,
                scope: scope_wire(&req.scope, &ids),
                star_generation,
                rows,
                intent: req.intent,
            },
            digests,
        ))
    }

    /// 作废所指代次及更旧的准备；新意图与已接纳批次不受影响。
    pub fn cancel_export_manifest(&self, intent: u64) {
        if let Ok(mut state) = lock(&self.manifest) {
            if intent >= state.intent_high {
                state.intent_high = intent.saturating_add(1);
            }
            if state
                .preparing_intent
                .is_some_and(|running| running <= intent)
            {
                state.preparing_intent = None;
            }
            if state.current.as_ref().is_some_and(|m| m.intent <= intent) {
                state.current = None;
                state.bindings.clear();
            }
        }
    }

    /// 安装接纳核验位；同一服务同时只允许一份所选／整组准备。
    /// # Errors
    ///
    /// 已有清单在途或状态锁不可用时返回错误。
    pub fn begin_manifest_verify(&self) -> Result<(), ServiceError> {
        let mut state = lock(&self.manifest)?;
        if state.verifying {
            return Err(ServiceError::Stale("manifest.verifying"));
        }
        state.verifying = true;
        Ok(())
    }

    pub fn end_manifest_verify(&self) {
        if let Ok(mut state) = lock(&self.manifest) {
            state.verifying = false;
        }
    }
}
