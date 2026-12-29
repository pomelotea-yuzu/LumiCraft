// V3-05/4.1 · 「最近使用」轻量列表；V4-06/1.2 扩展为本机最近工作记录仓库。
// 只存打开成功的入口、已核验的原片绑定与浏览恢复信息，不进档库、不碰编辑记录；
// 移出最近工作只改变首屏显示，不删文件或编辑。
// 读写串行并在同目录原子替换；文件损坏时另存 .corrupt 副本保留诊断，不静默覆盖。

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::*;

pub(crate) const RECENT_FILE: &str = "recent_open.json";
const RECENT_LIMIT: usize = 20;
const RECENT_VERSION: u32 = 2;

/// 文件夹浏览恢复信息（V4-06/2.2）；旧记录缺字段时按默认值处理。
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderBrowseState {
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default)]
    pub filter: Option<String>,
    #[serde(default)]
    pub scroll_top: f64,
    #[serde(default)]
    pub anchor_photo_id: String,
    #[serde(default)]
    pub anchor_rel_path: String,
    #[serde(default)]
    pub updated_at: u64,
}

/// 一条最近工作入口。`kind` 取 "folder" / "single" / "photo" / "set" / "layout"。
/// V3 旧记录只有 path、kind、name、lastPhotoId、openedAt、members，其余字段均可缺省。
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentEntry {
    pub path: String,
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub last_photo_id: String,
    #[serde(default)]
    pub opened_at: u64,
    /// V3-05/4.2：文件夹入口的成员指纹（相对路径 + 内容摘要），供目录搬移后重连核对。
    #[serde(default)]
    pub members: Vec<super::folder_reconnect::FolderMember>,
    /// V4-06：已核验的原片绑定与可回查身份。
    #[serde(default)]
    pub source_sha256: String,
    #[serde(default)]
    pub source_id: i64,
    #[serde(default)]
    pub variant_id: String,
    #[serde(default)]
    pub revision_token: String,
    #[serde(default)]
    pub display_path: String,
    /// 命名组图 / 排版作品 ID。
    #[serde(default)]
    pub set_id: String,
    #[serde(default)]
    pub asset_id: String,
    /// 文件夹浏览恢复信息。
    #[serde(default)]
    pub browse: Option<FolderBrowseState>,
    /// 最近一次成功打开或切换到该照片的修订时间（秒）。
    #[serde(default)]
    pub activity_at: u64,
}

impl RecentEntry {
    /// 卡片稳定身份键：已核验的档库来源优先用重连不变的 `source_id`，
    /// 否则用规范路径与内容摘要；只有路径的旧记录退化为路径键。
    #[must_use]
    pub fn key(&self) -> String {
        match self.kind.as_str() {
            "set" if !self.set_id.is_empty() => format!("set:{}", self.set_id),
            "layout" if !self.asset_id.is_empty() => format!("layout:{}", self.asset_id),
            "folder" => format!("folder:{}", self.path),
            "photo" | "single" => {
                if self.source_id > 0 {
                    format!("photo:s{}", self.source_id)
                } else if !self.source_sha256.is_empty() {
                    format!("photo:{}|{}", self.path, self.source_sha256)
                } else {
                    format!("path:{}", self.path)
                }
            }
            _ => format!("path:{}", self.path),
        }
    }

    /// 是否已由服务核验原片绑定（规范路径及内容摘要）。
    #[must_use]
    pub fn is_verified(&self) -> bool {
        !self.source_sha256.is_empty()
    }
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    entries: Vec<RecentEntry>,
    /// 独立保存的隐藏状态：不随打开历史淘汰，也不随档库查询翻页清理。
    #[serde(default)]
    hidden: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecentError {
    NoDataDir,
    Corrupt,
    Write,
}

impl RecentError {
    #[must_use]
    pub fn stable_code(self) -> &'static str {
        match self {
            Self::NoDataDir => "recent.no_data_dir",
            Self::Corrupt => "recent.read_failed",
            Self::Write => "recent.write_failed",
        }
    }
}

/// 串行化的本机最近记录仓库。读-改-写在同一把锁内完成，避免迟到更新覆盖新状态。
#[derive(Debug)]
pub struct RecentStore {
    path: Mutex<Option<PathBuf>>,
    gate: Mutex<()>,
    corrupt_seen: Mutex<Option<String>>,
    backup_seq: AtomicU64,
}

impl Default for RecentStore {
    fn default() -> Self {
        Self::new()
    }
}

impl RecentStore {
    #[must_use]
    pub fn new() -> Self {
        Self {
            path: Mutex::new(None),
            gate: Mutex::new(()),
            corrupt_seen: Mutex::new(None),
            backup_seq: AtomicU64::new(0),
        }
    }

    pub fn set_path(&self, path: PathBuf) {
        if let Ok(mut slot) = self.path.lock() {
            *slot = Some(path);
        }
    }

    fn path(&self) -> Option<PathBuf> {
        self.path.lock().ok().and_then(|p| p.clone())
    }

    /// 读取并保留损坏副本；文件不存在或目录尚未注入时为空记录。
    fn read_locked(&self, path: &Path) -> Result<RecentFile, RecentError> {
        if let Ok(slot) = self.corrupt_seen.lock()
            && let Some(code) = slot.as_ref()
        {
            return Err(if code == "corrupt" {
                RecentError::Corrupt
            } else {
                RecentError::Write
            });
        }
        let bytes = match std::fs::read(path) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(RecentFile::default()),
            Err(_) => {
                self.mark_corrupt("write");
                return Err(RecentError::Write);
            }
        };
        let parsed: RecentFile = match serde_json::from_slice(&bytes) {
            Ok(f) => f,
            Err(_) => {
                self.preserve_corrupt(path, &bytes);
                self.mark_corrupt("corrupt");
                return Err(RecentError::Corrupt);
            }
        };
        Ok(parsed)
    }

    fn mark_corrupt(&self, kind: &str) {
        if let Ok(mut slot) = self.corrupt_seen.lock() {
            *slot = Some(kind.to_string());
        }
    }

    fn preserve_corrupt(&self, path: &Path, bytes: &[u8]) {
        let seq = self.backup_seq.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let backup = path.with_file_name(format!(
            "{}.corrupt-{}-{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            stamp,
            seq
        ));
        let _ = std::fs::write(&backup, bytes);
    }

    fn store_locked(&self, path: &Path, file: &RecentFile) -> Result<(), RecentError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|_| RecentError::Write)?;
        }
        let bytes = serde_json::to_vec(&RecentFile {
            version: RECENT_VERSION,
            entries: file.entries.clone(),
            hidden: file.hidden.clone(),
        })
        .map_err(|_| RecentError::Write)?;
        // 同目录临时文件 + rename：原子替换，读到旧或新，不会读到半份。
        let tmp = path.with_extension("recent.tmp");
        std::fs::write(&tmp, &bytes).map_err(|e| {
            eprintln!("[recent] write tmp {} failed: {e}", tmp.display());
            RecentError::Write
        })?;
        // macOS 上替换非本进程创建的已有文件可能返回 EPERM（系统来源保护），
        // 此时退化为原地覆盖；正常路径仍走同目录原子 rename。
        if let Err(rename_err) = std::fs::rename(&tmp, path) {
            let fallback = std::fs::write(path, bytes);
            let _ = std::fs::remove_file(&tmp);
            if let Err(write_err) = fallback {
                eprintln!(
                    "[recent] rename {} -> {} failed: {rename_err}; in-place write failed: {write_err}",
                    tmp.display(),
                    path.display()
                );
                return Err(RecentError::Write);
            }
        }
        if let Ok(mut slot) = self.corrupt_seen.lock() {
            *slot = None;
        }
        Ok(())
    }

    /// 读取当前快照；损坏或不可写时返回对应稳定码，调用方据以保留另一侧记录并提示重试。
    pub fn snapshot(&self) -> Result<RecentFile, RecentError> {
        let _gate = self.gate.lock().map_err(|_| RecentError::Write)?;
        let path = self.path().ok_or(RecentError::NoDataDir)?;
        self.read_locked(&path)
    }

    /// 串行读-改-写。闭包只操作内存快照，返回值由仓库统一原子落盘。
    pub fn update<R>(&self, f: impl FnOnce(&mut RecentFile) -> R) -> Result<R, RecentError> {
        let _gate = self.gate.lock().map_err(|_| RecentError::Write)?;
        let path = self.path().ok_or(RecentError::NoDataDir)?;
        let mut file = self.read_locked(&path)?;
        let result = f(&mut file);
        self.store_locked(&path, &file)?;
        Ok(result)
    }

    pub fn record_open(&self, entry: RecentEntry) -> Result<Vec<RecentEntry>, RecentError> {
        self.update(|file| {
            // FIX11：同一原片的旧路径记录与新核验记录并成一条，延续原卡片并更新时间；
            // 同一稳定身份的所有活动归到一条；保留最近一次有效活动时间。
            let mut entry = entry;
            let mut absorbed = vec![entry.key()];
            if matches!(entry.kind.as_str(), "photo" | "single") {
                for existing in &file.entries {
                    let existing_key = existing.key();
                    if absorbed.contains(&existing_key) || !same_photo_object(existing, &entry) {
                        continue;
                    }
                    if entry.source_id == 0 && existing.source_id > 0 {
                        entry.source_id = existing.source_id;
                    }
                    absorbed.push(existing_key);
                }
            }
            file.entries.retain(|e| !absorbed.contains(&e.key()));
            file.hidden.retain(|h| !absorbed.contains(h));
            file.entries.insert(0, entry);
            if file.entries.len() > RECENT_LIMIT {
                file.entries.truncate(RECENT_LIMIT);
            }
            file.entries.clone()
        })
    }

    pub fn hide(&self, key: &str) -> Result<Vec<RecentEntry>, RecentError> {
        self.update(|file| {
            if !file.hidden.iter().any(|h| h == key) {
                file.hidden.push(key.to_string());
            }
            file.entries.clone()
        })
    }
}

/// FIX11：旧照片记录与新记录是否指向同一原片、可在续接时并成一条。
/// 同路径且绑定不冲突、新记录身份不弱于旧记录时才合并；同路径不同内容/来源各自保留。
fn same_photo_object(existing: &RecentEntry, incoming: &RecentEntry) -> bool {
    if !matches!(existing.kind.as_str(), "photo" | "single") {
        return false;
    }
    if existing.path != incoming.path {
        return false;
    }
    let sha_conflict = !existing.source_sha256.is_empty()
        && !incoming.source_sha256.is_empty()
        && !existing
            .source_sha256
            .eq_ignore_ascii_case(&incoming.source_sha256);
    if sha_conflict {
        return false;
    }
    if existing.source_id > 0 && incoming.source_id > 0 && existing.source_id != incoming.source_id
    {
        return false;
    }
    let incoming_verified = !incoming.source_sha256.is_empty() || incoming.source_id > 0;
    let existing_verified = !existing.source_sha256.is_empty() || existing.source_id > 0;
    incoming_verified || !existing_verified
}

/// 一条已保存版本的续接入口。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentSavedVariant {
    pub variant_id: String,
    pub variant_name: String,
    pub revision: u64,
    pub revision_token: String,
    pub source_path: String,
    pub sha256: String,
    pub source_id: i64,
    pub updated_at: i64,
}

/// 最近工作卡片：合并本机打开活动与档库已完整保存的活动。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentWorkCard {
    pub key: String,
    pub kind: String,
    pub name: String,
    pub display_path: String,
    pub last_activity_at: u64,
    pub opened_at: Option<u64>,
    pub saved_at: Option<u64>,
    /// 同秒优先已有明确打开目标的活动。
    pub primary_kind: String,
    pub primary_path: String,
    pub primary_variant_id: String,
    pub primary_revision_token: String,
    pub verified: bool,
    pub source_sha256: String,
    pub source_id: i64,
    pub set_id: String,
    pub asset_id: String,
    pub saved_variants: Vec<RecentSavedVariant>,
    pub browse: Option<FolderBrowseState>,
    pub members: Vec<super::folder_reconnect::FolderMember>,
    pub last_photo_id: String,
    /// FIX11：卡片封面来源（文件夹取成员封面；组图/排版暂空）。
    pub cover_path: String,
    pub cover_sha256: String,
}

fn saved_key(saved: &lumicraft_service::archive::RecentSaved) -> String {
    if saved.source_id > 0 {
        format!("photo:s{}", saved.source_id)
    } else {
        format!("photo:{}|{}", saved.source_path, saved.sha256)
    }
}

fn saved_variant(saved: &lumicraft_service::archive::RecentSaved) -> RecentSavedVariant {
    RecentSavedVariant {
        variant_id: saved.variant_id.clone(),
        variant_name: saved.variant_name.clone(),
        revision: saved.revision,
        revision_token: saved.revision_token.clone(),
        source_path: saved.source_path.clone(),
        sha256: saved.sha256.clone(),
        source_id: saved.source_id,
        updated_at: saved.updated_at,
    }
}

/// 纯逻辑：按核验过的绑定投影打开与保存活动；未核验旧路径与档库各自显示。
#[must_use]
pub fn project_recent_work(
    local: Vec<RecentEntry>,
    saved: Vec<lumicraft_service::archive::RecentSaved>,
    hidden: &HashSet<String>,
) -> Vec<RecentWorkCard> {
    let mut cards: Vec<RecentWorkCard> = Vec::new();
    for entry in local {
        let key = entry.key();
        if let Some(card) = cards.iter_mut().find(|c| c.key == key) {
            let at = entry.activity_at.max(entry.opened_at);
            if at >= card.opened_at.unwrap_or(0) {
                card.opened_at = Some(at);
                card.name = entry.name.clone();
                card.display_path = entry.display_path.clone();
                card.last_photo_id = entry.last_photo_id.clone();
                card.primary_path = entry.path.clone();
                card.primary_variant_id = entry.variant_id.clone();
                card.primary_revision_token = entry.revision_token.clone();
                card.source_sha256 = entry.source_sha256.clone();
                card.source_id = entry.source_id;
                card.verified = card.verified || entry.is_verified();
                card.browse = entry.browse.clone();
                card.members = entry.members.clone();
            }
        } else {
            let at = entry.activity_at.max(entry.opened_at);
            cards.push(RecentWorkCard {
                key: key.clone(),
                kind: entry.kind.clone(),
                name: entry.name.clone(),
                display_path: if entry.display_path.is_empty() {
                    entry.path.clone()
                } else {
                    entry.display_path.clone()
                },
                last_activity_at: at,
                opened_at: Some(at),
                saved_at: None,
                primary_kind: "open".to_string(),
                primary_path: entry.path.clone(),
                primary_variant_id: entry.variant_id.clone(),
                primary_revision_token: entry.revision_token.clone(),
                verified: entry.is_verified(),
                source_sha256: entry.source_sha256.clone(),
                source_id: entry.source_id,
                set_id: entry.set_id.clone(),
                asset_id: entry.asset_id.clone(),
                saved_variants: Vec::new(),
                browse: entry.browse.clone(),
                members: entry.members.clone(),
                last_photo_id: entry.last_photo_id.clone(),
                cover_path: String::new(),
                cover_sha256: String::new(),
            });
        }
    }
    for item in saved {
        let key = saved_key(&item);
        // 首次打开尚未首存时本机记录可能只有规范路径与内容摘要（无档库 source_id）；
        // 用同一绑定把「打开过」与「已保存」合成一张卡，并补齐稳定身份。
        let path_key = format!(
            "photo:{}|{}",
            item.source_path,
            item.sha256.to_ascii_lowercase()
        );
        let at = u64::try_from(item.updated_at).unwrap_or(0);
        let variant = saved_variant(&item);
        let matched_key = cards
            .iter()
            .find(|c| c.key == key)
            .map(|c| c.key.clone())
            .or_else(|| {
                cards
                    .iter()
                    .find(|c| c.key == path_key && c.verified)
                    .map(|c| c.key.clone())
            });
        let Some(card) = matched_key.and_then(|k| cards.iter_mut().find(|c| c.key == k)) else {
            cards.push(RecentWorkCard {
                key,
                kind: "photo".to_string(),
                name: item.file_name.clone(),
                display_path: item.source_path.clone(),
                last_activity_at: at,
                opened_at: None,
                saved_at: Some(at),
                primary_kind: "saved".to_string(),
                primary_path: item.source_path.clone(),
                primary_variant_id: item.variant_id.clone(),
                primary_revision_token: item.revision_token.clone(),
                verified: true,
                source_sha256: item.sha256.clone(),
                source_id: item.source_id,
                set_id: String::new(),
                asset_id: String::new(),
                saved_variants: vec![variant],
                browse: None,
                members: Vec::new(),
                last_photo_id: String::new(),
                cover_path: String::new(),
                cover_sha256: String::new(),
            });
            continue;
        };
        if card.key != key {
            card.key = key.clone();
            card.source_id = item.source_id;
        }
        card.saved_variants.push(variant);
        let saved_at = card.saved_at.unwrap_or(0).max(at);
        card.saved_at = Some(saved_at);
        card.last_activity_at = card.opened_at.unwrap_or(0).max(saved_at);
        // 同秒优先已有明确打开目标的活动。
        if saved_at > card.opened_at.unwrap_or(0) {
            card.primary_kind = "saved".to_string();
            card.primary_path = item.source_path.clone();
            card.primary_variant_id = item.variant_id.clone();
            card.primary_revision_token = item.revision_token.clone();
            card.source_sha256 = item.sha256.clone();
            card.source_id = item.source_id;
            card.verified = true;
        }
    }
    for card in &mut cards {
        card.saved_variants.sort_by(|a, b| {
            b.updated_at
                .cmp(&a.updated_at)
                .then_with(|| a.variant_id.cmp(&b.variant_id))
        });
        let (cover_path, cover_sha256) = match card.kind.as_str() {
            "photo" | "single" => (card.primary_path.clone(), card.source_sha256.clone()),
            "folder" => folder_cover(card),
            _ => (String::new(), String::new()),
        };
        card.cover_path = cover_path;
        card.cover_sha256 = cover_sha256;
    }
    cards.retain(|c| !hidden.contains(&c.key));
    cards.sort_by(|a, b| {
        b.last_activity_at
            .cmp(&a.last_activity_at)
            .then_with(|| a.key.cmp(&b.key))
    });
    cards
}

/// FIX11：文件夹卡片封面取首个可用成员（优先已核验、普通图像，其次 RAW，按相对路径稳定排序）。
fn folder_cover(card: &RecentWorkCard) -> (String, String) {
    let best = card
        .members
        .iter()
        .filter(|m| !m.rel.is_empty())
        .min_by_key(|m| {
            (
                m.sha256.is_empty(),
                !is_ordinary_cover(&m.rel),
                m.rel.as_str(),
            )
        });
    match best {
        Some(member) => (
            Path::new(&card.primary_path)
                .join(&member.rel)
                .to_string_lossy()
                .to_string(),
            member.sha256.clone(),
        ),
        None => (String::new(), String::new()),
    }
}

fn is_ordinary_cover(rel: &str) -> bool {
    let ext = Path::new(rel)
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "avif" | "heic" | "heif" | "tif" | "tiff"
    )
}

/// V4-06/2.2：文件夹浏览状态的独立写回（查询、排序、滚动与焦点锚点）。
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowseStateUpdate {
    pub path: String,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub sort: Option<String>,
    #[serde(default)]
    pub reverse: bool,
    #[serde(default)]
    pub filter: Option<String>,
    #[serde(default)]
    pub scroll_top: f64,
    #[serde(default)]
    pub anchor_photo_id: String,
    #[serde(default)]
    pub anchor_rel_path: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[tauri::command]
pub fn prod_recent_browse_state(
    state: State<'_, ProdState>,
    update: BrowseStateUpdate,
) -> Result<serde_json::Value, String> {
    let now = now_secs();
    let browse = FolderBrowseState {
        query: update.query,
        sort: update.sort,
        reverse: update.reverse,
        filter: update.filter,
        scroll_top: update.scroll_top,
        anchor_photo_id: update.anchor_photo_id,
        anchor_rel_path: update.anchor_rel_path,
        updated_at: now,
    };
    state
        .recent_store
        .update(|file| {
            let existing = file
                .entries
                .iter_mut()
                .find(|e| e.kind == "folder" && e.path == update.path);
            if let Some(entry) = existing {
                entry.browse = Some(browse.clone());
                entry.activity_at = now;
                entry.opened_at = now;
            } else {
                let name = update.name.clone().unwrap_or_else(|| {
                    Path::new(&update.path)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_else(|| update.path.clone())
                });
                let entry = RecentEntry {
                    path: update.path.clone(),
                    kind: "folder".to_string(),
                    name,
                    last_photo_id: String::new(),
                    opened_at: now,
                    members: Vec::new(),
                    source_sha256: String::new(),
                    source_id: 0,
                    variant_id: String::new(),
                    revision_token: String::new(),
                    display_path: update.path.clone(),
                    set_id: String::new(),
                    asset_id: String::new(),
                    browse: Some(browse.clone()),
                    activity_at: now,
                };
                file.entries.insert(0, entry);
                if file.entries.len() > RECENT_LIMIT {
                    file.entries.truncate(RECENT_LIMIT);
                }
            }
            file.entries.clone()
        })
        .map_err(|e| e.stable_code().to_string())
        .and_then(|entries| serde_json::to_value(entries).map_err(|e| e.to_string()))
}

/// V4-06/2.2：后台补采目录成员指纹；迟到补采只更新仍有效的记录，不改活动时间。
#[tauri::command]
pub fn prod_recent_update_fingerprint(
    state: State<'_, ProdState>,
    path: String,
    members: Vec<super::folder_reconnect::FolderMember>,
) -> Result<serde_json::Value, String> {
    state
        .recent_store
        .update(|file| {
            if let Some(entry) = file
                .entries
                .iter_mut()
                .find(|e| e.kind == "folder" && e.path == path)
            {
                entry.members = members;
            }
            file.entries.clone()
        })
        .map_err(|e| e.stable_code().to_string())
        .and_then(|entries| serde_json::to_value(entries).map_err(|e| e.to_string()))
}

/// V4-06/2.4：照片卡片重新定位请求。
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoRelocateReq {
    pub key: String,
    pub path: String,
    pub expected_sha256: String,
    pub source_id: i64,
    #[serde(default)]
    pub variant_id: Option<String>,
    pub candidate: String,
}

fn relocation_args(req: &PhotoRelocateReq) -> (&Path, &str, i64, Option<&str>, &Path) {
    (
        Path::new(&req.path),
        req.expected_sha256.as_str(),
        req.source_id,
        req.variant_id.as_deref(),
        Path::new(&req.candidate),
    )
}

#[tauri::command]
pub fn prod_recent_relocate_photo_plan(
    state: State<'_, ProdState>,
    req: PhotoRelocateReq,
) -> Result<serde_json::Value, String> {
    let current = state
        .recent_store
        .snapshot()
        .map_err(|e| e.stable_code().to_string())?;
    if !current.entries.iter().any(|e| e.key() == req.key) {
        return Err("recent.entry_missing".to_string());
    }
    let (old_path, sha, source_id, variant_id, candidate) = relocation_args(&req);
    state
        .service
        .plan_recent_photo_relocation(old_path, sha, source_id, variant_id, candidate)
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_recent_relocate_photo_commit(
    state: State<'_, ProdState>,
    req: PhotoRelocateReq,
) -> Result<serde_json::Value, String> {
    let (old_path, sha, source_id, variant_id, candidate) = relocation_args(&req);
    let plan = state
        .service
        .commit_recent_photo_relocation(old_path, sha, source_id, variant_id, candidate)
        .map_err(|e| state.fail(e))?;
    let new_path = plan["newPath"].as_str().unwrap_or("").to_string();
    let new_sha = plan["newSha256"].as_str().unwrap_or("").to_string();
    state
        .recent_store
        .update(|file| {
            if let Some(entry) = file.entries.iter_mut().find(|e| e.key() == req.key) {
                entry.path = new_path.clone();
                entry.display_path = new_path.clone();
                entry.source_sha256 = new_sha.clone();
            }
            file.entries.clone()
        })
        .map_err(|e| e.stable_code().to_string())?;
    Ok(plan)
}

/// 冷启动最近工作小图：按记录核验原片并用同一份输入生成小图，无需接纳修图工作区。
#[tauri::command]
pub async fn prod_recent_thumbnail(
    state: State<'_, ProdState>,
    path: String,
    expected_sha256: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let service = Arc::clone(&state.service);
    let (bytes, _lease) = tauri::async_runtime::spawn_blocking(move || {
        service.recent_thumbnail(Path::new(&path), expected_sha256.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| state.fail(e))?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// 最近工作合并投影：本机记录与档库查询可独立失败，界面保留成功的一侧并可重试。
#[tauri::command]
pub fn prod_recent_work(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let (local, hidden, local_error) = match state.recent_store.snapshot() {
        Ok(file) => (
            file.entries,
            file.hidden.into_iter().collect::<HashSet<_>>(),
            None,
        ),
        Err(e) => (
            Vec::new(),
            HashSet::new(),
            Some(e.stable_code().to_string()),
        ),
    };
    // V4-06/2.4：档库重连已提交但本机写回中断或重启时，凭重连不变的 source_id
    // 与已保存版本 ID 找回新路径，并补写本机副本；同内容独立副本不会误认。
    let mut local = local;
    // 已核验但尚无档库 source_id 的记录：把路径归一为规范路径，
    // 才能与档库保存条目的规范绑定合成同一张卡（/var 与 /private/var 不拆卡）。
    for entry in &mut local {
        if entry.source_id == 0
            && entry.is_verified()
            && let Ok(canonical) = Path::new(&entry.path).canonicalize()
        {
            let canonical = canonical.to_string_lossy().to_string();
            if canonical != entry.path {
                let old = entry.path.clone();
                let key = entry.key();
                entry.path = canonical.clone();
                entry.display_path = canonical.clone();
                let _ = state.recent_store.update(|file| {
                    if let Some(item) = file
                        .entries
                        .iter_mut()
                        .find(|e| e.key() == key && e.path == old)
                    {
                        item.path = canonical.clone();
                        item.display_path = canonical.clone();
                    }
                    file.entries.clone()
                });
            }
        }
    }
    for entry in &mut local {
        if entry.source_id <= 0 {
            continue;
        }
        if let Ok(Some(binding)) = state
            .service
            .recent_source_binding(entry.source_id, Some(&entry.variant_id))
        {
            let canonical = binding.canonical_path.to_string_lossy().to_string();
            if canonical != entry.path && !canonical.is_empty() {
                let key = entry.key();
                let old_path = entry.path.clone();
                entry.path = canonical.clone();
                entry.display_path = canonical.clone();
                entry.source_sha256 = binding.sha256.clone();
                let _ = state.recent_store.update(|file| {
                    if let Some(item) = file
                        .entries
                        .iter_mut()
                        .find(|e| e.key() == key && e.path == old_path)
                    {
                        item.path = canonical.clone();
                        item.display_path = canonical.clone();
                        item.source_sha256 = binding.sha256.clone();
                    }
                    file.entries.clone()
                });
            }
        }
    }
    let saved_result = if state.service.archive_attached() {
        state.service.recent_saved()
    } else if let Some(dir) = state.workspace_dir() {
        state.service.recent_saved_at(&dir)
    } else {
        Ok(Vec::new())
    };
    let (saved, archive_error) = match saved_result {
        Ok(list) => (list, None),
        Err(e) => (Vec::new(), Some(e.stable_code().to_string())),
    };
    // V4-06/2.1：把档库确认的 source_id 补回本机已核验记录。
    // 否则本机键仍是 `photo:<path>|<sha>`，而合并卡片键是 `photo:s<id>`，
    // 后续按卡片键做移除或重新定位会判 entry_missing。
    let has_unlinked = state.recent_store.snapshot().ok().is_some_and(|file| {
        file.entries
            .iter()
            .any(|e| e.source_id == 0 && e.is_verified())
    });
    if has_unlinked {
        let _ = state.recent_store.update(|file| {
            let mut changed = false;
            for entry in &mut file.entries {
                if entry.source_id == 0
                    && entry.is_verified()
                    && let Some(item) = saved.iter().find(|s| {
                        s.source_id > 0
                            && entry.path == s.source_path
                            && entry.source_sha256.eq_ignore_ascii_case(&s.sha256)
                    })
                {
                    entry.source_id = item.source_id;
                    changed = true;
                }
            }
            if changed {
                Some(file.entries.clone())
            } else {
                None
            }
        });
    }
    let cards = project_recent_work(local, saved, &hidden);
    Ok(json!({
        "cards": cards,
        "localError": local_error,
        "archiveError": archive_error,
        "empty": cards.is_empty() && local_error.is_none() && archive_error.is_none(),
    }))
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// 记录一条最近使用（打开成功才调用）。路径按传入原样去重，不解析符号链接。
#[tauri::command]
pub fn prod_recent_record(
    state: State<'_, ProdState>,
    path: String,
    kind: String,
    name: String,
    last_photo_id: Option<String>,
    members: Option<Vec<super::folder_reconnect::FolderMember>>,
) -> Result<serde_json::Value, String> {
    let now = now_secs();
    let entry = RecentEntry {
        path: path.clone(),
        kind: if kind == "single" { "single" } else { "folder" }.to_string(),
        name,
        last_photo_id: last_photo_id.unwrap_or_default(),
        opened_at: now,
        members: members.unwrap_or_default(),
        source_sha256: String::new(),
        source_id: 0,
        variant_id: String::new(),
        revision_token: String::new(),
        display_path: String::new(),
        set_id: String::new(),
        asset_id: String::new(),
        browse: None,
        activity_at: now,
    };
    state
        .recent_store
        .record_open(entry)
        .map_err(|e| e.stable_code().to_string())
        .and_then(|entries| serde_json::to_value(entries).map_err(|e| e.to_string()))
}

/// 记录一次已核验的最近工作活动（成功打开、切版本、保存回执后调用）。
#[tauri::command]
pub fn prod_recent_record_work(
    state: State<'_, ProdState>,
    entry: RecentEntry,
) -> Result<serde_json::Value, String> {
    let mut entry = entry;
    if entry.opened_at == 0 {
        entry.opened_at = now_secs();
    }
    if entry.activity_at == 0 {
        entry.activity_at = entry.opened_at;
    }
    state
        .recent_store
        .record_open(entry)
        .map_err(|e| e.stable_code().to_string())
        .and_then(|entries| serde_json::to_value(entries).map_err(|e| e.to_string()))
}

/// V3-05/4.2：确认重连后把最近使用入口改指向新目录，并按新位置重取成员指纹。
/// 只更新引用与恢复信息；编辑、标记、配对与修图历史一律不动。
#[tauri::command]
pub fn prod_recent_relink(
    state: State<'_, ProdState>,
    old_path: String,
    new_path: String,
) -> Result<serde_json::Value, String> {
    let fingerprint = super::folder_reconnect::fingerprint(&new_path)?;
    let entries = state
        .recent_store
        .update(|file| {
            let Some(entry) = file.entries.iter_mut().find(|e| e.path == old_path) else {
                return Err("recent.entry_missing".to_string());
            };
            entry.path = new_path.clone();
            entry.name = std::path::Path::new(&new_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| new_path.clone());
            entry.members = fingerprint;
            Ok(file.entries.clone())
        })
        .map_err(|e| e.stable_code().to_string())??;
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

/// 列出最近使用（最新在前）。文件损坏时明确返回 `recent.read_failed`，不静默当空列表。
#[tauri::command]
pub fn prod_recent_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let file = state
        .recent_store
        .snapshot()
        .map_err(|e| e.stable_code().to_string())?;
    serde_json::to_value(file.entries).map_err(|e| e.to_string())
}

/// 移除一条最近使用入口的显示（只加入隐藏集合，不删引用与编辑）。
#[tauri::command]
pub fn prod_recent_remove(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let key = state
        .recent_store
        .snapshot()
        .map_err(|e| e.stable_code().to_string())?
        .entries
        .iter()
        .find(|e| e.path == path)
        .map_or_else(|| format!("path:{path}"), RecentEntry::key);
    state
        .recent_store
        .hide(&key)
        .map_err(|e| e.stable_code().to_string())?;
    // 兼容旧调用者：同时返回仍可见的 entries。
    let entries = state
        .recent_store
        .snapshot()
        .map_err(|e| e.stable_code().to_string())?
        .entries
        .into_iter()
        .filter(|e| e.key() != key)
        .collect::<Vec<_>>();
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

/// 按稳定身份键移出最近工作；只影响本机首屏显示。
#[tauri::command]
pub fn prod_recent_hide(
    state: State<'_, ProdState>,
    key: String,
) -> Result<serde_json::Value, String> {
    state
        .recent_store
        .hide(&key)
        .map_err(|e| e.stable_code().to_string())?;
    Ok(json!({ "hidden": key }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn entry(path: &str, at: u64) -> RecentEntry {
        RecentEntry {
            path: path.into(),
            kind: "folder".into(),
            name: path.rsplit('/').next().unwrap_or(path).into(),
            last_photo_id: String::new(),
            opened_at: at,
            members: Vec::new(),
            source_sha256: String::new(),
            source_id: 0,
            variant_id: String::new(),
            revision_token: String::new(),
            display_path: String::new(),
            set_id: String::new(),
            asset_id: String::new(),
            browse: None,
            activity_at: at,
        }
    }

    fn temp_store(tag: &str) -> (std::path::PathBuf, RecentStore) {
        let dir =
            std::env::temp_dir().join(format!("lumicraft-recent-{}-{}", tag, std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("recent_open.json");
        let _ = std::fs::remove_file(&path);
        let store = RecentStore::new();
        store.set_path(path.clone());
        (dir, store)
    }

    #[test]
    fn record_open_dedupes_by_key_and_puts_latest_first() {
        let (dir, store) = temp_store("dedup");
        store.record_open(entry("/a", 1)).unwrap();
        store.record_open(entry("/b", 2)).unwrap();
        store.record_open(entry("/a", 3)).unwrap();
        let snap = store.snapshot().unwrap();
        assert_eq!(snap.entries.len(), 2);
        assert_eq!(snap.entries[0].path, "/a");
        assert_eq!(snap.entries[0].opened_at, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_open_trims_to_limit() {
        let (dir, store) = temp_store("limit");
        for i in 0..(RECENT_LIMIT + 5) {
            store
                .record_open(entry(&format!("/p{i}"), i as u64))
                .unwrap();
        }
        let snap = store.snapshot().unwrap();
        assert_eq!(snap.entries.len(), RECENT_LIMIT);
        assert_eq!(snap.entries[0].path, "/p24");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn v3_legacy_json_loads_with_defaults() {
        let legacy = r#"{"entries":[{"path":"/a/IMG.JPG","kind":"single","name":"IMG.JPG","lastPhotoId":"p1","openedAt":123,"members":[]}]}"#;
        let parsed: RecentFile = serde_json::from_str(legacy).unwrap();
        assert_eq!(parsed.version, 0);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].last_photo_id, "p1");
        assert_eq!(parsed.entries[0].key(), "path:/a/IMG.JPG");
        assert!(!parsed.entries[0].is_verified());
        assert!(parsed.hidden.is_empty());
    }

    #[test]
    fn stable_key_uses_source_id_when_verified() {
        let mut e = entry("/a/IMG.JPG", 10);
        e.kind = "photo".into();
        e.source_sha256 = "abc".into();
        e.source_id = 42;
        assert_eq!(e.key(), "photo:s42");
        e.source_id = 0;
        assert_eq!(e.key(), "photo:/a/IMG.JPG|abc");
    }

    #[test]
    fn hidden_state_survives_history_trim() {
        let dir =
            std::env::temp_dir().join(format!("lumicraft-recent-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("recent_open.json");
        let _ = std::fs::remove_file(&path);
        let store = RecentStore::new();
        store.set_path(path.clone());
        let hidden_key = entry("/keep-hidden", 1).key();
        store.hide(&hidden_key).unwrap();
        for i in 0..(RECENT_LIMIT + 3) {
            store
                .record_open(entry(&format!("/p{i}"), i as u64 + 2))
                .unwrap();
        }
        let snap = store.snapshot().unwrap();
        assert_eq!(snap.entries.len(), RECENT_LIMIT);
        assert!(snap.hidden.contains(&hidden_key));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_updates_do_not_overwrite_each_other() {
        let dir = std::env::temp_dir().join(format!(
            "lumicraft-recent-concurrent-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("recent_open.json");
        let _ = std::fs::remove_file(&path);
        let store = Arc::new(RecentStore::new());
        store.set_path(path.clone());
        let mut handles = Vec::new();
        for i in 0..8u64 {
            let s = Arc::clone(&store);
            handles.push(std::thread::spawn(move || {
                s.record_open(entry(&format!("/c{i}"), i + 1)).unwrap();
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let snap = store.snapshot().unwrap();
        assert_eq!(snap.entries.len(), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn saved(
        path: &str,
        sha: &str,
        source_id: i64,
        variant_id: &str,
        variant_name: &str,
        revision: u64,
        updated_at: i64,
    ) -> lumicraft_service::archive::RecentSaved {
        lumicraft_service::archive::RecentSaved {
            file_name: path.rsplit('/').next().unwrap_or(path).into(),
            source_path: path.into(),
            sha256: sha.into(),
            source_id,
            variant_id: variant_id.into(),
            variant_name: variant_name.into(),
            revision_token: format!("tok-{variant_id}-{revision}"),
            revision,
            updated_at,
        }
    }

    #[test]
    fn verified_open_and_saved_merge_with_separate_times_and_versions() {
        let mut e = entry("/a/IMG.JPG", 100);
        e.kind = "photo".into();
        e.source_sha256 = "aaa".into();
        e.source_id = 7;
        e.variant_id = "v2".into();
        e.revision_token = "tok-v2".into();
        e.activity_at = 100;
        let cards = project_recent_work(
            vec![e],
            vec![
                saved("/a/IMG.JPG", "aaa", 7, "v2", "冷调", 3, 90),
                saved("/a/IMG.JPG", "aaa", 7, "v1", "暖调", 2, 80),
            ],
            &HashSet::new(),
        );
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].key, "photo:s7");
        assert_eq!(cards[0].opened_at, Some(100));
        assert_eq!(cards[0].saved_at, Some(90));
        assert_eq!(cards[0].primary_kind, "open");
        assert_eq!(cards[0].primary_variant_id, "v2");
        assert_eq!(cards[0].saved_variants.len(), 2);
        assert_eq!(cards[0].saved_variants[0].variant_id, "v2");
    }

    #[test]
    fn same_name_different_paths_and_same_content_different_bindings_stay_separate() {
        let mut a = entry("/dir1/IMG.JPG", 100);
        a.kind = "photo".into();
        a.source_sha256 = "aaa".into();
        a.source_id = 1;
        let mut b = entry("/dir2/IMG.JPG", 101);
        b.kind = "photo".into();
        b.source_sha256 = "aaa".into();
        b.source_id = 2;
        let cards = project_recent_work(
            vec![a, b],
            vec![
                saved("/dir1/IMG.JPG", "aaa", 1, "v1", "默认", 1, 90),
                saved("/dir2/IMG.JPG", "aaa", 2, "v1", "默认", 1, 91),
            ],
            &HashSet::new(),
        );
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].key, "photo:s2");
        assert_eq!(cards[1].key, "photo:s1");
    }

    #[test]
    fn legacy_path_only_entry_does_not_merge_with_saved() {
        let mut legacy = entry("/a/IMG.JPG", 100);
        legacy.kind = "single".into();
        let cards = project_recent_work(
            vec![legacy],
            vec![saved("/a/IMG.JPG", "aaa", 7, "v1", "默认", 1, 90)],
            &HashSet::new(),
        );
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].key, "path:/a/IMG.JPG");
        assert_eq!(cards[0].kind, "single");
        assert_eq!(cards[1].key, "photo:s7");
    }

    #[test]
    fn verified_open_without_source_id_merges_into_saved_by_binding() {
        let mut e = entry("/a/IMG.JPG", 100);
        e.kind = "photo".into();
        e.source_sha256 = "aaa".into();
        let cards = project_recent_work(
            vec![e],
            vec![saved("/a/IMG.JPG", "aaa", 7, "v1", "默认", 1, 90)],
            &HashSet::new(),
        );
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].key, "photo:s7");
        assert_eq!(cards[0].source_id, 7);
        assert_eq!(cards[0].opened_at, Some(100));
        assert_eq!(cards[0].saved_at, Some(90));
    }

    #[test]
    fn verified_open_absorbs_legacy_path_entry_into_one_card() {
        let (dir, store) = temp_store("merge-legacy");
        let mut legacy = entry("/a/IMG.JPG", 100);
        legacy.kind = "photo".into();
        legacy.last_photo_id = "sha256:abc#jpeg".into();
        store.record_open(legacy).unwrap();
        assert_eq!(
            store.snapshot().unwrap().entries[0].key(),
            "path:/a/IMG.JPG"
        );

        let mut verified = entry("/a/IMG.JPG", 200);
        verified.kind = "photo".into();
        verified.source_sha256 = "abc".into();
        verified.variant_id = "v1".into();
        let entries = store.record_open(verified).unwrap();
        assert_eq!(entries.len(), 1, "同一原片的旧路径记录应被新核验记录合并");
        assert_eq!(entries[0].opened_at, 200);
        assert_eq!(entries[0].activity_at, 200);
        assert_eq!(entries[0].source_sha256, "abc");
        assert_eq!(entries[0].key(), "photo:/a/IMG.JPG|abc");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn verified_open_keeps_existing_source_id_when_merging() {
        let (dir, store) = temp_store("merge-source-id");
        let mut saved = entry("/a/IMG.JPG", 100);
        saved.kind = "photo".into();
        saved.source_id = 7;
        saved.source_sha256 = "abc".into();
        store.record_open(saved).unwrap();
        let mut reopened = entry("/a/IMG.JPG", 300);
        reopened.kind = "photo".into();
        reopened.source_sha256 = "abc".into();
        let entries = store.record_open(reopened).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source_id, 7, "合并保留已有档库 source_id");
        assert_eq!(entries[0].key(), "photo:s7");
        assert_eq!(entries[0].opened_at, 300);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn same_path_different_content_or_source_is_not_merged() {
        let (dir, store) = temp_store("merge-conflict");
        let mut first = entry("/a/IMG.JPG", 100);
        first.kind = "photo".into();
        first.source_sha256 = "aaa".into();
        store.record_open(first).unwrap();
        let mut replaced = entry("/a/IMG.JPG", 200);
        replaced.kind = "photo".into();
        replaced.source_sha256 = "bbb".into();
        store.record_open(replaced).unwrap();
        assert_eq!(
            store.snapshot().unwrap().entries.len(),
            2,
            "同路径不同内容各自保留"
        );

        let (dir2, store2) = temp_store("merge-source-conflict");
        let mut one = entry("/b/IMG.JPG", 100);
        one.kind = "photo".into();
        one.source_id = 1;
        store2.record_open(one).unwrap();
        let mut other = entry("/b/IMG.JPG", 200);
        other.kind = "photo".into();
        other.source_id = 2;
        store2.record_open(other).unwrap();
        assert_eq!(
            store2.snapshot().unwrap().entries.len(),
            2,
            "同路径不同来源各自保留"
        );
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&dir2);
    }

    #[test]
    fn folder_cover_prefers_verified_ordinary_image() {
        let mut e = entry("/photos", 10);
        e.kind = "folder".into();
        e.members = vec![
            super::super::folder_reconnect::FolderMember {
                rel: "a.nef".into(),
                sha256: "raw".into(),
            },
            super::super::folder_reconnect::FolderMember {
                rel: "b.jpg".into(),
                sha256: "jpg".into(),
            },
            super::super::folder_reconnect::FolderMember {
                rel: "c.jpg".into(),
                sha256: String::new(),
            },
        ];
        let cards = project_recent_work(vec![e.clone()], vec![], &HashSet::new());
        assert_eq!(cards[0].cover_path, "/photos/b.jpg");
        assert_eq!(cards[0].cover_sha256, "jpg");

        e.members.clear();
        let no_members = project_recent_work(vec![e], vec![], &HashSet::new());
        assert!(no_members[0].cover_path.is_empty());
        assert!(no_members[0].cover_sha256.is_empty());
    }

    #[test]
    fn photo_cards_expose_primary_path_as_cover() {
        let mut e = entry("/a/IMG.JPG", 100);
        e.kind = "photo".into();
        e.source_sha256 = "aaa".into();
        e.source_id = 7;
        let cards = project_recent_work(vec![e], vec![], &HashSet::new());
        assert_eq!(cards[0].cover_path, "/a/IMG.JPG");
        assert_eq!(cards[0].cover_sha256, "aaa");
    }

    #[test]
    fn hidden_key_filters_card_and_same_second_prefers_open() {
        let mut e = entry("/a/IMG.JPG", 90);
        e.kind = "photo".into();
        e.source_sha256 = "aaa".into();
        e.source_id = 7;
        e.activity_at = 90;
        let s = saved("/a/IMG.JPG", "aaa", 7, "v1", "默认", 1, 90);
        let mut hidden = HashSet::new();
        hidden.insert("photo:s7".to_string());
        assert!(project_recent_work(vec![e.clone()], vec![s.clone()], &hidden).is_empty());
        let cards = project_recent_work(vec![e], vec![s], &HashSet::new());
        assert_eq!(cards[0].primary_kind, "open");
    }

    #[test]
    fn corrupt_file_is_preserved_and_reported() {
        let dir =
            std::env::temp_dir().join(format!("lumicraft-recent-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("recent_open.json");
        std::fs::write(&path, b"{ not valid json").unwrap();
        let store = RecentStore::new();
        store.set_path(path.clone());
        assert_eq!(store.snapshot().unwrap_err(), RecentError::Corrupt);
        assert!(std::fs::read_dir(&dir).unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".corrupt-")
        }));
        assert_eq!(std::fs::read(&path).unwrap(), b"{ not valid json");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
