// C17 · 本地美妆命令：候选只在内存，确认与强度修改都走服务事务。
use super::*;

use lumicraft_core::{MakeupParams, MakeupSlot};
use lumicraft_service::GestureToken;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MakeupConfirmReq {
    pub params: MakeupParams,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MakeupEditReq {
    pub slot: MakeupSlot,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MakeupToggleReq {
    #[serde(default)]
    pub activation: Option<u64>,
}

#[tauri::command]
pub fn prod_makeup_detect(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let detection = state
        .service
        .request_makeup_candidates()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(detection).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_makeup_confirm(
    state: State<'_, ProdState>,
    req: MakeupConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .confirm_makeup(req.params)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "object_id": confirmed.object_id,
        "revision": confirmed.revision,
        "document": document_json(&confirmed.document),
        "renderGeneration": state.service.render_generation(),
    }))
}

#[tauri::command]
pub fn prod_makeup_edit(
    state: State<'_, ProdState>,
    req: MakeupEditReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .apply_makeup_slot(req.slot)
        .map_err(|e| state.fail(e))?;
    Ok(edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_makeup_disable(
    state: State<'_, ProdState>,
    req: MakeupToggleReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state.service.disable_makeup().map_err(|e| state.fail(e))?;
    Ok(edit_json(&state, &outcome))
}

fn edit_json(state: &ProdState, outcome: &CommitOutcome) -> serde_json::Value {
    let (CommitOutcome::Committed { document, .. } | CommitOutcome::Unchanged { document, .. }) =
        outcome;
    json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MakeupGestureReq {
    pub token: GestureToken,
    pub slot: Option<MakeupSlot>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[tauri::command]
pub fn prod_makeup_gesture_begin(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let token = state
        .service
        .begin_makeup_gesture()
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "session": token.session, "gesture": token.gesture }))
}

#[tauri::command]
pub fn prod_makeup_gesture_draft(
    state: State<'_, ProdState>,
    req: MakeupGestureReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    if let Some(slot) = req.slot {
        state
            .service
            .draft_makeup(req.token, slot)
            .map_err(|e| state.fail(e))?;
    }
    Ok(json!({ "draft": "makeup" }))
}

#[tauri::command]
pub fn prod_makeup_gesture_commit(
    state: State<'_, ProdState>,
    req: MakeupGestureReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .commit_makeup_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_makeup_gesture_cancel(
    state: State<'_, ProdState>,
    req: MakeupGestureReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .cancel_makeup_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "cancelled" }))
}

#[tauri::command]
pub fn prod_makeup_capabilities() -> serde_json::Value {
    json!({
        "provider": lumicraft_service::makeup::vision_version(),
        "available": lumicraft_service::makeup::vision_available(),
    })
}
