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
    serde_json::to_value(confirmed).map_err(|e| e.to_string())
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
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
    }))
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
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
    }))
}

#[tauri::command]
pub fn prod_skin_capabilities() -> serde_json::Value {
    json!({
        "provider": lumicraft_service::skin::vision_version(),
        "available": lumicraft_service::skin::vision_available(),
    })
}
