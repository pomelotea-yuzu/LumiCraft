//! C13 · 本地 LUT 的桌面命令：只做参数传递与错误呈现，成像与归属全在服务层。

use std::path::PathBuf;

use lumicraft_core::LocalLutRef;
use lumicraft_service::LutQuery;
use serde::Deserialize;
use serde_json::json;
use tauri::State;

use super::ProdState;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutImportReq {
    pub path: String,
    pub name: String,
}

/// V4-13：布局重连只需来源路径，由服务按当前文档引用核对内容。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutReconnectReq {
    pub path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutListReq {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub offset: usize,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutRebindReq {
    pub asset_id: String,
    pub path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutTrialReq {
    pub intent: u64,
    pub candidate: u64,
    pub token: u64,
    pub digest: String,
    pub interpretation: String,
    pub strength: u8,
    pub activation: Option<u64>,
    pub edit_context: Option<u64>,
    pub base_revision: Option<u64>,
    /// 末次强度更新在途时沿同一 token 继续；新试用为 false。
    #[serde(default)]
    pub continue_trial: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutApplyReq {
    pub intent: u64,
    pub token: u64,
    pub candidate: u64,
    pub activation: Option<u64>,
    pub edit_context: Option<u64>,
    pub base_revision: Option<u64>,
}

fn error(state: &ProdState, e: lumicraft_service::ServiceError) -> String {
    state.fail(e)
}

/// 从用户选择的单个文件导入到应用私有对象根；来源路径不入库。
#[tauri::command]
pub fn prod_lut_import(
    state: State<'_, ProdState>,
    req: LutImportReq,
) -> Result<serde_json::Value, String> {
    let library = state
        .service
        .lut_library()
        .ok_or_else(|| state.fail(lumicraft_service::ServiceError::Fault("lut.unavailable")))?;
    let imported = library
        .import(&PathBuf::from(&req.path), &req.name)
        .map_err(|e| error(&state, e))?;
    Ok(json!({
        "assetId": imported.asset.asset_id,
        "name": imported.asset.name,
        "digest": imported.asset.content_sha256,
        "shortDigest": imported.short_digest,
        "interpretation": imported.asset.interpretation,
        "sizeBytes": imported.asset.size_bytes,
    }))
}

/// 按名称分页浏览索引；只查元数据，不解析表。
#[tauri::command]
pub fn prod_lut_list(
    state: State<'_, ProdState>,
    req: LutListReq,
) -> Result<serde_json::Value, String> {
    let library = state
        .service
        .lut_library()
        .ok_or_else(|| state.fail(lumicraft_service::ServiceError::Fault("lut.unavailable")))?;
    let entries = library
        .list(&LutQuery {
            name_contains: req.query,
            offset: req.offset,
        })
        .map_err(|e| error(&state, e))?;
    Ok(json!({ "entries": entries.iter().map(|entry| json!({
        "assetId": entry.asset_id,
        "name": entry.name,
        "digest": entry.digest,
        "interpretation": entry.interpretation,
        "shortDigest": entry.short_digest,
        "sizeBytes": entry.size_bytes,
        "available": entry.available,
    })).collect::<Vec<_>>() }))
}

/// 失联条目的显式等价重绑；不推进修订，也不改成像身份。
#[tauri::command]
pub fn prod_lut_rebind(
    state: State<'_, ProdState>,
    req: LutRebindReq,
) -> Result<serde_json::Value, String> {
    let library = state
        .service
        .lut_library()
        .ok_or_else(|| state.fail(lumicraft_service::ServiceError::Fault("lut.unavailable")))?;
    let rebound = library
        .rebind(&req.asset_id, &PathBuf::from(&req.path))
        .map_err(|e| error(&state, e))?;
    // V3-09：重连成功后清除"无 LUT 恢复预览"标注，下次按原解释与强度刷新出片。
    state.service.clear_lut_recovery();
    Ok(json!({
        "assetId": rebound.asset.asset_id,
        "digest": rebound.asset.content_sha256,
        "shortDigest": rebound.short_digest,
        "available": true,
    }))
}

/// V3-09：查询本次激活是否处于 LUT 失联恢复态（画布据此明确标注未应用 LUT）。
#[tauri::command]
pub fn prod_lut_recovery_status(state: State<'_, ProdState>) -> serde_json::Value {
    json!({ "recovery": state.service.is_lut_recovery() })
}

/// V3-09：按文档摘要重连 LUT（索引缺失也可重建）；误选其它表不改原引用。
#[tauri::command]
pub fn prod_lut_reconnect(
    state: State<'_, ProdState>,
    req: LutReconnectReq,
) -> Result<serde_json::Value, String> {
    let imported = state
        .service
        .reconnect_lut_from_path(std::path::Path::new(&req.path))
        .map_err(|e| error(&state, e))?;
    Ok(json!({
        "assetId": imported.asset.asset_id,
        "digest": imported.asset.content_sha256,
        "shortDigest": imported.short_digest,
        "available": true,
    }))
}

fn lut_ack_json(ack: &lumicraft_service::LutTrialAck) -> serde_json::Value {
    json!({
        "token": ack.token,
        "intent": ack.intent,
        "candidate": ack.candidate,
        "activationId": ack.activation_id,
        "editContext": ack.edit_context,
        "baseRevision": ack.base_revision,
        "renderGeneration": ack.render_generation,
    })
}

/// 开始／更新／取消 LUT 试用。取消或移除用零强度槽显式表达，不读坏表。
#[tauri::command]
pub fn prod_lut_trial(
    state: State<'_, ProdState>,
    req: LutTrialReq,
) -> Result<serde_json::Value, String> {
    let reference = LocalLutRef::new(req.digest, req.interpretation, req.strength)
        .map_err(|e| state.fail(lumicraft_service::ServiceError::Lut(e)))?;
    let ack = state
        .service
        .lut_trial_begin(
            req.intent,
            req.candidate,
            req.token,
            &reference,
            req.activation,
            req.edit_context,
            req.base_revision,
            req.continue_trial,
        )
        .map_err(|e| error(&state, e))?;
    Ok(lut_ack_json(&ack))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutRemoveReq {
    pub intent: u64,
    pub activation: Option<u64>,
    pub edit_context: Option<u64>,
    pub base_revision: Option<u64>,
}

/// 取消试用：候选作废，确认值不变。
#[tauri::command]
pub fn prod_lut_trial_cancel(
    state: State<'_, ProdState>,
    req: LutRemoveReq,
) -> Result<serde_json::Value, String> {
    let ack = state
        .service
        .lut_trial_cancel(req.intent, req.activation, req.edit_context)
        .map_err(|e| error(&state, e))?;
    Ok(lut_ack_json(&ack))
}

/// 明确移除：用空补丁走账本确认，撤销可恢复；不需要资源存在。
#[tauri::command]
pub fn prod_lut_remove(
    state: State<'_, ProdState>,
    req: LutRemoveReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .remove_local_lut(
            req.intent,
            req.activation,
            req.edit_context,
            req.base_revision,
        )
        .map_err(|e| error(&state, e))?;
    Ok(json!({ "revision": outcome.revision(), "changed": outcome.changed() }))
}

/// 明确应用 LUT 试用；旧候选与迟到回执不能确认。
#[tauri::command]
pub fn prod_lut_apply(
    state: State<'_, ProdState>,
    req: LutApplyReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .lut_trial_apply(
            req.intent,
            req.token,
            req.candidate,
            req.activation,
            req.edit_context,
            req.base_revision,
        )
        .map_err(|e| error(&state, e))?;
    Ok(json!({ "revision": outcome.revision(), "changed": outcome.changed() }))
}

// ── V4-13：有序 LUT 栈命令 ──────────────────────────────────────────────────

fn stack_edit_json(
    state: &ProdState,
    outcome: &lumicraft_service::CommitOutcome,
) -> serde_json::Value {
    json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "renderGeneration": state.service.render_generation(),
    })
}

#[tauri::command]
pub fn prod_lut_stack_view(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let view = state
        .service
        .lut_stack_view()
        .map_err(|e| error(&state, e))?;
    serde_json::to_value(&view)
        .map_err(|_| state.fail(lumicraft_service::ServiceError::Fault("lut.stack.wire")))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutStackSetReq {
    #[serde(default)]
    pub stack: Option<lumicraft_core::LutStackSegment>,
}

#[tauri::command]
pub fn prod_lut_stack_set(
    state: State<'_, ProdState>,
    req: LutStackSetReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .set_lut_stack(req.stack)
        .map_err(|e| error(&state, e))?;
    Ok(stack_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_lut_stack_gesture_begin(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let token = state
        .service
        .begin_lut_stack_gesture()
        .map_err(|e| error(&state, e))?;
    Ok(json!({ "session": token.session, "gesture": token.gesture }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutStackGestureReq {
    pub token: lumicraft_service::GestureToken,
    #[serde(default)]
    pub stack: Option<lumicraft_core::LutStackSegment>,
}

#[tauri::command]
pub fn prod_lut_stack_gesture_draft(
    state: State<'_, ProdState>,
    req: LutStackGestureReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .draft_lut_stack(req.token, req.stack)
        .map_err(|e| error(&state, e))?;
    Ok(json!({ "draft": "lutStack" }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutStackTokenReq {
    pub token: lumicraft_service::GestureToken,
}

#[tauri::command]
pub fn prod_lut_stack_gesture_commit(
    state: State<'_, ProdState>,
    req: LutStackTokenReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .commit_lut_stack_gesture(req.token)
        .map_err(|e| error(&state, e))?;
    Ok(stack_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_lut_stack_gesture_cancel(
    state: State<'_, ProdState>,
    req: LutStackTokenReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .cancel_lut_stack_gesture(req.token)
        .map_err(|e| error(&state, e))?;
    Ok(json!({ "cancelled": true }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LutStackTrialReq {
    pub intent: u64,
    pub candidate: u64,
    pub token: u64,
    pub digest: String,
    pub interpretation: String,
    pub strength: u8,
    /// `append`（加入末尾）或 `replace`（换表，需 `entryId`）。
    pub action: String,
    #[serde(default)]
    pub entry_id: Option<u32>,
    pub activation: Option<u64>,
    pub edit_context: Option<u64>,
    pub base_revision: Option<u64>,
    #[serde(default)]
    pub continue_trial: bool,
}

#[tauri::command]
pub fn prod_lut_stack_trial(
    state: State<'_, ProdState>,
    req: LutStackTrialReq,
) -> Result<serde_json::Value, String> {
    let ack = state
        .service
        .lut_stack_trial_begin(
            req.intent,
            req.candidate,
            req.token,
            &req.digest,
            &req.interpretation,
            req.strength,
            &req.action,
            req.entry_id,
            req.activation,
            req.edit_context,
            req.base_revision,
            req.continue_trial,
        )
        .map_err(|e| error(&state, e))?;
    Ok(lut_ack_json(&ack))
}

#[tauri::command]
pub fn prod_lut_stack_trial_apply(
    state: State<'_, ProdState>,
    req: LutApplyReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .lut_stack_trial_apply(
            req.intent,
            req.token,
            req.candidate,
            req.activation,
            req.edit_context,
            req.base_revision,
        )
        .map_err(|e| error(&state, e))?;
    Ok(stack_edit_json(&state, &outcome))
}
