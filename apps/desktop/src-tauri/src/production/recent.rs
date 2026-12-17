// V3-05/4.1 · 「最近使用」轻量列表：只存打开成功的文件夹/单片入口与少量恢复信息。
// 不进档库、不碰编辑记录；移除一条只删入口，不影响原片、标记与编辑。
// 文件用原子替换写，损坏或缺失时按空列表处理，不阻塞主流程。

use super::*;

const RECENT_FILE: &str = "recent_open.json";
const RECENT_LIMIT: usize = 20;

/// 一条最近使用入口。`kind` 取 "folder" / "single"。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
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
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct RecentFile {
    #[serde(default)]
    entries: Vec<RecentEntry>,
}

/// 纯逻辑：按路径去重 upsert，最新在前，截断到上限。供单测钉住语义。
fn upsert_recent(entries: &mut Vec<RecentEntry>, entry: RecentEntry, limit: usize) {
    entries.retain(|e| e.path != entry.path);
    entries.insert(0, entry);
    if entries.len() > limit {
        entries.truncate(limit);
    }
}

fn path_of(state: &ProdState) -> Option<PathBuf> {
    state.app_data_dir().map(|d| d.join(RECENT_FILE))
}

fn load(path: &Path) -> Vec<RecentEntry> {
    std::fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<RecentFile>(&bytes).ok())
        .map(|f| f.entries)
        .unwrap_or_default()
}

fn store(path: &Path, entries: &[RecentEntry]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = serde_json::to_vec(&RecentFile {
        entries: entries.to_vec(),
    })
    .map_err(|e| e.to_string())?;
    // 同一目录内的临时文件 + rename：原子替换，读到旧或新，不会读到半份。
    let tmp = path.with_extension("recent.tmp");
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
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
    let file = path_of(&state).ok_or_else(|| "recent.no_data_dir".to_string())?;
    let mut entries = load(&file);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    upsert_recent(
        &mut entries,
        RecentEntry {
            path: path.clone(),
            kind: if kind == "single" { "single" } else { "folder" }.to_string(),
            name,
            last_photo_id: last_photo_id.unwrap_or_default(),
            opened_at: now,
            members: members.unwrap_or_default(),
        },
        RECENT_LIMIT,
    );
    store(&file, &entries)?;
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

/// V3-05/4.2：确认重连后把最近使用入口改指向新目录，并按新位置重取成员指纹。
/// 只更新引用与恢复信息；编辑、标记、配对与修图历史一律不动。
#[tauri::command]
pub fn prod_recent_relink(
    state: State<'_, ProdState>,
    old_path: String,
    new_path: String,
) -> Result<serde_json::Value, String> {
    let file = path_of(&state).ok_or_else(|| "recent.no_data_dir".to_string())?;
    let mut entries = load(&file);
    let Some(entry) = entries.iter_mut().find(|e| e.path == old_path) else {
        return Err("recent.entry_missing".to_string());
    };
    // 重新取新目录指纹（校验新根真实可读；失败则整次不改入口）。
    let fingerprint = super::folder_reconnect::fingerprint(&new_path)?;
    entry.path = new_path.clone();
    entry.name = std::path::Path::new(&new_path)
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or(new_path.clone());
    entry.members = fingerprint;
    store(&file, &entries)?;
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

/// 列出最近使用（最新在前）。数据目录缺失或文件损坏时返回空列表。
#[tauri::command]
pub fn prod_recent_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let entries = path_of(&state).map_or_else(Vec::new, |p| load(&p));
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

/// 移除一条最近使用入口（只删引用）。
#[tauri::command]
pub fn prod_recent_remove(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let file = path_of(&state).ok_or_else(|| "recent.no_data_dir".to_string())?;
    let mut entries = load(&file);
    entries.retain(|e| e.path != path);
    store(&file, &entries)?;
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(path: &str, at: u64) -> RecentEntry {
        RecentEntry {
            path: path.into(),
            kind: "folder".into(),
            name: path.rsplit('/').next().unwrap_or(path).into(),
            last_photo_id: String::new(),
            opened_at: at,
            members: Vec::new(),
        }
    }

    #[test]
    fn upsert_dedupes_by_path_and_puts_latest_first() {
        let mut list = vec![entry("/a", 1), entry("/b", 2)];
        upsert_recent(&mut list, entry("/a", 3), 20);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].path, "/a");
        assert_eq!(list[0].opened_at, 3);
    }

    #[test]
    fn upsert_trims_to_limit() {
        let mut list: Vec<RecentEntry> = (0..25).map(|i| entry(&format!("/p{i}"), i)).collect();
        upsert_recent(&mut list, entry("/new", 99), 20);
        assert_eq!(list.len(), 20);
        assert_eq!(list[0].path, "/new");
    }
}
