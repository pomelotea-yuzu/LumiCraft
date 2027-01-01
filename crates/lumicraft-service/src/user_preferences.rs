//! V4-21/任务12 · 本机持久偏好快照：读取迁入、白名单提交、按组恢复默认值。
//!
//! 首次读取从现有本机设置键迁入（只收白名单字段），之后设置写入与实际消费者
//! 共用数据根 `user-prefs.json` 这一份持久快照。机器路径、缓存位置、原片/导出目录
//! 授权、外部服务开关与凭据一律不在白名单内。独立恢复候选按目标档库身份与偏好
//! 摘要关联，取消或回退即失效。

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::EditorService;
use crate::error::ServiceError;

/// 持久偏好快照文件名（应用数据根下，不进完整备份）。
pub const PREFS_FILE: &str = "user-prefs.json";
/// 偏好快照格式版本。
pub const PREFS_FORMAT: u32 = 1;
/// 独立恢复候选文件名。
pub const CANDIDATES_FILE: &str = "prefs-candidates.json";

/// 可迁移键 → 所属组（唯一白名单；顺序稳定）。
pub const PORTABLE_KEYS: &[(&str, &str)] = &[
    ("lumicraft.theme", "appearance"),
    ("lumicraft.toolPrefs.v1", "tools"),
    ("lumicraft.manualMask.brushPresets.v1", "tools"),
    ("lumicraft.culling.markKeys.v1", "culling"),
    ("lumicraft.culling.autoAdvance", "culling"),
    ("lumicraft.culling.thumbSize", "culling"),
    ("lumicraft.workspace.v1", "workspace"),
    ("lumicraft.export.defaults.v1", "export"),
];

/// 可恢复默认值的小组。
pub const PREF_GROUPS: &[&str] = &["appearance", "tools", "culling", "workspace", "export"];

/// 持久偏好快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserPreferencesSnapshot {
    pub format: u32,
    /// 白名单键 → 偏好值；显式空集合是存在的空字符串/空集合值，区别于键缺席。
    pub values: BTreeMap<String, String>,
}

impl Default for UserPreferencesSnapshot {
    fn default() -> Self {
        Self {
            format: PREFS_FORMAT,
            values: BTreeMap::new(),
        }
    }
}

/// 独立偏好恢复候选（与档库身份和偏好摘要绑定）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreferenceCandidate {
    pub archive_id: String,
    pub prefs_digest: String,
    pub values: BTreeMap<String, String>,
    pub state: String,
}

/// 偏好视图（设置页与核对共用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserPreferencesView {
    pub snapshot: UserPreferencesSnapshot,
    pub groups: Vec<String>,
    /// 冲突快捷键说明（冲突项已在提交中剔除，保留先到者）。
    pub conflicts: Vec<String>,
    pub candidates: Vec<PreferenceCandidate>,
}

/// 键所属组；不在白名单返回 `None`。
#[must_use]
pub fn group_of_key(key: &str) -> Option<&'static str> {
    PORTABLE_KEYS
        .iter()
        .find(|(candidate, _)| *candidate == key)
        .map(|(_, group)| *group)
}

/// 读持久快照；缺失或损坏回落空快照（由调用方从现有本机键迁入）。
#[must_use]
pub fn load_snapshot(data_root: &Path) -> UserPreferencesSnapshot {
    let Ok(text) = std::fs::read_to_string(data_root.join(PREFS_FILE)) else {
        return UserPreferencesSnapshot::default();
    };
    let Ok(snapshot) = serde_json::from_str::<UserPreferencesSnapshot>(&text) else {
        return UserPreferencesSnapshot::default();
    };
    if snapshot.format != PREFS_FORMAT {
        return UserPreferencesSnapshot::default();
    }
    UserPreferencesSnapshot {
        format: PREFS_FORMAT,
        values: snapshot
            .values
            .into_iter()
            .filter(|(key, _)| group_of_key(key).is_some())
            .collect(),
    }
}

/// 原子写持久快照（临时文件同卷替换）。
///
/// # Errors
///
/// 数据根不可写或序列化失败时返回错误；调用方保持内存与消费者原值不变。
pub fn save_snapshot(
    data_root: &Path,
    snapshot: &UserPreferencesSnapshot,
) -> Result<(), ServiceError> {
    let text =
        serde_json::to_vec_pretty(snapshot).map_err(|_| ServiceError::Fault("prefs.serialize"))?;
    let path = data_root.join(PREFS_FILE);
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &text).map_err(|_| ServiceError::Fault("prefs.write"))?;
    std::fs::rename(&tmp, &path).map_err(|_| ServiceError::Fault("prefs.write"))?;
    Ok(())
}

/// 校验并归一白名单值：拒绝非白名单键，剔除冲突快捷键并给出说明。
#[must_use]
pub fn normalize_values(
    values: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut clean: BTreeMap<String, String> = values
        .iter()
        .filter(|(key, _)| group_of_key(key).is_some())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let mut conflicts = Vec::new();
    if let Some(raw) = clean.get("lumicraft.toolPrefs.v1")
        && let Ok(mut prefs) = serde_json::from_str::<serde_json::Value>(raw)
        && let Some(map) = prefs
            .get_mut("shortcuts")
            .and_then(serde_json::Value::as_object_mut)
    {
        let mut used: BTreeMap<String, String> = BTreeMap::new();
        let mut drop_keys = Vec::new();
        for (op, value) in map.iter() {
            let Some(key) = value.as_str() else {
                continue;
            };
            let key = key.trim();
            if key.is_empty() {
                continue;
            }
            if let Some(owner) = used.get(key) {
                drop_keys.push(op.clone());
                conflicts.push(format!("快捷键 {key} 与 {owner} 冲突，已忽略 {op}"));
            } else {
                used.insert(key.to_string(), op.clone());
            }
        }
        for op in drop_keys {
            map.remove(&op);
        }
        if let Ok(text) = serde_json::to_string(&prefs) {
            clean.insert("lumicraft.toolPrefs.v1".to_string(), text);
        }
    }
    (clean, conflicts)
}

fn load_candidates(data_root: &Path) -> Vec<PreferenceCandidate> {
    let Ok(text) = std::fs::read_to_string(data_root.join(CANDIDATES_FILE)) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<PreferenceCandidate>>(&text).unwrap_or_default()
}

fn save_candidates(
    data_root: &Path,
    candidates: &[PreferenceCandidate],
) -> Result<(), ServiceError> {
    let text = serde_json::to_vec_pretty(candidates)
        .map_err(|_| ServiceError::Fault("prefs.candidate_serialize"))?;
    let path = data_root.join(CANDIDATES_FILE);
    let tmp = path.with_extension("part");
    std::fs::write(&tmp, &text).map_err(|_| ServiceError::Fault("prefs.candidate_write"))?;
    std::fs::rename(&tmp, &path).map_err(|_| ServiceError::Fault("prefs.candidate_write"))?;
    Ok(())
}

impl EditorService {
    /// 当前持久偏好视图（含冲突说明与待应用候选）。
    #[must_use]
    pub fn user_prefs_view(&self) -> UserPreferencesView {
        let snapshot = self
            .storage_data_root()
            .map(|root| load_snapshot(&root))
            .unwrap_or_default();
        let candidates = self
            .storage_data_root()
            .map(|root| {
                load_candidates(&root)
                    .into_iter()
                    .filter(|candidate| candidate.state != "cancelled")
                    .collect()
            })
            .unwrap_or_default();
        UserPreferencesView {
            snapshot,
            groups: PREF_GROUPS.iter().map(|s| (*s).to_string()).collect(),
            conflicts: Vec::new(),
            candidates,
        }
    }

    /// 按组投影便携偏好键值，供完整备份携带（不含机器路径与服务开关）。
    #[must_use]
    pub fn portable_preferences_for_groups(&self, groups: &[String]) -> BTreeMap<String, String> {
        let snapshot = self.user_prefs_view().snapshot;
        snapshot
            .values
            .into_iter()
            .filter(|(key, _)| {
                group_of_key(key)
                    .is_some_and(|group| groups.iter().any(|selected| selected == group))
            })
            .collect()
    }

    /// 提交一份完整偏好快照（写入成功才刷新返回视图，失败保留原值可重试）。
    ///
    /// # Errors
    ///
    /// 未接入档库、白名单外键或持久化写失败。
    pub fn user_prefs_commit(
        &self,
        values: &BTreeMap<String, String>,
    ) -> Result<UserPreferencesView, ServiceError> {
        let root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        if values.keys().any(|key| group_of_key(key).is_none()) {
            return Err(ServiceError::Fault("prefs.key_not_portable"));
        }
        let (clean, conflicts) = normalize_values(values);
        let snapshot = UserPreferencesSnapshot {
            format: PREFS_FORMAT,
            values: clean,
        };
        save_snapshot(&root, &snapshot)?;
        let mut view = self.user_prefs_view();
        view.snapshot = snapshot;
        view.conflicts = conflicts;
        Ok(view)
    }

    /// 按组恢复默认值：移除所选组内的全部白名单键，其他组与作品/队列不动。
    ///
    /// # Errors
    ///
    /// 未接入档库、未知组或持久化写失败。
    pub fn user_prefs_reset_groups(
        &self,
        groups: &[String],
    ) -> Result<UserPreferencesView, ServiceError> {
        let root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        for group in groups {
            if !PREF_GROUPS.contains(&group.as_str()) {
                return Err(ServiceError::Fault("prefs.group_unknown"));
            }
        }
        let mut snapshot = load_snapshot(&root);
        snapshot.values.retain(|key, _| {
            group_of_key(key).is_none_or(|group| !groups.iter().any(|g| g == group))
        });
        save_snapshot(&root, &snapshot)?;
        let mut view = self.user_prefs_view();
        view.snapshot = snapshot;
        Ok(view)
    }

    /// 登记独立恢复候选（切库前复制到本机恢复操作目录；重开后仅接通目标库可见）。
    ///
    /// # Errors
    ///
    /// 未接入档库、身份为空或持久化写失败。
    pub fn user_prefs_stage_candidate(
        &self,
        archive_id: &str,
        prefs_digest: &str,
        values: &BTreeMap<String, String>,
    ) -> Result<UserPreferencesView, ServiceError> {
        let root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        if archive_id.trim().is_empty() {
            return Err(ServiceError::Fault("prefs.archive_id"));
        }
        if load_candidates(&root).iter().any(|c| {
            c.archive_id == archive_id && c.prefs_digest == prefs_digest && c.state == "cancelled"
        }) {
            return Err(ServiceError::Fault("prefs.candidate_cancelled"));
        }
        let (clean, _) = normalize_values(values);
        let mut candidates = load_candidates(&root);
        candidates.retain(|candidate| candidate.archive_id != archive_id);
        candidates.push(PreferenceCandidate {
            archive_id: archive_id.to_string(),
            prefs_digest: prefs_digest.to_string(),
            values: clean,
            state: "pending".to_string(),
        });
        save_candidates(&root, &candidates)?;
        Ok(self.user_prefs_view())
    }

    /// 应用一个候选的选定组（一次替换快照；成功才刷新消费者）。
    ///
    /// # Errors
    ///
    /// 候选不存在/已回退、摘要不符或持久化写失败。
    pub fn user_prefs_apply_candidate(
        &self,
        archive_id: &str,
        prefs_digest: &str,
        groups: &[String],
    ) -> Result<UserPreferencesView, ServiceError> {
        let root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut candidates = load_candidates(&root);
        let Some(position) = candidates.iter().position(|candidate| {
            candidate.archive_id == archive_id && candidate.state == "pending"
        }) else {
            return Err(ServiceError::Fault("prefs.candidate_missing"));
        };
        if candidates[position].prefs_digest != prefs_digest {
            return Err(ServiceError::Fault("prefs.digest_mismatch"));
        }
        let values = candidates[position].values.clone();
        let mut snapshot = load_snapshot(&root);
        for (key, value) in values {
            let Some(group) = group_of_key(&key) else {
                continue;
            };
            if groups.iter().any(|selected| selected == group) {
                snapshot.values.insert(key, value);
            }
        }
        save_snapshot(&root, &snapshot)?;
        candidates[position].state = "applied".to_string();
        save_candidates(&root, &candidates)?;
        let mut view = self.user_prefs_view();
        view.snapshot = snapshot;
        Ok(view)
    }

    /// 取消或回退候选（使其立即失效）。
    ///
    /// # Errors
    ///
    /// 未接入档库或持久化写失败。
    pub fn user_prefs_cancel_candidate(
        &self,
        archive_id: &str,
    ) -> Result<UserPreferencesView, ServiceError> {
        let root = self
            .storage_data_root()
            .ok_or(ServiceError::Fault("archive.detached"))?;
        let mut candidates = load_candidates(&root);
        for candidate in &mut candidates {
            if candidate.archive_id == archive_id {
                candidate.state = "cancelled".to_string();
            }
        }
        // 有界保留取消记录，防止重开后同一摘要被重新登记。
        while candidates.len() > 32 {
            if let Some(pos) = candidates.iter().position(|c| c.state == "cancelled") {
                candidates.remove(pos);
            } else {
                break;
            }
        }
        save_candidates(&root, &candidates)?;
        Ok(self.user_prefs_view())
    }
}
