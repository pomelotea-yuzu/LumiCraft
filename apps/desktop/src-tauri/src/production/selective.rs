// V4-22 · 选择性恢复命令：候选打开／关闭只核对并持有私有暂存，不改变当前档库。
use super::*;

/// 打开一份选择性恢复候选（目录包或旧 `.lcbackup` 单文件），返回已核对身份的候选视图。
#[tauri::command]
pub fn prod_selective_restore_open(
    state: State<'_, ProdState>,
    path: String,
    kind: Option<String>,
) -> Result<serde_json::Value, String> {
    let view = state
        .service
        .selective_restore_open(&PathBuf::from(&path), kind.as_deref().unwrap_or("auto"))
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(view).map_err(|_| "selective.serialize".to_string())
}

/// 关闭当前选择性恢复候选并释放其私有暂存；带 `candidateId` 时只关闭仍为当前的那个。
#[tauri::command]
pub fn prod_selective_restore_close(
    state: State<'_, ProdState>,
    candidate_id: Option<String>,
) -> Result<serde_json::Value, String> {
    state
        .service
        .selective_restore_close(candidate_id.as_deref());
    Ok(json!({ "closed": true, "candidateId": candidate_id }))
}

/// 列出当前候选的照片方案与排版作品（备份时间、照片总数、修订），支持按名称查找与分页。
#[tauri::command]
pub fn prod_selective_restore_catalog(
    state: State<'_, ProdState>,
    candidate_id: Option<String>,
    query: Option<String>,
    offset: Option<usize>,
    limit: Option<usize>,
) -> Result<serde_json::Value, String> {
    let page = state
        .service
        .selective_restore_catalog(
            candidate_id.as_deref(),
            query.as_deref().unwrap_or(""),
            offset.unwrap_or(0),
            limit.unwrap_or(0),
        )
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(page).map_err(|_| "selective.serialize".to_string())
}

/// 用备份内选中修订生成按需预览小图；回包为 `[4B JSON 长度 LE][JSON 元数据][PNG]`。
#[tauri::command]
pub async fn prod_selective_restore_preview(
    state: State<'_, ProdState>,
    req: lumicraft_service::backup::selective::SelectivePreviewReq,
) -> Result<tauri::ipc::Response, String> {
    let service = Arc::clone(&state.service);
    let (meta, png) =
        tauri::async_runtime::spawn_blocking(move || service.selective_restore_preview(&req))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| state.fail(e))?;
    let json = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
    let len = u32::try_from(json.len()).map_err(|e| e.to_string())?;
    let mut reply = Vec::with_capacity(4 + json.len() + png.len());
    reply.extend_from_slice(&len.to_le_bytes());
    reply.extend_from_slice(&json);
    reply.extend_from_slice(&png);
    Ok(tauri::ipc::Response::new(reply))
}

/// 比较目标档库并生成冲突、落点与编辑差异计划；不写目标档库或受管资源。
#[tauri::command]
pub fn prod_selective_restore_plan(
    state: State<'_, ProdState>,
    req: lumicraft_service::backup::selective::SelectivePlanReq,
) -> Result<serde_json::Value, String> {
    let plan = state
        .service
        .selective_restore_plan(&req)
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(plan).map_err(|_| "selective.serialize".to_string())
}

/// 提交已生成计划并执行选择性恢复（只提交计划标识，服务重新核对）。
#[tauri::command]
pub fn prod_selective_restore_confirm(
    state: State<'_, ProdState>,
    req: lumicraft_service::backup::selective::SelectiveConfirmReq,
) -> Result<serde_json::Value, String> {
    let result = state
        .service
        .selective_restore_confirm(&req)
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(result).map_err(|_| "selective.serialize".to_string())
}

/// 查询档库内全部选择性恢复回执（重开后可查看）。
#[tauri::command]
pub fn prod_selective_restore_results(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let results = state
        .service
        .selective_restore_results()
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(results).map_err(|_| "selective.serialize".to_string())
}

/// 按目标 ID 打开恢复结果中的照片方案或排版作品。
#[tauri::command]
pub fn prod_selective_restore_open_result(
    state: State<'_, ProdState>,
    req: lumicraft_service::backup::selective::SelectiveOpenResultReq,
) -> Result<serde_json::Value, String> {
    let result = state
        .service
        .selective_restore_open_result(&req)
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(result).map_err(|_| "selective.serialize".to_string())
}
