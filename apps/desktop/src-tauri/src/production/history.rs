// V3-02 · 版本内历史与命名保存点命令。
use super::*;

/// 当前版本的历史与保存点投影。
#[tauri::command]
pub fn prod_history_view(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let view = state.service.history_view().map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|e| e.to_string())
}

/// 在当前步骤建立命名保存点。
#[tauri::command]
pub fn prod_save_point_create(
    state: State<'_, ProdState>,
    name: String,
) -> Result<serde_json::Value, String> {
    state.ensure_archive();
    let point = state
        .service
        .save_point_create(&name)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(point).map_err(|e| e.to_string())
}

/// 删除命名保存点。
#[tauri::command]
pub fn prod_save_point_delete(state: State<'_, ProdState>, point_id: String) -> Result<(), String> {
    state
        .service
        .save_point_delete(&point_id)
        .map_err(|e| state.fail(e))
}

/// 回到某个历史步骤或保存点目标。
#[tauri::command]
pub fn prod_history_goto(
    state: State<'_, ProdState>,
    step_id: String,
) -> Result<serde_json::Value, String> {
    let record = state
        .service
        .history_goto_step(&step_id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "stepId": record.step_id,
        "revision": record.revision,
    }))
}

/// 回收不再被引用的历史步骤，返回删除数。
#[tauri::command]
pub fn prod_history_gc(state: State<'_, ProdState>) -> Result<usize, String> {
    state.service.history_gc().map_err(|e| state.fail(e))
}

/// 只读预览某一步的文档，不移动历史位置。
#[tauri::command]
pub fn prod_history_preview(
    state: State<'_, ProdState>,
    step_id: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .history_preview_step(&step_id)
        .map_err(|e| state.fail(e))
}
