// C27 · 持久项目与原片重连命令。原生选址由前端 `plugin:dialog|open` 完成，
// 这里只接受已选路径与稳定 ID，不接受展示文本作为权威路径。
use super::workspace::open_json;
use super::*;

/// 当前组的项目默认显示名（目录名／未命名项目）。
#[tauri::command]
pub fn prod_project_default_name(state: State<'_, ProdState>) -> Result<String, String> {
    Ok(state.service.project_default_name())
}

/// 把当前临时组另存为项目。
#[tauri::command]
pub fn prod_project_save(
    state: State<'_, ProdState>,
    display_name: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .save_project(&display_name)
        .map(|wire| {
            json!({
                "workspace": wire.workspace,
                "projectId": wire.project_id,
                "displayName": wire.display_name,
            })
        })
        .map_err(|e| state.fail(e))
}

/// 只读项目列表。
#[tauri::command]
pub fn prod_project_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let projects = state.service.list_projects().map_err(|e| state.fail(e))?;
    let items: Vec<serde_json::Value> = projects
        .into_iter()
        .map(|p| {
            json!({
                "projectId": p.project_id,
                "displayName": p.display_name,
                "memberCount": p.member_count,
                "hasRoot": p.has_root,
                "lastOpened": p.last_opened,
            })
        })
        .collect();
    Ok(json!({ "projects": items }))
}

/// 项目明细（成员、失联原因与定位线索）。
#[tauri::command]
pub fn prod_project_detail(
    state: State<'_, ProdState>,
    project_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let record = state
        .service
        .project_detail(&project_id)
        .map_err(|e| state.fail(e))?;
    let members: Vec<serde_json::Value> = record
        .members
        .iter()
        .map(|m| {
            json!({
                "memberId": m.member_id,
                "ordinal": m.ordinal,
                "displayName": m.display_name,
                "starred": m.starred,
                "hasExpectedSha": m.expected_sha256.is_some(),
                "relativePath": m.rel_path.as_ref().map(|p| p.to_string_lossy().to_string()),
            })
        })
        .collect();
    Ok(json!({
        "projectId": record.project_id,
        "displayName": record.display_name,
        "hasRoot": record.root_path.is_some(),
        "lastMemberId": record.last_member_id,
        "bindingGeneration": record.binding_generation,
        "stateGeneration": record.state_generation,
        "members": members,
    }))
}

/// 从项目列表打开项目：走正式激活与离页守门，由前端先过 `mayLeave`。
#[tauri::command]
pub fn prod_project_open(
    state: State<'_, ProdState>,
    project_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let group = state
        .service
        .open_project(&project_id)
        .map_err(|e| state.fail(e))?;
    let path = state
        .service
        .workspace_path(
            group["workspace"]["workspaceId"].as_str().unwrap_or(""),
            group["workspace"]["currentPhotoId"].as_str().unwrap_or(""),
        )
        .map_err(|e| state.fail(e))?;
    let mut out = open_json(&state, &path);
    out["workspace"] = group["workspace"].clone();
    Ok(out)
}

/// 持久化项目星标与上次位置。
#[tauri::command]
pub fn prod_project_state(
    state: State<'_, ProdState>,
    workspace_id: String,
    expected_generation: u64,
    last_photo_id: Option<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .set_project_state(&workspace_id, expected_generation, last_photo_id.as_deref())
        .map_err(|e| state.fail(e))
}

/// 目录重定位预检：只按相对候选核验，不递归搜索。
#[tauri::command]
pub fn prod_project_relocate_plan(
    state: State<'_, ProdState>,
    project_id: String,
    new_root: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .plan_directory_relocation(&project_id, Path::new(&new_root))
        .map_err(|e| state.fail(e))
}

/// 目录重定位提交。
#[tauri::command]
pub fn prod_project_relocate_commit(
    state: State<'_, ProdState>,
    project_id: String,
    new_root: String,
    member_ids: Vec<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .commit_directory_relocation(&project_id, Path::new(&new_root), &member_ids)
        .map_err(|e| state.fail(e))
}

/// 项目内单张重定位。
#[tauri::command]
pub fn prod_project_relocate_member(
    state: State<'_, ProdState>,
    project_id: String,
    member_id: String,
    new_path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .relocate_member(&project_id, &member_id, Path::new(&new_path))
        .map_err(|e| state.fail(e))
}

/// 列出本机已存编辑的原片旧身份，供无项目重连挑选。
#[tauri::command]
pub fn prod_project_known_sources(
    state: State<'_, ProdState>,
    limit: Option<usize>,
    offset: Option<usize>,
    name_contains: Option<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .known_sources(
            limit.unwrap_or(50),
            offset.unwrap_or(0),
            name_contains.as_deref(),
        )
        .map_err(|e| state.fail(e))
}

/// 无项目旧档重连到已核验的新路径。
#[tauri::command]
pub fn prod_project_reconnect(
    state: State<'_, ProdState>,
    old_sha256: String,
    old_path: String,
    new_path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let old = lumicraft_service::SourceBinding::new(PathBuf::from(&old_path), old_sha256);
    state
        .service
        .reconnect_source(&old, Path::new(&new_path))
        .map_err(|e| state.fail(e))
}

/// 重连后正式打开该单图（前端走同一 `prod_open` 入口，这里不另开一条）。
#[tauri::command]
pub fn prod_project_open_source(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    state
        .service
        .open(Path::new(&path))
        .map_err(|e| state.fail(e))?;
    Ok(open_json(&state, Path::new(&path)))
}
