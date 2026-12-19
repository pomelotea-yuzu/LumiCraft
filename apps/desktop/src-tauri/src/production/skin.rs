// C15 · 人像精修命令：候选只在内存叠加，确认与后续编辑都走服务事务。
use super::*;

use lumicraft_core::{SkinParams, SkinSlot, SkinSpot, SkinStroke};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinConfirmReq {
    pub params: SkinParams,
    #[serde(default)]
    pub strokes: Vec<SkinStroke>,
    #[serde(default)]
    pub spots: Vec<SkinSpot>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinEditReq {
    pub slot: SkinSlot,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinToggleReq {
    #[serde(default)]
    pub activation: Option<u64>,
}

#[tauri::command]
pub fn prod_skin_detect(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let detection = state
        .service
        .request_skin_candidates()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(detection).map_err(|e| e.to_string())
}

/// V3-14/2.6：按指定人物对象 ID 求皮肤候选（逐人分区用）。
#[tauri::command]
pub fn prod_skin_detect_for(
    state: State<'_, ProdState>,
    person_id: String,
) -> Result<serde_json::Value, String> {
    let detection = state
        .service
        .request_skin_candidates_for(&person_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(detection).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_skin_confirm(
    state: State<'_, ProdState>,
    req: SkinConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .confirm_skin(req.params, req.strokes, req.spots)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "object_id": confirmed.object_id,
        "revision": confirmed.revision,
        "document": document_json(&confirmed.document),
        "renderGeneration": state.service.render_generation(),
    }))
}

#[tauri::command]
pub fn prod_skin_edit(
    state: State<'_, ProdState>,
    req: SkinEditReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .apply_skin_slot(req.slot)
        .map_err(|e| state.fail(e))?;
    Ok(skin_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_skin_disable(
    state: State<'_, ProdState>,
    req: SkinToggleReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state.service.disable_skin().map_err(|e| state.fail(e))?;
    Ok(skin_edit_json(&state, &outcome))
}

fn skin_edit_json(state: &ProdState, outcome: &CommitOutcome) -> serde_json::Value {
    let (CommitOutcome::Committed { document, .. } | CommitOutcome::Unchanged { document, .. }) =
        outcome;
    json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    })
}

/// V3-14/2.6：把当前皮肤候选写成独立 auto_skin 范围对象（逐人蒙版用）。
#[tauri::command]
pub fn prod_skin_range(
    state: State<'_, ProdState>,
    seen: String,
    req: SkinToggleReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .confirm_skin_range_seen(None, Some(&seen))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(confirmed).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_skin_capabilities() -> serde_json::Value {
    json!({
        "provider": lumicraft_service::skin::vision_version(),
        "available": lumicraft_service::skin::vision_available(),
    })
}
