// C28 · 离线辅助选片命令：只传工作区身份、递增意图号与视图/页票，不上传路径。
// Start 在 invoke 前由 WebView 分配意图号；Stop 指向原意图，可在回票前撤销。
use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingStartReq {
    pub workspace_id: String,
    pub binding_generation: u64,
    pub intent: u64,
    #[serde(default)]
    pub refresh: bool,
    /// V3-13/2.1：按当前查询的有序成员 ID 冻结范围；空表示整个工作区。
    #[serde(default)]
    pub member_ids: Vec<String>,
    /// V3-13/3.4：本次启用的检查项；缺省全开。
    #[serde(default)]
    pub checks: lumicraft_service::culling::rules::CheckOptions,
    /// V3-13/3.2：只补失败项并复用上轮特征。
    #[serde(default)]
    pub retry_failed: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingViewReq {
    pub run_id: u64,
    pub view_epoch: u64,
    pub result_revision: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingAckReq {
    pub page_token: u64,
}

/// V3-13/3.3：按可见成员取页的请求。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingPageVisibleReq {
    pub run_id: u64,
    pub view_epoch: u64,
    pub result_revision: u64,
    #[serde(default)]
    pub visible_ids: Vec<String>,
    #[serde(default)]
    pub offset: usize,
}

/// 分配一个作用域明确的意图号（WebView 在发出 Start/重查前调用）。
#[tauri::command]
pub fn prod_culling_alloc_intent(state: State<'_, ProdState>) -> serde_json::Value {
    let intent = state.service.culling_alloc_intent();
    json!({ "intent": intent })
}

/// 显式检查当前组图；冻结范围后**立即回票**，逐张分析交给门外后台作业（D1）。
/// 状态与停止不等后台结果，故命令是 async 且用 spawn_blocking 跑重工作。
#[tauri::command]
pub async fn prod_culling_start(
    state: State<'_, ProdState>,
    req: CullingStartReq,
) -> Result<serde_json::Value, String> {
    let start = lumicraft_service::culling_flow::CullingStart {
        workspace_id: req.workspace_id,
        binding_generation: req.binding_generation,
        intent: req.intent,
        refresh: req.refresh,
        member_ids: req.member_ids,
        checks: req.checks,
        retry_failed: req.retry_failed,
    };
    let (accepted, group, cancel) = state
        .service
        .culling_accept(&start)
        .map_err(|e| state.fail(e))?;
    if !accepted.already_running {
        // 后台作业：不阻塞回票；取消状态由共享句柄携带，停止命令随时可置位。
        let service = Arc::clone(&state.service);
        let run_id = accepted.run_id;
        let checks = accepted.checks;
        let retry_failed = accepted.retry_failed;
        tauri::async_runtime::spawn_blocking(move || {
            service.culling_execute(run_id, &group, &cancel, checks, retry_failed);
        });
    }
    serde_json::to_value(serde_json::json!({
        "runId": accepted.run_id,
        "intent": accepted.intent,
        "alreadyRunning": accepted.already_running,
    }))
    .map_err(|e| e.to_string())
}

/// 小摘要轮询：阶段、计数、组级能力、版本；不打开投影门、不发结果页。
#[tauri::command]
pub fn prod_culling_status(state: State<'_, ProdState>) -> serde_json::Value {
    match state.service.culling_status() {
        Some(s) => serde_json::to_value(&s).unwrap_or_else(|_| json!({})),
        None => json!({ "idle": true }),
    }
}

/// 按原意图停止（回票前也可撤销）。
#[tauri::command]
pub fn prod_culling_cancel(state: State<'_, ProdState>, intent: u64) -> serde_json::Value {
    let changed = state.service.culling_stop(intent);
    json!({ "stopped": changed })
}

/// 恢复可见时登记一个新视图：分配新 viewEpoch 并先关投影门。
/// 返回带权威结果版本的视图；WebView 复验后用它 authorize。
#[tauri::command]
pub fn prod_culling_view(state: State<'_, ProdState>, req: CullingViewReq) -> serde_json::Value {
    // 每次呈现都分配新 epoch（关闭旧投影门），权威版本从服务状态取。
    let _ = (req.view_epoch, req.result_revision);
    match state.service.culling_begin_view(req.run_id) {
        Some(view) => serde_json::to_value(&view).unwrap_or_else(|_| json!({})),
        None => json!({ "stale": true }),
    }
}

/// 复验回执：绑定视图与结果版本才打开投影门（迟到的 V1 不能填 V2）。
#[tauri::command]
pub fn prod_culling_authorize(
    state: State<'_, ProdState>,
    req: CullingViewReq,
) -> serde_json::Value {
    use lumicraft_service::culling::state::CullingView as ServiceView;
    let view = ServiceView {
        run_id: req.run_id,
        view_epoch: req.view_epoch,
        result_revision: req.result_revision,
    };
    // 复验回执按 D1 携带 run/视图/结果版本，供前端核对"迟到的 V1 不填 V2"。
    json!({
        "authorized": state.service.culling_authorize_view(&view),
        "runId": view.run_id,
        "viewEpoch": view.view_epoch,
        "resultRevision": view.result_revision,
    })
}

/// 按有效视图取一页（单在途），WebView 收包后 ACK。
#[tauri::command]
pub fn prod_culling_page(state: State<'_, ProdState>, req: CullingViewReq) -> serde_json::Value {
    use lumicraft_service::culling::state::CullingView as ServiceView;
    let view = ServiceView {
        run_id: req.run_id,
        view_epoch: req.view_epoch,
        result_revision: req.result_revision,
    };
    match state.service.culling_page(&view, 32) {
        Some(page) => serde_json::to_value(&page).unwrap_or_else(|_| json!({})),
        None => json!({ "stale": true }),
    }
}

/// V3-13/3.3：按当前可见成员 ID 分批取页（跳过被筛选隐藏的成员）。
#[tauri::command]
pub fn prod_culling_page_visible(
    state: State<'_, ProdState>,
    req: CullingPageVisibleReq,
) -> serde_json::Value {
    use lumicraft_service::culling::state::CullingView as ServiceView;
    let view = ServiceView {
        run_id: req.run_id,
        view_epoch: req.view_epoch,
        result_revision: req.result_revision,
    };
    match state
        .service
        .culling_page_visible(&view, &req.visible_ids, req.offset, 32)
    {
        Some(page) => serde_json::to_value(&page).unwrap_or_else(|_| json!({})),
        None => json!({ "stale": true }),
    }
}

#[tauri::command]
pub async fn prod_culling_revalidate(
    state: State<'_, ProdState>,
    run_id: u64,
    visible_ids: Vec<String>,
) -> Result<bool, String> {
    let service = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || {
        service.culling_revalidate_visible(run_id, &visible_ids)
    })
    .await
    .map_err(|e| e.to_string())
}

/// 按原票 ACK 一页（采用或丢弃都已实际收取）。
#[tauri::command]
pub fn prod_culling_page_ack(state: State<'_, ProdState>, req: CullingAckReq) -> serde_json::Value {
    json!({ "released": state.service.culling_ack_page(req.page_token) })
}

/// 组级能力（闭眼供应者是否可用、规则与输入版本）。
#[tauri::command]
pub fn prod_culling_capabilities(_state: State<'_, ProdState>) -> serde_json::Value {
    // 与视图无关；从服务读同一份能力口径。
    _state.service.culling_capabilities()
}

// ---- V3-13 · 本机模型 ----

/// 本机能力目录不联网，模型加载探测放在后台。
#[tauri::command]
pub async fn prod_local_model_catalog(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let service = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || service.local_model_catalog())
        .await
        .map_err(|e| e.to_string())
}

/// 启动或复用一次已明确发起的模型准备。
#[tauri::command]
pub async fn prod_local_model_prepare(
    state: State<'_, ProdState>,
    resource_id: String,
    version: String,
    package: Option<PathBuf>,
) -> Result<serde_json::Value, String> {
    let service = Arc::clone(&state.service);
    let (task, start) =
        tauri::async_runtime::spawn_blocking(move || service.model_begin(&resource_id, &version))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| state.fail(e))?;
    if start {
        let service = Arc::clone(&state.service);
        let id = task.id;
        tauri::async_runtime::spawn_blocking(move || service.model_execute(id, package));
    }
    Ok(json!(task))
}

#[tauri::command]
pub fn prod_local_model_status(state: State<'_, ProdState>) -> serde_json::Value {
    json!(state.service.model_task())
}

#[tauri::command]
pub fn prod_local_model_stop(state: State<'_, ProdState>, id: u64) {
    state.service.model_stop(id);
}

/// 移除一个下载副本（占用中拒绝，返回原因）。
#[tauri::command]
pub fn prod_local_model_remove(
    state: State<'_, ProdState>,
    resource_id: String,
    version: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .model_remove(&resource_id, &version)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "resourceId": resource_id, "version": version, "removed": true }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingReviewReq {
    workspace_id: String,
    binding_generation: u64,
    run_id: Option<u64>,
    photo_id: String,
    region: Option<[f64; 4]>,
}

#[tauri::command]
pub async fn prod_culling_review(
    state: State<'_, ProdState>,
    req: CullingReviewReq,
) -> Result<tauri::ipc::Response, String> {
    let service = Arc::clone(&state.service);
    let (mut png, binding) = tauri::async_runtime::spawn_blocking(move || {
        service.culling_review_frame(
            &req.workspace_id,
            req.binding_generation,
            req.run_id,
            &req.photo_id,
            req.region,
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| state.fail(e))?;
    // 摘要是所读 PNG 前的固定长度 ASCII 字段，不回传私有路径。
    let mut reply = binding.sha256.into_bytes();
    reply.append(&mut png);
    Ok(tauri::ipc::Response::new(reply))
}

/// V4-07/2.2：无活动修图会话的浏览比较只读备图。
/// 回包为 `[4B JSON 长度 LE][JSON 元信息][PNG]`，逐格报告来源、有效尺寸、取样区与受限原因。
#[tauri::command]
pub async fn prod_curation_compare_frame(
    state: State<'_, ProdState>,
    req: lumicraft_service::BrowseCompareFrameReq,
) -> Result<tauri::ipc::Response, String> {
    let service = Arc::clone(&state.service);
    let (meta, mut png) =
        tauri::async_runtime::spawn_blocking(move || service.compare_browse_frame(&req))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| state.fail(e))?;
    let json = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
    let len = u32::try_from(json.len()).map_err(|e| e.to_string())?;
    let mut reply = Vec::with_capacity(4 + json.len() + png.len());
    reply.extend_from_slice(&len.to_le_bytes());
    reply.extend_from_slice(&json);
    reply.append(&mut png);
    Ok(tauri::ipc::Response::new(reply))
}
