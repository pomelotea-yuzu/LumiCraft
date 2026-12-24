//! V3-06 · 选片标记与命名组图的服务编排。
//!
//! 标记读取把工作区成员与已验源绑定、已确认配对一并投影：普通文件读 `photo_mark`，
//! 配对的一侧读 `pair_group.shared_flag`。批量写把普通标记、配对共享标记、本次确认的
//! 配对与 undo 交给存档的一次事务（见 [`crate::archive::curation`]），前端只拿到修订
//! 回执，迟到写按修订拒绝。
//!
//! 组图在独立存档表上做稳定 ID + 条件写；成员保存文件绑定与版本引用（原片为空串），
//! 换序、增删与布局都按组修订乐观写，冲突保留上次成功结构。
#![allow(clippy::too_many_lines, clippy::doc_markdown)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::archive::{
    MarkEntity, MarkItem, NewPhotoSetMember, PREVIEW_MODE_SMALL_SQUARE, PhotoSetLayout,
    PhotoSetMemberRecord, PhotoSetRecord, SharedFlag, SourceBinding,
};
use crate::error::ServiceError;
use crate::lock;
use crate::verify::Verification;

use crate::EditorService;

fn new_pair_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("p{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

fn new_set_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("s{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

fn new_member_id() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    format!("sm{nanos:016x}{:08x}", SEQ.fetch_add(1, Ordering::SeqCst))
}

fn flag_code(flag: SharedFlag) -> u8 {
    match flag {
        SharedFlag::None => 0,
        SharedFlag::Picked => 1,
        SharedFlag::Selected => 2,
        SharedFlag::Rejected => 3,
    }
}

/// 一条批量打标输入。成员用清单里的 photoId；配对用 pairId + 两侧 photoId（确认时用绑定）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkRequest {
    /// undo 分组：通常为来源 id（工作区 id 或组图 id）。
    pub scope: String,
    /// 冻结时的绑定代次：重连/换目录后旧申请按过期退回。
    pub binding_generation: u64,
    pub items: Vec<MarkRequestItem>,
}

/// 打标输入项：前端只持有 photo_id（协议不传路径/摘要），绑定由服务按成员身份解析。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkRequestItem {
    /// 独立文件：按 photo_id 解析已验源绑定。
    File {
        photo_id: String,
        expected_revision: u64,
        flag: SharedFlag,
    },
    /// 已持久配对：按 pair_id 条件写共享标记。
    Pair {
        pair_id: String,
        expected_revision: u64,
        flag: SharedFlag,
    },
    /// 显式确认共享标记：按两侧 photo_id 解析绑定并核对两侧独立标记修订。
    ConfirmPair {
        raw_id: String,
        jpeg_id: String,
        expected_raw_revision: u64,
        expected_jpeg_revision: u64,
        flag: SharedFlag,
    },
}

/// 补验绑定后、进入短提交区前的内部目标（已解析成源绑定）。
enum ResolvedTarget {
    File {
        photo_id: String,
        binding: SourceBinding,
        expected_revision: u64,
        flag: SharedFlag,
    },
    Pair {
        pair_id: String,
        expected_revision: u64,
        expected_raw: Option<SourceBinding>,
        expected_jpeg: Option<SourceBinding>,
        flag: SharedFlag,
    },
    ConfirmPair {
        raw_id: String,
        jpeg_id: String,
        raw: SourceBinding,
        jpeg: SourceBinding,
        expected_raw_revision: u64,
        expected_jpeg_revision: u64,
        flag: SharedFlag,
    },
}

impl EditorService {
    /// V3-13/R2：为"从未进修图"的工作区成员补验源绑定。
    ///
    /// 纯浏览成员尚无 verified/expected binding，直接改标会失败。这里按成员路径在同一
    /// 来源根内现场核验摘要、建立绑定并写回成员条目（与正式验源同一类型），随后走原有
    /// 改标事务。核验失败的成员返回错误，保留已保存标记，绝不用无绑定身份写标。
    ///
    /// # Errors
    ///
    /// 无工作区、成员不存在、核验不符/缺失/不可用时返回稳定错误码。
    fn ensure_binding_for_photo(&self, photo_id: &str) -> Result<SourceBinding, ServiceError> {
        let (path, root, expected, scope, generation) = {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            let entry = ws
                .find(photo_id)
                .ok_or(ServiceError::Stale("curation.photo"))?;
            (
                entry.path.clone(),
                ws.root_path.clone(),
                entry
                    .verified_binding
                    .clone()
                    .or_else(|| entry.expected_binding.clone()),
                ws.id.clone(),
                ws.binding_generation,
            )
        };
        let yes = || true;
        let max_bytes = self.budget.config().max_source_bytes;
        let verification = crate::verify::verify_source(
            &path,
            root.as_deref(),
            expected.as_ref(),
            max_bytes,
            &yes,
        );
        let binding = match verification {
            Verification::Verified(b) | Verification::Unverified(b) => b,
            Verification::Missing => return Err(ServiceError::Fault("source.missing")),
            Verification::Mismatch => return Err(ServiceError::Stale("source.mismatch")),
            Verification::Retryable(e) => return Err(e),
        };
        // 写回成员，后续切图/改标复用，不重复读摘要。
        {
            let mut state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_mut()
                .filter(|w| w.id == scope && w.binding_generation == generation)
                .ok_or(ServiceError::Stale("workspace"))?;
            ws.record_verified_binding(photo_id, binding.clone());
        }
        Ok(binding)
    }

    /// 读取当前工作区每条成员的标记与修订，按 photo_id 索引。只为可见清单服务，不读原片像素。
    /// 已确认配对按共享标记给两侧同一个值，并回传 pair 描述供前端合并投影。
    ///
    /// # Errors
    ///
    /// 无工作区或存档查询失败时返回稳定错误码。
    pub fn curation_marks(&self, workspace_id: &str) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        let workspace = {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if ws.id != workspace_id {
                return Err(ServiceError::Stale("workspace"));
            }
            ws.clone()
        };
        let paths = archive.curation_known_paths()?;
        let mut entries = Vec::with_capacity(workspace.entries.len());
        for entry in &workspace.entries {
            let mut binding = entry
                .verified_binding
                .clone()
                .or_else(|| entry.expected_binding.clone());
            if binding.is_none()
                && paths.contains(&entry.path)
                && let Ok(found) = self.ensure_binding_for_photo(&entry.photo_id)
            {
                binding = Some(found);
            }
            entries.push((entry.photo_id.clone(), binding));
        }
        let mut flags = BTreeMap::new();
        let mut revisions = BTreeMap::new();
        let mut pairs = Vec::new();
        let mut seen_pairs = std::collections::BTreeSet::new();
        let ids_by_binding: BTreeMap<_, _> = entries
            .iter()
            .filter_map(|(id, b)| {
                b.as_ref()
                    .map(|b| ((b.canonical_path.as_path(), b.sha256.as_str()), id))
            })
            .collect();
        for (photo_id, binding) in &entries {
            let Some(binding) = binding else {
                flags.insert(photo_id.clone(), 0u8);
                revisions.insert(photo_id.clone(), 0u64);
                continue;
            };
            let pair = archive
                .load_pair_by_sha(&binding.sha256)
                .map_err(ServiceError::Archive)?;
            if let Some(pair) = pair.filter(|pair| &pair.raw == binding || &pair.jpeg == binding) {
                let code = flag_code(pair.shared_flag);
                flags.insert(photo_id.clone(), code);
                revisions.insert(photo_id.clone(), pair.revision);
                // 仅一侧在当前清单时也返回共享目标，另一侧为 null。
                if seen_pairs.insert(pair.pair_id.clone()) {
                    let raw_id = ids_by_binding
                        .get(&(pair.raw.canonical_path.as_path(), pair.raw.sha256.as_str()))
                        .copied();
                    let jpeg_id = ids_by_binding
                        .get(&(
                            pair.jpeg.canonical_path.as_path(),
                            pair.jpeg.sha256.as_str(),
                        ))
                        .copied();
                    pairs.push(serde_json::json!({
                        "pairId": pair.pair_id,
                        "rawId": raw_id,
                        "jpegId": jpeg_id,
                        "sharedFlag": code,
                        "editSource": pair.edit_source,
                        "revision": pair.revision,
                    }));
                }
            } else {
                let record = archive.load_mark(binding).map_err(ServiceError::Archive)?;
                flags.insert(
                    photo_id.clone(),
                    record.as_ref().map_or(0, |r| flag_code(r.flag)),
                );
                revisions.insert(photo_id.clone(), record.map_or(0, |r| r.revision));
            }
        }
        Ok(serde_json::json!({ "flags": flags, "revisions": revisions, "pairs": pairs }))
    }

    /// 为当前工作区补轻量元数据：设备（Make/Model）、拍摄时间与是否已存修法。
    /// 只读前部字节探测 EXIF（有界、不解码整图），存档只批量查有无记录；缺信息返回
    /// null/unknown 与待核实数量，前端据此区分「待补齐」与「已确认未知」。
    ///
    /// # Errors
    ///
    /// 无工作区或存档查询失败时返回稳定错误码；单项读失败不挡其余项。
    pub fn curation_metadata(&self, workspace_id: &str) -> Result<serde_json::Value, ServiceError> {
        use std::io::Read as _;
        const PROBE_BYTES: usize = 256 * 1024;
        let (entries, root) = {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if ws.id != workspace_id {
                return Err(ServiceError::Stale("workspace"));
            }
            (
                ws.entries
                    .iter()
                    .map(|e| {
                        (
                            e.photo_id.clone(),
                            e.path.clone(),
                            e.verified_binding
                                .clone()
                                .or_else(|| e.expected_binding.clone()),
                        )
                    })
                    .collect::<Vec<_>>(),
                ws.root_path.clone(),
            )
        };
        // 存档编辑候选：按已验绑定批量查，未验项保持 null 不预判。
        let archive = self.archive_handle();
        let mut edited: BTreeMap<String, Option<bool>> = BTreeMap::new();
        for (photo_id, _, binding) in &entries {
            edited.insert(
                photo_id.clone(),
                binding.as_ref().map(|b| {
                    archive
                        .as_ref()
                        .and_then(|a| a.strict_headers(std::slice::from_ref(b)).ok())
                        .and_then(|rows| {
                            rows.first()
                                .map(|h| !matches!(h, crate::archive::StrictHeader::NoRecord))
                        })
                        .unwrap_or(false)
                }),
            );
        }
        let mut devices = BTreeMap::new();
        let mut times = BTreeMap::new();
        let mut pending = 0usize;
        for (photo_id, path, _) in &entries {
            let Ok(mut file) = std::fs::File::open(path) else {
                devices.insert(photo_id.clone(), serde_json::Value::Null);
                times.insert(photo_id.clone(), serde_json::Value::Null);
                pending += 1;
                continue;
            };
            let mut head = vec![0u8; PROBE_BYTES];
            let n = file.read(&mut head).unwrap_or(0);
            head.truncate(n);
            let meta = lumicraft_io::probe(&head).meta;
            let device = meta.as_ref().and_then(|m| {
                m.body_serial
                    .clone()
                    .or_else(|| match (m.make.as_deref(), m.model.as_deref()) {
                        (Some(make), Some(model)) => Some(format!("{make} {model}")),
                        (Some(make), None) => Some(make.to_string()),
                        (None, Some(model)) => Some(model.to_string()),
                        _ => None,
                    })
            });
            let time = meta.as_ref().and_then(|m| m.date_time_original.clone());
            if device.is_none() || time.is_none() {
                pending += 1;
            }
            devices.insert(
                photo_id.clone(),
                device.map_or(serde_json::Value::Null, serde_json::Value::String),
            );
            times.insert(
                photo_id.clone(),
                time.map_or(serde_json::Value::Null, serde_json::Value::String),
            );
            let _ = &root;
        }
        Ok(serde_json::json!({
            "devices": devices,
            "times": times,
            "edited": edited,
            "pending": pending,
        }))
    }

    /// 一次事务写入一批标记；每条按调用方读到的修订条件更新。
    ///
    /// # Errors
    ///
    /// 无存档、修订冲突或事务失败时返回稳定错误码；冲突由调用方保留已提交值并重试。
    pub fn curation_apply_marks(
        &self,
        req: &MarkRequest,
    ) -> Result<serde_json::Value, ServiceError> {
        self.curation_apply_marks_seen(req, None)
    }

    /// # Errors
    /// 复核后来源内容被替换、来源已切换或修订冲突时拒绝改标。
    pub fn curation_apply_marks_seen(
        &self,
        req: &MarkRequest,
        seen: Option<(&str, &str)>,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        let scoped = self
            .workspace_snapshot()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if scoped.id != req.scope || scoped.binding_generation != req.binding_generation {
            return Err(ServiceError::Stale("workspace"));
        }
        // 工作区锁外补验：比较格看到的原片内容摘要与各目标的源绑定。
        if let Some((id, sha)) = seen {
            let entry = scoped
                .find(id)
                .ok_or(ServiceError::Stale("curation.photo"))?;
            let expected = SourceBinding::new(entry.path.clone(), sha);
            if !matches!(
                crate::verify::verify_source(
                    &entry.path,
                    scoped.root_path.as_deref(),
                    Some(&expected),
                    self.budget.config().max_source_bytes,
                    &|| true
                ),
                Verification::Verified(_)
            ) {
                return Err(ServiceError::Stale("source.mismatch"));
            }
            let mut state = lock(&self.state)?;
            let current = state
                .workspace
                .as_mut()
                .filter(|w| w.id == scoped.id && w.binding_generation == scoped.binding_generation)
                .ok_or(ServiceError::Stale("workspace"))?;
            current.record_verified_binding(id, expected);
        }
        let mut resolved = Vec::with_capacity(req.items.len());
        for item in &req.items {
            match item {
                MarkRequestItem::File {
                    photo_id,
                    expected_revision,
                    flag,
                } => {
                    // V3-13/R2：纯浏览成员现场补验绑定，未在比较格看过原片的也能改标。
                    let binding = self.ensure_binding_for_photo(photo_id)?;
                    resolved.push(ResolvedTarget::File {
                        photo_id: photo_id.clone(),
                        binding,
                        expected_revision: *expected_revision,
                        flag: *flag,
                    });
                }
                MarkRequestItem::Pair {
                    pair_id,
                    expected_revision,
                    flag,
                } => {
                    let pair = archive
                        .load_pair_by_id(pair_id)
                        .map_err(ServiceError::Archive)?
                        .ok_or(ServiceError::Stale("curation.pair"))?;
                    // 配对两侧只有属于当前清单的成员才解析预期绑定；单侧在场仍可共享改标。
                    let mut expected_raw = None;
                    let mut expected_jpeg = None;
                    if let Some(entry) = scoped.find_by_path(&pair.raw.canonical_path) {
                        let binding = self.ensure_binding_for_photo(&entry.photo_id)?;
                        if binding != pair.raw {
                            return Err(ServiceError::Stale("source.mismatch"));
                        }
                        expected_raw = Some(binding);
                    }
                    if let Some(entry) = scoped.find_by_path(&pair.jpeg.canonical_path) {
                        let binding = self.ensure_binding_for_photo(&entry.photo_id)?;
                        if binding != pair.jpeg {
                            return Err(ServiceError::Stale("source.mismatch"));
                        }
                        expected_jpeg = Some(binding);
                    }
                    if expected_raw.is_none() && expected_jpeg.is_none() {
                        return Err(ServiceError::Stale("workspace"));
                    }
                    resolved.push(ResolvedTarget::Pair {
                        pair_id: pair_id.clone(),
                        expected_revision: *expected_revision,
                        expected_raw,
                        expected_jpeg,
                        flag: *flag,
                    });
                }
                MarkRequestItem::ConfirmPair {
                    raw_id,
                    jpeg_id,
                    expected_raw_revision,
                    expected_jpeg_revision,
                    flag,
                } => {
                    let raw = self.ensure_binding_for_photo(raw_id)?;
                    let jpeg = self.ensure_binding_for_photo(jpeg_id)?;
                    resolved.push(ResolvedTarget::ConfirmPair {
                        raw_id: raw_id.clone(),
                        jpeg_id: jpeg_id.clone(),
                        raw,
                        jpeg,
                        expected_raw_revision: *expected_raw_revision,
                        expected_jpeg_revision: *expected_jpeg_revision,
                        flag: *flag,
                    });
                }
            }
        }
        // 短提交区：与工作区替换和重连互斥，复核来源、绑定代次与成员归属直至整批事务结束。
        let gate = lock(&self.curation_commit)?;
        {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if ws.id != req.scope || ws.binding_generation != req.binding_generation {
                return Err(ServiceError::Stale("workspace"));
            }
            for target in &resolved {
                match target {
                    ResolvedTarget::File {
                        photo_id, binding, ..
                    } => {
                        let entry = ws
                            .find(photo_id)
                            .ok_or(ServiceError::Stale("curation.photo"))?;
                        if let Some(current) = entry
                            .verified_binding
                            .as_ref()
                            .or(entry.expected_binding.as_ref())
                            && current != binding
                        {
                            return Err(ServiceError::Stale("source.mismatch"));
                        }
                    }
                    ResolvedTarget::Pair {
                        expected_raw,
                        expected_jpeg,
                        ..
                    } => {
                        for expected in [expected_raw, expected_jpeg].into_iter().flatten() {
                            let present = ws.entries.iter().any(|entry| {
                                entry.verified_binding.as_ref() == Some(expected)
                                    || entry.expected_binding.as_ref() == Some(expected)
                            });
                            if !present {
                                return Err(ServiceError::Stale("source.mismatch"));
                            }
                        }
                    }
                    ResolvedTarget::ConfirmPair {
                        raw_id,
                        jpeg_id,
                        raw,
                        jpeg,
                        ..
                    } => {
                        for (photo_id, binding) in [(raw_id, raw), (jpeg_id, jpeg)] {
                            let entry = ws
                                .find(photo_id)
                                .ok_or(ServiceError::Stale("curation.photo"))?;
                            if let Some(current) = entry
                                .verified_binding
                                .as_ref()
                                .or(entry.expected_binding.as_ref())
                                && current != binding
                            {
                                return Err(ServiceError::Stale("source.mismatch"));
                            }
                        }
                    }
                }
            }
        }
        let mut items = Vec::with_capacity(resolved.len());
        for target in resolved {
            match target {
                ResolvedTarget::File {
                    binding,
                    expected_revision,
                    flag,
                    ..
                } => items.push(MarkItem {
                    entity: MarkEntity::File {
                        binding,
                        expected_revision,
                    },
                    flag,
                }),
                ResolvedTarget::Pair {
                    pair_id,
                    expected_revision,
                    expected_raw,
                    expected_jpeg,
                    flag,
                } => items.push(MarkItem {
                    entity: MarkEntity::Pair {
                        pair_id,
                        expected_revision,
                        expected_raw,
                        expected_jpeg,
                    },
                    flag,
                }),
                ResolvedTarget::ConfirmPair {
                    raw,
                    jpeg,
                    expected_raw_revision,
                    expected_jpeg_revision,
                    flag,
                    ..
                } => items.push(MarkItem {
                    entity: MarkEntity::ConfirmPair {
                        pair_id: new_pair_id(),
                        raw,
                        jpeg,
                        expected_raw_revision,
                        expected_jpeg_revision,
                    },
                    flag,
                }),
            }
        }
        let applied = archive
            .apply_marks(&req.scope, &items)
            .map_err(ServiceError::Archive)?;
        drop(gate);
        Ok(serde_json::json!({ "applied": applied }))
    }

    /// 撤回某来源最近一次成功改标；已发生新提交、配对变化、重连或换源时保留新数据并区分结果。
    ///
    /// # Errors
    ///
    /// 无存档或事务失败时返回稳定错误码；冲突与无记录走回执 `outcome`。
    pub fn curation_undo_marks(
        &self,
        scope: &str,
        binding_generation: Option<u64>,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        // 撤回走与改标提交同一裁决边界。
        let gate = lock(&self.curation_commit)?;
        {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if ws.id != scope {
                return Err(ServiceError::Stale("workspace"));
            }
            if let Some(generation) = binding_generation
                && ws.binding_generation != generation
            {
                return Err(ServiceError::Stale("workspace"));
            }
        }
        let outcome = match archive.undo_marks(scope) {
            Ok(true) => serde_json::json!({ "undone": true, "outcome": "undone" }),
            Ok(false) => serde_json::json!({ "undone": false, "outcome": "none" }),
            Err(crate::archive::ArchiveError::Rejected) => {
                serde_json::json!({ "undone": false, "outcome": "conflict" })
            }
            Err(error) => return Err(ServiceError::Archive(error)),
        };
        drop(gate);
        Ok(outcome)
    }

    /// V4-04/3.2：记录已确认配对的续修侧（raw/jpeg）。单独记录续修侧，
    /// 不推进共享标记修订，换侧保留原共享标记及其撤回资格。
    ///
    /// # Errors
    ///
    /// 无存档、来源变化、成员缺失或核验失败时返回稳定错误码。
    pub fn curation_record_edit_source(
        &self,
        workspace_id: &str,
        photo_id: &str,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        let scoped = self
            .workspace_snapshot()
            .ok_or(ServiceError::Fault("workspace.none"))?;
        if scoped.id != workspace_id {
            return Err(ServiceError::Stale("workspace"));
        }
        let binding = self.ensure_binding_for_photo(photo_id)?;
        let gate = lock(&self.curation_commit)?;
        {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if ws.id != workspace_id {
                return Err(ServiceError::Stale("workspace"));
            }
            let entry = ws
                .find(photo_id)
                .ok_or(ServiceError::Stale("curation.photo"))?;
            if let Some(current) = entry
                .verified_binding
                .as_ref()
                .or(entry.expected_binding.as_ref())
                && current != &binding
            {
                return Err(ServiceError::Stale("source.mismatch"));
            }
        }
        let pair = archive
            .load_pair_by_sha(&binding.sha256)
            .map_err(ServiceError::Archive)?
            .filter(|pair| pair.raw == binding || pair.jpeg == binding);
        let Some(pair) = pair else {
            return Ok(serde_json::json!({ "recorded": false }));
        };
        let side = if pair.raw == binding { "raw" } else { "jpeg" };
        let recorded = archive
            .record_pair_edit_source(&pair.pair_id, side)
            .map_err(ServiceError::Archive)?;
        drop(gate);
        Ok(serde_json::json!({
            "recorded": recorded,
            "pairId": pair.pair_id,
            "editSource": side,
        }))
    }

    // ---- 命名组图 ----

    /// V4-09/1.1：按确认的 workspace、绑定代次与有序文件身份重新核对后创建命名组图。
    /// 同一内容身份只取首次出现；换源、成员失效或候选已变时留在确认界面重新确认。
    ///
    /// # Errors
    /// 工作区变化、成员不存在/失效、内容身份重复或组图写失败时返回稳定错误码。
    #[allow(clippy::too_many_lines)]
    pub fn create_photo_set_from_workspace(
        &self,
        workspace_id: &str,
        binding_generation: u64,
        display_name: &str,
        layout: &PhotoSetLayout,
        photo_ids: &[String],
    ) -> Result<serde_json::Value, ServiceError> {
        let workspace = self
            .workspace_snapshot()
            .filter(|group| {
                group.id == workspace_id && group.binding_generation == binding_generation
            })
            .ok_or(ServiceError::Stale("workspace"))?;
        if photo_ids.is_empty() {
            return Err(ServiceError::Fault("photo_set.empty"));
        }
        let max_bytes = self.budget.config().max_source_bytes;
        let still_current = || true;
        let mut members = Vec::with_capacity(photo_ids.len());
        let mut seen_sha = std::collections::BTreeSet::new();
        for photo_id in photo_ids {
            let entry = workspace
                .find(photo_id)
                .ok_or(ServiceError::Stale("photo_set.candidate"))?;
            let expected = entry
                .verified_binding
                .as_ref()
                .or(entry.expected_binding.as_ref());
            if let Some(binding) = expected {
                match crate::verify::verify_source(
                    &entry.path,
                    workspace.root_path.as_deref(),
                    Some(binding),
                    max_bytes,
                    &still_current,
                ) {
                    crate::verify::Verification::Verified(verified) => {
                        if !seen_sha.insert(verified.sha256.to_ascii_lowercase()) {
                            continue;
                        }
                        push_set_member_json(
                            &mut members,
                            photo_id,
                            &verified,
                            &entry.name,
                            entry.rel_path.as_deref(),
                        );
                    }
                    crate::verify::Verification::Missing => {
                        return Err(ServiceError::Fault("photo_set.source_missing"));
                    }
                    crate::verify::Verification::Mismatch
                    | crate::verify::Verification::Unverified(_) => {
                        return Err(ServiceError::Stale("photo_set.source_mismatch"));
                    }
                    crate::verify::Verification::Retryable(error) => return Err(error),
                }
            } else {
                match crate::verify::verify_source(
                    &entry.path,
                    workspace.root_path.as_deref(),
                    None,
                    max_bytes,
                    &still_current,
                ) {
                    crate::verify::Verification::Verified(binding)
                    | crate::verify::Verification::Unverified(binding) => {
                        if !seen_sha.insert(binding.sha256.to_ascii_lowercase()) {
                            continue;
                        }
                        push_set_member_json(
                            &mut members,
                            photo_id,
                            &binding,
                            &entry.name,
                            entry.rel_path.as_deref(),
                        );
                    }
                    crate::verify::Verification::Missing => {
                        return Err(ServiceError::Fault("photo_set.source_missing"));
                    }
                    crate::verify::Verification::Mismatch => {
                        return Err(ServiceError::Stale("photo_set.source_mismatch"));
                    }
                    crate::verify::Verification::Retryable(error) => return Err(error),
                }
            }
        }
        if members.is_empty() {
            return Err(ServiceError::Fault("photo_set.empty"));
        }
        if self.workspace_snapshot().as_ref() != Some(&workspace) {
            return Err(ServiceError::Stale("workspace"));
        }
        let mut normalized = layout.clone();
        if normalized.preview_mode.trim().is_empty()
            || !matches!(
                normalized.preview_mode.as_str(),
                "pages" | "small_square" | "small_original"
            )
        {
            normalized.preview_mode = PREVIEW_MODE_SMALL_SQUARE.to_string();
        }
        self.create_photo_set(display_name, &normalized, &members)
    }

    /// 新建命名组图。成员由调用方给出明确文件绑定与版本引用。
    ///
    /// # Errors
    ///
    /// 名称非法、成员为空、无存档或写冲突时返回稳定错误码。
    pub fn create_photo_set(
        &self,
        display_name: &str,
        layout: &PhotoSetLayout,
        raw_members: &[serde_json::Value],
    ) -> Result<serde_json::Value, ServiceError> {
        let name = display_name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(ServiceError::Fault("photo_set.name"));
        }
        let members = decode_members(raw_members)?;
        if members.is_empty() {
            return Err(ServiceError::Fault("photo_set.empty"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let set_id = new_set_id();
        archive
            .create_photo_set(&set_id, name, layout, &members)
            .map_err(ServiceError::Archive)?;
        Ok(serde_json::json!({ "setId": set_id, "revision": 1 }))
    }

    /// 只读组图列表。
    ///
    /// # Errors
    ///
    /// 无存档或查询失败时返回稳定错误码。
    pub fn list_photo_sets(&self) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let rows = archive.list_photo_sets().map_err(ServiceError::Archive)?;
        let sets: Vec<serde_json::Value> = rows
            .into_iter()
            .map(|r| {
                serde_json::json!({
                    "setId": r.set_id,
                    "displayName": r.display_name,
                    "memberCount": r.member_count,
                    "updatedAt": r.updated_at,
                })
            })
            .collect();
        Ok(serde_json::json!({ "sets": sets }))
    }

    /// 只读组图详情：成员、布局、代次与最近位置，供重开与预览。
    ///
    /// # Errors
    ///
    /// 无存档、组不存在或查询失败时返回稳定错误码。
    pub fn photo_set_detail(&self, set_id: &str) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let record = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        let mut wire = photo_set_wire(&record);
        if let Some(rows) = wire
            .get_mut("members")
            .and_then(serde_json::Value::as_array_mut)
        {
            for (member, row) in record.members.iter().zip(rows.iter_mut()) {
                let verified = member.expected_sha256.is_some();
                let (variant_name, variant_token, variant_revision, variant_missing) = if member
                    .variant_id
                    .is_empty()
                {
                    ("原片".to_string(), String::new(), 0_u64, false)
                } else if let Some(binding) = member.expected_binding() {
                    let variants = archive.list_variants(&binding).unwrap_or_default();
                    match variants
                        .into_iter()
                        .find(|entry| entry.variant_id == member.variant_id)
                    {
                        Some(entry) => (entry.name, entry.revision_token, entry.revision, false),
                        None => (String::new(), String::new(), 0, true),
                    }
                } else {
                    (String::new(), String::new(), 0, true)
                };
                if let Some(object) = row.as_object_mut() {
                    object.insert("verified".into(), serde_json::json!(verified));
                    object.insert("variantName".into(), serde_json::json!(variant_name));
                    object.insert("variantToken".into(), serde_json::json!(variant_token));
                    object.insert(
                        "variantRevision".into(),
                        serde_json::json!(variant_revision),
                    );
                    object.insert("variantMissing".into(), serde_json::json!(variant_missing));
                }
            }
        }
        Ok(wire)
    }

    /// V4-09：条件重写组图。已有成员按稳定 ID 保留档库绑定与相对路径；新增/替换必须
    /// 携带服务准备的候选引用；改选版本核对显式版本引用；重复内容身份拒绝新加入。
    ///
    /// # Errors
    ///
    /// 修订冲突、名称非法、成员为空、候选失效或写失败时返回稳定错误码。
    #[allow(clippy::too_many_lines)]
    pub fn rewrite_photo_set(
        &self,
        set_id: &str,
        expected_revision: u64,
        display_name: &str,
        layout: &PhotoSetLayout,
        last_member_id: Option<&str>,
        raw_members: &[serde_json::Value],
    ) -> Result<serde_json::Value, ServiceError> {
        let name = display_name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(ServiceError::Fault("photo_set.name"));
        }
        let inputs = decode_member_inputs(raw_members)?;
        if inputs.is_empty() {
            return Err(ServiceError::Fault("photo_set.empty"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let existing = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        if existing.revision != expected_revision {
            return Err(ServiceError::Archive(
                crate::archive::ArchiveError::Rejected,
            ));
        }
        let by_id: BTreeMap<&str, &PhotoSetMemberRecord> = existing
            .members
            .iter()
            .map(|member| (member.member_id.as_str(), member))
            .collect();
        let mut seen_ids = std::collections::BTreeSet::new();
        let mut kept_sha = std::collections::BTreeSet::new();
        for member in &existing.members {
            if let Some(sha) = &member.expected_sha256 {
                kept_sha.insert(sha.to_ascii_lowercase());
            }
        }
        let mut members = Vec::with_capacity(inputs.len());
        for input in &inputs {
            if !seen_ids.insert(input.member_id.as_str()) {
                return Err(ServiceError::Fault("photo_set.member_id"));
            }
            let stored = by_id.get(input.member_id.as_str()).copied();
            let stored_sha = stored
                .and_then(|m| m.expected_sha256.as_deref())
                .map(str::to_ascii_lowercase);
            // 该成员原来占用的内容身份不算新增重复。
            if let Some(sha) = &stored_sha {
                kept_sha.remove(sha);
            }
            let Some(member) = self.build_rewritten_member(input, stored)? else {
                if let Some(sha) = &stored_sha {
                    kept_sha.insert(sha.clone());
                }
                return Err(ServiceError::Fault("photo_set.candidate"));
            };
            if let Some(sha) = &member.expected_sha256 {
                let key = sha.to_ascii_lowercase();
                let unchanged_existing = stored.is_some()
                    && input.candidate_ref.is_none()
                    && stored_sha.as_deref() == Some(key.as_str());
                let inserted = kept_sha.insert(key);
                if !unchanged_existing && !inserted {
                    return Err(ServiceError::Fault("photo_set.duplicate"));
                }
            }
            members.push(member);
        }
        if members.is_empty() {
            return Err(ServiceError::Fault("photo_set.empty"));
        }
        let next = archive
            .rewrite_photo_set(
                set_id,
                expected_revision,
                name,
                layout,
                last_member_id,
                &members,
            )
            .map_err(ServiceError::Archive)?;
        Ok(serde_json::json!({ "setId": set_id, "revision": next }))
    }

    /// 构造一条重写后的成员；已有成员保留档库字段，新增/替换解析已验候选引用。
    fn build_rewritten_member(
        &self,
        input: &MemberInput,
        stored: Option<&PhotoSetMemberRecord>,
    ) -> Result<Option<NewPhotoSetMember>, ServiceError> {
        let mut preview_center = match input.preview_center {
            CenterPatch::Explicit(center) => center,
            CenterPatch::Missing => stored.and_then(|m| m.preview_center),
        };
        let (path, expected_sha256, display_name, rel_path, variant_id) = if let Some(member) =
            stored
        {
            if let Some(ref_id) = input.candidate_ref.as_deref() {
                let prepared = self.resolve_photo_set_candidate_ref(ref_id)?;
                let variant = requested_variant_id(input)
                    .map(|id| {
                        self.verify_member_variant(
                            &prepared.binding,
                            id,
                            input.variant_token.as_deref(),
                        )
                        .map(|()| id.to_string())
                    })
                    .transpose()?
                    .unwrap_or_default();
                preview_center = None;
                (
                    prepared.binding.canonical_path.clone(),
                    Some(prepared.binding.sha256.clone()),
                    prepared.display_name.clone(),
                    prepared.rel_path.clone(),
                    variant,
                )
            } else {
                let variant = input
                    .variant_id
                    .clone()
                    .unwrap_or_else(|| member.variant_id.clone());
                let changed = variant != member.variant_id;
                if changed && !variant.is_empty() {
                    let binding = member
                        .expected_binding()
                        .ok_or(ServiceError::Stale("photo_set.member_unverified"))?;
                    self.verify_member_variant(&binding, &variant, input.variant_token.as_deref())?;
                }
                if changed {
                    preview_center = None;
                }
                (
                    member.path.clone(),
                    member.expected_sha256.clone(),
                    member.display_name.clone(),
                    member.rel_path.clone(),
                    variant,
                )
            }
        } else {
            let Some(ref_id) = input.candidate_ref.as_deref() else {
                return Ok(None);
            };
            let prepared = self.resolve_photo_set_candidate_ref(ref_id)?;
            let variant = requested_variant_id(input)
                .map(|id| {
                    self.verify_member_variant(
                        &prepared.binding,
                        id,
                        input.variant_token.as_deref(),
                    )
                    .map(|()| id.to_string())
                })
                .transpose()?
                .unwrap_or_default();
            (
                prepared.binding.canonical_path.clone(),
                Some(prepared.binding.sha256.clone()),
                prepared.display_name.clone(),
                prepared.rel_path.clone(),
                variant,
            )
        };
        // 取景坐标成对且有限；范围在写入层再核对。
        if let Some((cx, cy)) = preview_center
            && (!cx.is_finite()
                || !cy.is_finite()
                || !(0.0..=1.0).contains(&cx)
                || !(0.0..=1.0).contains(&cy))
        {
            return Err(ServiceError::Fault("photo_set.preview_center"));
        }
        Ok(Some(NewPhotoSetMember {
            member_id: input.member_id.clone(),
            path,
            expected_sha256,
            display_name,
            variant_id,
            rel_path,
            preview_center,
        }))
    }

    /// 保存前核对显式选用的版本仍存在，且与所见修订 token 一致。
    fn verify_member_variant(
        &self,
        binding: &SourceBinding,
        variant_id: &str,
        expected_token: Option<&str>,
    ) -> Result<(), ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let token = archive
            .variant_revision_token(binding, Some(variant_id))
            .map_err(ServiceError::Archive)?;
        let Some(token) = token else {
            return Err(ServiceError::Stale("photo_set.variant_missing"));
        };
        if let Some(expected) = expected_token.filter(|t| !t.is_empty())
            && expected != token
        {
            return Err(ServiceError::Stale("photo_set.variant_updated"));
        }
        Ok(())
    }

    /// V4-09：轻量记录组图最近位置（翻页页首/选中成员/移除邻项）；不推进组修订。
    ///
    /// # Errors
    ///
    /// 组修订过期或成员不在组内时拒绝并保留原位置。
    pub fn photo_set_update_position(
        &self,
        set_id: &str,
        expected_revision: u64,
        last_member_id: Option<&str>,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let revision = archive
            .update_photo_set_position(set_id, expected_revision, last_member_id)
            .map_err(ServiceError::Archive)?;
        Ok(serde_json::json!({ "setId": set_id, "revision": revision }))
    }

    /// 删除组图，条件写。
    ///
    /// # Errors
    ///
    /// 修订冲突或写失败时返回稳定错误码。
    pub fn delete_photo_set(
        &self,
        set_id: &str,
        expected_revision: u64,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        archive
            .delete_photo_set(set_id, expected_revision)
            .map_err(ServiceError::Archive)?;
        Ok(serde_json::json!({ "setId": set_id }))
    }

    /// 新成员 ID 生成器，供前端构造成员后回传。
    #[must_use]
    pub fn new_photo_set_member_id(&self) -> String {
        new_member_id()
    }

    /// 从组图成员准备精修：核对成员绑定仍指向同一份原片，返回确切文件与版本引用。
    /// 任何验源失败都 fail-closed，返回错误而不改当前会话；前端据此决定进入或保留原位置。
    /// 版本引用为空表示原片起点；已有其他修法时由前端走明确的另建版本入口。
    ///
    /// # Errors
    ///
    /// 组不存在、成员缺失、验源失败或版本不可用时返回稳定错误码。
    pub fn photo_set_member_edit(
        &self,
        set_id: &str,
        member_id: &str,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
        let record = archive
            .load_photo_set(set_id)
            .map_err(ServiceError::Archive)?
            .ok_or(ServiceError::Fault("photo_set.missing"))?;
        let member = record
            .members
            .iter()
            .find(|m| m.member_id == member_id)
            .ok_or(ServiceError::Fault("photo_set.member_missing"))?;
        let expected = member
            .expected_binding()
            .ok_or(ServiceError::Fault("photo_set.member_unverified"))?;
        let verified = match crate::verify::verify_source(
            &member.path,
            None,
            Some(&expected),
            self.budget.config().max_source_bytes,
            &|| true,
        ) {
            crate::verify::Verification::Verified(binding) => binding,
            crate::verify::Verification::Missing => {
                return Err(ServiceError::Fault("photo_set.source_missing"));
            }
            crate::verify::Verification::Mismatch | crate::verify::Verification::Unverified(_) => {
                return Err(ServiceError::Stale("photo_set.source_mismatch"));
            }
            crate::verify::Verification::Retryable(e) => return Err(e),
        };
        let variants = archive
            .list_variants(&verified)
            .map_err(ServiceError::Archive)?;
        let selected = variants
            .iter()
            .find(|entry| entry.variant_id == member.variant_id);
        if !member.variant_id.is_empty() && selected.is_none() {
            return Err(ServiceError::Stale("photo_set.variant_missing"));
        }
        Ok(serde_json::json!({
            "setId": set_id,
            "memberId": member_id,
            "path": verified.canonical_path.to_string_lossy(),
            "variantId": member.variant_id,
            "verified": true,
            "sha256": verified.sha256,
            "variantName": selected.map_or("原片", |entry| entry.name.as_str()),
            "variantToken": selected.map_or("", |entry| entry.revision_token.as_str()),
            "hasVariants": !variants.is_empty(),
            "needsOriginalChoice": member.variant_id.is_empty() && !variants.is_empty(),
        }))
    }
}

fn push_set_member_json(
    out: &mut Vec<serde_json::Value>,
    member_id: &str,
    binding: &SourceBinding,
    display_name: &str,
    rel_path: Option<&std::path::Path>,
) {
    out.push(serde_json::json!({
        "memberId": member_id,
        "path": binding.canonical_path.to_string_lossy(),
        "displayName": display_name,
        "sha256": binding.sha256,
        "relPath": rel_path.map(|p| p.to_string_lossy().to_string()),
    }));
}

/// 重写请求是否显式携带取景中心。
enum CenterPatch {
    /// 请求未携带（保留已保存值）。
    Missing,
    /// 显式给出；`None` 表示回到居中。
    Explicit(Option<(f64, f64)>),
}

/// 一条组图重写输入。
struct MemberInput {
    member_id: String,
    candidate_ref: Option<String>,
    variant_id: Option<String>,
    variant_token: Option<String>,
    preview_center: CenterPatch,
}

fn requested_variant_id(input: &MemberInput) -> Option<&str> {
    input.variant_id.as_deref().filter(|id| !id.is_empty())
}

fn decode_member_inputs(raw: &[serde_json::Value]) -> Result<Vec<MemberInput>, ServiceError> {
    let mut out = Vec::with_capacity(raw.len());
    for value in raw {
        let member_id = value
            .get("memberId")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or(ServiceError::Fault("photo_set.member_id"))?;
        let candidate_ref = value
            .get("candidateRef")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let variant_id = value
            .get("variantId")
            .and_then(serde_json::Value::as_str)
            .map(str::to_string);
        let variant_token = value
            .get("variantToken")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let preview_center = match value.get("previewCenter") {
            None => CenterPatch::Missing,
            Some(serde_json::Value::Null) => CenterPatch::Explicit(None),
            Some(serde_json::Value::Array(items)) if items.len() == 2 => {
                let cx = items[0]
                    .as_f64()
                    .ok_or(ServiceError::Fault("photo_set.preview_center"))?;
                let cy = items[1]
                    .as_f64()
                    .ok_or(ServiceError::Fault("photo_set.preview_center"))?;
                CenterPatch::Explicit(Some((cx, cy)))
            }
            Some(_) => return Err(ServiceError::Fault("photo_set.preview_center")),
        };
        out.push(MemberInput {
            member_id: member_id.to_string(),
            candidate_ref,
            variant_id,
            variant_token,
            preview_center,
        });
    }
    Ok(out)
}

fn decode_members(raw: &[serde_json::Value]) -> Result<Vec<NewPhotoSetMember>, ServiceError> {
    let mut out = Vec::with_capacity(raw.len());
    for value in raw {
        let member_id = value
            .get("memberId")
            .and_then(serde_json::Value::as_str)
            .ok_or(ServiceError::Fault("photo_set.member_id"))?;
        let path = value
            .get("path")
            .and_then(serde_json::Value::as_str)
            .ok_or(ServiceError::Fault("photo_set.path"))?;
        let sha = value
            .get("sha256")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty());
        let display_name = value
            .get("displayName")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let variant_id = value
            .get("variantId")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let rel_path = value
            .get("relPath")
            .and_then(serde_json::Value::as_str)
            .map(PathBuf::from);
        let preview_center = match value.get("previewCenter") {
            Some(serde_json::Value::Array(items)) if items.len() == 2 => {
                match (items[0].as_f64(), items[1].as_f64()) {
                    (Some(cx), Some(cy)) => Some((cx, cy)),
                    _ => None,
                }
            }
            _ => None,
        };
        out.push(NewPhotoSetMember {
            member_id: member_id.to_string(),
            path: PathBuf::from(path),
            expected_sha256: sha.map(str::to_string),
            display_name: display_name.to_string(),
            variant_id: variant_id.to_string(),
            rel_path,
            preview_center,
        });
    }
    Ok(out)
}

fn photo_set_wire(record: &PhotoSetRecord) -> serde_json::Value {
    let members: Vec<serde_json::Value> = record
        .members
        .iter()
        .map(|m: &PhotoSetMemberRecord| {
            serde_json::json!({
                "memberId": m.member_id,
                "ordinal": m.ordinal,
                "path": m.path.to_string_lossy(),
                "sha256": m.expected_sha256,
                "displayName": m.display_name,
                "variantId": m.variant_id,
                "previewCenter": m.preview_center.map(|(cx, cy)| [cx, cy]),
            })
        })
        .collect();
    serde_json::json!({
        "setId": record.set_id,
        "displayName": record.display_name,
        "revision": record.revision,
        "perPage": record.layout.per_page,
        "aspectMode": record.layout.aspect_mode,
        "targetRatio": record.layout.target_ratio,
        "previewMode": record.layout.preview_mode,
        "lastMemberId": record.last_member_id,
        "members": members,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flag_from_code(code: u8) -> Option<SharedFlag> {
        match code {
            0 => Some(SharedFlag::None),
            1 => Some(SharedFlag::Picked),
            2 => Some(SharedFlag::Selected),
            3 => Some(SharedFlag::Rejected),
            _ => None,
        }
    }

    #[test]
    fn flag_codes_map_to_all_four_states() {
        assert_eq!(flag_from_code(0), Some(SharedFlag::None));
        assert_eq!(flag_from_code(1), Some(SharedFlag::Picked));
        assert_eq!(flag_from_code(2), Some(SharedFlag::Selected));
        assert_eq!(flag_from_code(3), Some(SharedFlag::Rejected));
        assert_eq!(flag_from_code(9), None);
    }

    fn member_value(id: &str, path: &str, sha: &str) -> serde_json::Value {
        serde_json::json!({
            "memberId": id,
            "path": path,
            "sha256": sha,
            "displayName": "x",
            "variantId": "",
        })
    }

    #[test]
    fn decode_members_reads_binding_and_variant() {
        let raw = [
            member_value("m1", "/tmp/a.NEF", "sha1"),
            serde_json::json!({
                "memberId": "m2", "path": "/tmp/b.NEF", "sha256": "",
                "displayName": "b", "variantId": "v-look", "relPath": "sub/b.NEF"
            }),
        ];
        let members = decode_members(&raw).unwrap();
        assert_eq!(members[0].expected_sha256.as_deref(), Some("sha1"));
        assert_eq!(members[0].variant_id, "");
        assert_eq!(members[1].variant_id, "v-look");
        assert_eq!(members[1].expected_sha256, None);
        assert_eq!(
            members[1].rel_path.as_deref(),
            Some(std::path::Path::new("sub/b.NEF"))
        );
    }

    #[test]
    fn decode_members_rejects_missing_identity() {
        assert!(decode_members(&[serde_json::json!({"path": "/tmp/a"})]).is_err());
    }

    #[test]
    fn ids_are_distinct_per_kind() {
        assert_ne!(new_pair_id(), new_pair_id());
        assert_ne!(new_set_id(), new_set_id());
        assert_ne!(new_member_id(), new_member_id());
    }
}
