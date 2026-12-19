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
    MarkEntity, MarkItem, NewPhotoSetMember, PhotoSetLayout, PhotoSetMemberRecord, SharedFlag,
    SourceBinding,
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
    /// 首次对建议配对改标：按两侧 photo_id 解析绑定并同事务确认关系。
    ConfirmPair {
        raw_id: String,
        jpeg_id: String,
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
                .ok_or(ServiceError::Fault("curation.photo"))?;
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
                if &pair.raw == binding {
                    pairs.push(serde_json::json!({
                        "pairId": pair.pair_id,
                        "rawId": photo_id,
                        "jpegId": ids_by_binding.get(&(pair.jpeg.canonical_path.as_path(), pair.jpeg.sha256.as_str())),
                        "sharedFlag": code,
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
    /// 复核后来源内容被替换时拒绝改标。
    pub fn curation_apply_marks_seen(
        &self,
        req: &MarkRequest,
        seen: Option<(&str, &str)>,
    ) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        if let Some((id, sha)) = seen {
            let workspace = self
                .workspace_snapshot()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if workspace.id != req.scope {
                return Err(ServiceError::Stale("workspace"));
            }
            let entry = workspace
                .find(id)
                .ok_or(ServiceError::Stale("curation.photo"))?;
            let expected = SourceBinding::new(entry.path.clone(), sha);
            if !matches!(
                crate::verify::verify_source(
                    &entry.path,
                    workspace.root_path.as_deref(),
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
                .filter(|w| {
                    w.id == workspace.id && w.binding_generation == workspace.binding_generation
                })
                .ok_or(ServiceError::Stale("workspace"))?;
            current.record_verified_binding(id, expected);
        }
        let mut items = Vec::with_capacity(req.items.len());
        for item in &req.items {
            match item {
                MarkRequestItem::File {
                    photo_id,
                    expected_revision,
                    flag,
                } => {
                    // V3-13/R2：纯浏览成员现场补验绑定，未在比较格看过原片的也能改标。
                    let binding = self.ensure_binding_for_photo(photo_id)?;
                    items.push(MarkItem {
                        entity: MarkEntity::File {
                            binding,
                            expected_revision: *expected_revision,
                        },
                        flag: *flag,
                    });
                }
                MarkRequestItem::Pair {
                    pair_id,
                    expected_revision,
                    flag,
                } => items.push(MarkItem {
                    entity: MarkEntity::Pair {
                        pair_id: pair_id.clone(),
                        expected_revision: *expected_revision,
                    },
                    flag: *flag,
                }),
                MarkRequestItem::ConfirmPair {
                    raw_id,
                    jpeg_id,
                    flag,
                } => {
                    let raw = self.ensure_binding_for_photo(raw_id)?;
                    let jpeg = self.ensure_binding_for_photo(jpeg_id)?;
                    items.push(MarkItem {
                        entity: MarkEntity::ConfirmPair {
                            pair_id: new_pair_id(),
                            raw,
                            jpeg,
                        },
                        flag: *flag,
                    });
                }
            }
        }
        archive
            .apply_marks(&req.scope, &items)
            .map_err(ServiceError::Archive)?;
        Ok(serde_json::json!({ "applied": items.len() }))
    }

    /// 撤回某来源最近一次成功改标；已发生新提交或配对变化时保留新数据并返回冲突。
    ///
    /// # Errors
    ///
    /// 无存档或事务冲突时返回稳定错误码。
    pub fn curation_undo_marks(&self, scope: &str) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        let undone = archive.undo_marks(scope).map_err(ServiceError::Archive)?;
        Ok(serde_json::json!({ "undone": undone }))
    }

    // ---- 命名组图 ----

    /// Create a named set from browser photo IDs using verified source bindings.
    ///
    /// # Errors
    /// The workspace changed, a selected photo cannot be verified, or the set could not be saved.
    pub fn create_photo_set_from_workspace(
        &self,
        workspace_id: &str,
        display_name: &str,
        layout: &PhotoSetLayout,
        photo_ids: &[String],
    ) -> Result<serde_json::Value, ServiceError> {
        let workspace = self
            .workspace_snapshot()
            .filter(|group| group.id == workspace_id)
            .ok_or(ServiceError::Stale("workspace"))?;
        let candidates = self.sync_precheck(&crate::SyncPrecheckRequest {
            workspace_id: workspace_id.to_owned(),
            target_ids: photo_ids.to_vec(),
        })?;
        let mut members = Vec::with_capacity(photo_ids.len());
        for row in candidates.rows {
            let entry = workspace
                .find(&row.photo_id)
                .ok_or(ServiceError::Stale("workspace"))?;
            let path = entry
                .path
                .to_str()
                .ok_or(ServiceError::Fault("photo_set.path"))?;
            let sha = row
                .binding_sha256
                .filter(|_| row.status != "unavailable")
                .ok_or(ServiceError::Stale("photo_set.source"))?;
            members.push(serde_json::json!({
                "memberId": row.photo_id, "path": path, "displayName": row.name, "sha256": sha,
            }));
        }
        if self.workspace_snapshot().as_ref() != Some(&workspace) {
            return Err(ServiceError::Stale("workspace"));
        }
        self.create_photo_set(display_name, layout, &members)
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
        Ok(photo_set_wire(&record))
    }

    /// 条件重写组图：成员整体替换、换序、改布局或版本引用。
    ///
    /// # Errors
    ///
    /// 修订冲突、名称非法、成员为空或写失败时返回稳定错误码。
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
        let members = decode_members(raw_members)?;
        if members.is_empty() {
            return Err(ServiceError::Fault("photo_set.empty"));
        }
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("photo_set.archive"))?;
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
        let expected = member.expected_binding();
        // 有预期绑定时按内容核对；未核验占位（无摘要）返回受限标记，前端据此提示。
        let verified = if let Some(expected) = &expected {
            match crate::verify::verify_source(
                &member.path,
                None,
                Some(expected),
                self.budget.config().max_source_bytes,
                &|| true,
            ) {
                crate::verify::Verification::Verified(b)
                | crate::verify::Verification::Unverified(b) => Some(b),
                crate::verify::Verification::Missing => {
                    return Err(ServiceError::Fault("photo_set.source_missing"));
                }
                crate::verify::Verification::Mismatch => {
                    return Err(ServiceError::Stale("photo_set.source_mismatch"));
                }
                crate::verify::Verification::Retryable(e) => return Err(e),
            }
        } else {
            None
        };
        Ok(serde_json::json!({
            "setId": set_id,
            "memberId": member_id,
            "path": member.path.to_string_lossy(),
            "variantId": member.variant_id,
            "verified": verified.is_some(),
            "sha256": verified.as_ref().map(|b| b.sha256.clone()).unwrap_or_default(),
        }))
    }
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
        out.push(NewPhotoSetMember {
            member_id: member_id.to_string(),
            path: PathBuf::from(path),
            expected_sha256: sha.map(str::to_string),
            display_name: display_name.to_string(),
            variant_id: variant_id.to_string(),
            rel_path,
        });
    }
    Ok(out)
}

fn photo_set_wire(record: &crate::archive::PhotoSetRecord) -> serde_json::Value {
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
