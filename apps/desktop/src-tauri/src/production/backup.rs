// C29 D5 · 备份与恢复命令：原生文件选择由前端发起，Rust 只收路径并做门位／校验／文件事务。
use super::*;

/// 默认备份文件名（用户可在原生保存面板里改）。
#[tauri::command]
pub fn prod_backup_default_name() -> serde_json::Value {
    use std::time::{SystemTime, UNIX_EPOCH};
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    json!({ "name": format!("lumicraft-backup-{stamp}.lcbackup") })
}

/// 创建备份：目标由前端经原生保存面板选定；应用数据目录内部路径会被服务拒绝。
#[tauri::command]
pub fn prod_backup_create(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let dest = PathBuf::from(&path);
    state
        .service
        .backup_create(&dest)
        .map(|s| serde_json::to_value(s).unwrap_or(serde_json::Value::Null))
        .map_err(|e| state.fail(e))
}

/// 候选预检：只产生展示摘要与一次性票，不切换档库。
#[tauri::command]
pub fn prod_backup_precheck(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let workspace = state
        .workspace_dir()
        .ok_or_else(|| "backup.no_data_dir".to_string())?;
    let candidate = PathBuf::from(&path);
    state
        .service
        .backup_precheck(&candidate, &workspace)
        .map(|s| serde_json::to_value(s).unwrap_or(serde_json::Value::Null))
        .map_err(|e| state.fail(e))
}

/// 确认整库恢复：成功后前端必须退出应用，下次打开从恢复后的档库继续。
#[tauri::command]
pub fn prod_backup_confirm(
    state: State<'_, ProdState>,
    ticket: String,
    digest: String,
) -> Result<serde_json::Value, String> {
    let workspace = state
        .workspace_dir()
        .ok_or_else(|| "backup.no_data_dir".to_string())?;
    state
        .service
        .backup_restore(&ticket, &digest, &workspace)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "restartRequired": true }))
}

/// 取消候选：使票失效并清理私有暂存。
#[tauri::command]
pub fn prod_backup_cancel(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    state.service.backup_cancel();
    Ok(json!({ "cancelled": true }))
}

/// 另存当前修法为 `.lcedit` 单版本副本。
#[tauri::command]
pub fn prod_edit_copy_save(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let summary = state
        .service
        .edit_copy_save(&PathBuf::from(&path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(summary).map_err(|e| e.to_string())
}

/// 预读 `.lcedit` 摘要（只读）。
#[tauri::command]
pub fn prod_edit_copy_inspect(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let summary = state
        .service
        .edit_copy_inspect(&PathBuf::from(&path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(summary).map_err(|e| e.to_string())
}

/// 把 `.lcedit` 作为新版本导入（按文件名分流，不替换已有版本）。
#[tauri::command]
pub fn prod_edit_copy_import(
    state: State<'_, ProdState>,
    path: String,
    name: String,
) -> Result<serde_json::Value, String> {
    let result = state
        .service
        .edit_copy_import(&PathBuf::from(&path), &name)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "variant": result.variant,
        "activationId": result.activation_id,
        "revision": result.revision,
    }))
}

/// 列出本机自动轮换副本。
#[tauri::command]
pub fn prod_auto_backup_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let entries = state
        .service
        .auto_backup_list()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

/// 机会式生成当天自动副本；忙或当天已有则跳过。
#[tauri::command]
pub fn prod_auto_backup_now(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let created = state
        .service
        .auto_backup_maybe()
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::to_value(created).unwrap_or(serde_json::Value::Null))
}

/// V4-03：日常自动副本的最近成功、最近失败与旧副本列表。
#[tauri::command]
pub fn prod_auto_backup_status(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let status = state.service.auto_backup_status();
    let entries = state
        .service
        .auto_backup_list()
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "lastSuccess": status.last_success,
        "lastFailure": status.last_failure,
        "busy": status.busy,
        "entries": entries,
    }))
}
