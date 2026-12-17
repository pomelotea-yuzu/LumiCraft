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

/// 一条批量打标输入。成员用清单里的 photoId；配对用 pairId + 两侧 photoId（确认时用绑定）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkRequest {
    /// undo 分组：通常为来源 id（工作区 id 或组图 id）。
    pub scope: String,
    pub items: Vec<MarkRequestItem>,
}

/// 打标输入项：已持久配对按 pair_id；独立文件按 photo_id + 绑定；确认配对带两侧绑定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MarkRequestItem {
    File {
        binding: SourceBinding,
        expected_revision: u64,
        flag: SharedFlag,
    },
    Pair {
        pair_id: String,
        expected_revision: u64,
        flag: SharedFlag,
    },
    ConfirmPair {
        raw: SourceBinding,
        jpeg: SourceBinding,
        flag: SharedFlag,
    },
}

impl EditorService {
    /// 读取当前工作区每条成员的标记与修订，按摘要索引。只为可见清单服务，不读原片像素。
    ///
    /// # Errors
    ///
    /// 无工作区或存档查询失败时返回稳定错误码。
    pub fn curation_marks(&self, workspace_id: &str) -> Result<serde_json::Value, ServiceError> {
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        let bindings: Vec<SourceBinding> = {
            let state = lock(&self.state)?;
            let ws = state
                .workspace
                .as_ref()
                .ok_or(ServiceError::Fault("workspace.none"))?;
            if ws.id != workspace_id {
                return Err(ServiceError::Stale("workspace"));
            }
            ws.entries
                .iter()
                .filter_map(|e| {
                    e.verified_binding
                        .clone()
                        .or_else(|| e.expected_binding.clone())
                })
                .collect()
        };
        let marks = archive
            .load_marks(&bindings)
            .map_err(ServiceError::Archive)?;
        // 配对共享标记：按任一侧摘要查已确认配对，覆盖独立标记投影。
        let mut out = BTreeMap::new();
        for binding in &bindings {
            let pair = archive
                .load_pair_by_sha(&binding.sha256)
                .map_err(ServiceError::Archive)?;
            if let Some(pair) = pair {
                out.insert(binding.sha256.clone(), pair.shared_flag);
            } else if let Some(flag) = marks.get(&binding.sha256) {
                out.insert(binding.sha256.clone(), *flag);
            }
        }
        let flags: BTreeMap<&str, u8> = out
            .iter()
            .map(|(sha, flag)| {
                (
                    sha.as_str(),
                    match flag {
                        SharedFlag::None => 0,
                        SharedFlag::Picked => 1,
                        SharedFlag::Selected => 2,
                        SharedFlag::Rejected => 3,
                    },
                )
            })
            .collect();
        Ok(serde_json::json!({ "flags": flags }))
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
        let archive = self
            .archive_handle()
            .ok_or(ServiceError::Fault("curation.archive"))?;
        let mut items = Vec::with_capacity(req.items.len());
        for item in &req.items {
            match item {
                MarkRequestItem::File {
                    binding,
                    expected_revision,
                    flag,
                } => items.push(MarkItem {
                    entity: MarkEntity::File {
                        binding: binding.clone(),
                        expected_revision: *expected_revision,
                    },
                    flag: *flag,
                }),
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
                MarkRequestItem::ConfirmPair { raw, jpeg, flag } => items.push(MarkItem {
                    entity: MarkEntity::ConfirmPair {
                        pair_id: new_pair_id(),
                        raw: raw.clone(),
                        jpeg: jpeg.clone(),
                    },
                    flag: *flag,
                }),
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
