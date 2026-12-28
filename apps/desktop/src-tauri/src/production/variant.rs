// C26 · 方案目录、另存与切换命令。
use super::*;
use lumicraft_service::VariantRequest;

/// 方案操作后只重发当前会话的只读投影；不能借用 `prod_open` 重建会话，
/// 否则组图激活会被单图入口顶掉。
#[tauri::command]
pub fn prod_variant_receipt(
    state: State<'_, ProdState>,
    path: String,
) -> Result<serde_json::Value, String> {
    let mut out = super::workspace::open_json(&state, std::path::Path::new(&path));
    // 组图会话不能被方案回执降级成单图投影；前端要用同一份清单重建照片栏。
    if let Some(group) = state.service.workspace_snapshot() {
        out["workspace"] = group.wire();
    }
    Ok(out)
}

/// 当前原片的方案目录与当前选中方案。
#[tauri::command]
pub fn prod_variant_list(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let service = &state.service;
    let variants = service.variant_list().map_err(|e| state.fail(e))?;
    let current = service.variant_info();
    Ok(json!({
        "current": current,
        "variants": variants,
        "activationId": service.activation_id(),
        "revision": service.revision(),
    }))
}

/// 从当前确认编辑另存命名方案并切过去。请求身份在前端发令前固定。
#[tauri::command]
pub fn prod_variant_save_as(
    state: State<'_, ProdState>,
    req: VariantRequest,
    source_hdr: Option<bool>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let result = match source_hdr {
        Some(hdr) => state.service.variant_from_hdr_source(req, hdr),
        None => state.service.variant_save_as(req),
    }
    .map_err(|e| state.fail(e))?;
    Ok(json!({
        "variant": result.variant,
        "activationId": result.activation_id,
        "editContext": result.edit_context,
        "revision": result.revision,
    }))
}

/// 切换到同原片下已存方案；目标读档失败时留原指针与原方案。
#[tauri::command]
pub fn prod_variant_switch(
    state: State<'_, ProdState>,
    req: VariantRequest,
) -> Result<serde_json::Value, String> {
    let result = state
        .service
        .variant_switch(req)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "variant": result.variant,
        "activationId": result.activation_id,
        "editContext": result.edit_context,
        "revision": result.revision,
    }))
}

/// V4-06/2.1：最近工作续接指定已保存版本。指定版本走隔离只读查档，
/// 在接纳前核对实际绑定、版本 ID 与适用的修订 token；未首存时按原片正常打开。
#[tauri::command]
pub fn prod_recent_open_variant(
    state: State<'_, ProdState>,
    path: String,
    variant_id: Option<String>,
    revision_token: Option<String>,
    expected_sha256: Option<String>,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    if let Some(id) = variant_id.as_deref().filter(|s| !s.is_empty()) {
        state
            .service
            .open_recent_variant(
                std::path::Path::new(&path),
                id,
                revision_token.as_deref(),
                expected_sha256.as_deref(),
            )
            .map_err(|e| state.fail(e))?;
    } else {
        state
            .service
            .open(std::path::Path::new(&path))
            .map_err(|e| state.fail(e))?;
    }
    Ok(super::workspace::open_json(
        &state,
        std::path::Path::new(&path),
    ))
}

/// 最近一次完整保存列表（异常退出恢复用）。
#[tauri::command]
pub fn prod_recent_saved(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    // 冷启动尚未接档时也要能列出上次保存：直接只读档库文件。
    let entries = if let Some(workspace) = state.workspace_dir() {
        state.service.recent_saved_at(&workspace)
    } else {
        state.service.recent_saved()
    }
    .map_err(|e| state.fail(e))?;
    serde_json::to_value(entries).map_err(|e| e.to_string())
}

/// 从某个历史步骤的画面另存命名版本并切过去。
#[tauri::command]
pub fn prod_variant_from_step(
    state: State<'_, ProdState>,
    req: VariantRequest,
    step_id: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let result = state
        .service
        .variant_from_step(req, &step_id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "variant": result.variant,
        "activationId": result.activation_id,
        "editContext": result.edit_context,
        "revision": result.revision,
    }))
}

/// FIX07/FIX10：导出、同步与确认上下文需要从服务权威状态取完整方案身份。
/// 单图首存后 `variant_info()` 会按档库唯一方案回填；附加激活、照片与原片身份供会话回执接纳。
#[tauri::command]
pub fn prod_variant_identity(state: State<'_, ProdState>) -> serde_json::Value {
    let Some(mut value) = serde_json::to_value(state.service.variant_info()).ok() else {
        return serde_json::Value::Null;
    };
    let Some(object) = value.as_object_mut() else {
        return serde_json::Value::Null;
    };
    object.insert(
        "activationId".to_string(),
        json!(state.service.activation_id()),
    );
    if let Some(workspace) = state.service.workspace_snapshot() {
        object.insert("workspaceId".to_string(), json!(workspace.id));
        if let Some(photo_id) = workspace.current {
            object.insert("photoId".to_string(), json!(photo_id));
        }
    }
    if let Some(info) = state.service.open_info() {
        object.insert("sourceId".to_string(), json!(info.source_id));
    }
    if let Some(binding) = state.service.current_binding() {
        object.insert("sourceSha256".to_string(), json!(binding.sha256));
    }
    value
}
