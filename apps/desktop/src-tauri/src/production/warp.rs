// C16 · 形变命令：候选只在内存指代，确认与后续编辑都走服务事务。
use super::*;

use lumicraft_core::{WARP_FEATURE_COUNT, WarpSlot};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpConfirmReq {
    pub enabled: bool,
    #[serde(default)]
    pub controls: Vec<f64>,
    pub activation: u64,
    pub revision: u64,
    pub handle: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpEditReq {
    pub slot: WarpSlot,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WarpToggleReq {
    #[serde(default)]
    pub activation: Option<u64>,
}

#[tauri::command]
pub fn prod_warp_detect(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let detection = state
        .service
        .request_warp_candidates()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(detection).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_warp_confirm(
    state: State<'_, ProdState>,
    req: WarpConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let controls = normalize_controls(req.controls);
    let confirmed = state
        .service
        .confirm_warp_checked(
            req.enabled,
            controls,
            Some((req.activation, req.revision, &req.handle)),
        )
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "objectId": confirmed.object_id,
        "revision": confirmed.revision,
        "document": document_json(&confirmed.document),
        "renderGeneration": state.service.render_generation(),
    }))
}

#[tauri::command]
pub fn prod_warp_edit(
    state: State<'_, ProdState>,
    req: WarpEditReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .apply_warp_slot(req.slot)
        .map_err(|e| state.fail(e))?;
    Ok(warp_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_warp_disable(
    state: State<'_, ProdState>,
    req: WarpToggleReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state.service.disable_warp().map_err(|e| state.fail(e))?;
    Ok(warp_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_warp_parts(
    state: State<'_, ProdState>,
    activation: u64,
    revision: u64,
) -> serde_json::Value {
    match state.service.confirmed_warp_parts(activation, revision) {
        Ok(parts) => json!({ "parts": parts }),
        Err(error) => json!({ "parts": [], "reason": error.stable_code() }),
    }
}

#[tauri::command]
pub fn prod_warp_capabilities() -> serde_json::Value {
    json!({
        "provider": lumicraft_service::warp_analysis::vision_version(),
        "available": lumicraft_service::warp_analysis::vision_available(),
    })
}

fn normalize_controls(values: Vec<f64>) -> [f64; WARP_FEATURE_COUNT] {
    let mut controls = [0.0; WARP_FEATURE_COUNT];
    for (slot, value) in controls.iter_mut().zip(values) {
        if value.is_finite() {
            *slot = value.clamp(-100.0, 100.0);
        }
    }
    controls
}

fn warp_edit_json(state: &ProdState, outcome: &CommitOutcome) -> serde_json::Value {
    let (CommitOutcome::Committed { document, .. } | CommitOutcome::Unchanged { document, .. }) =
        outcome;
    json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    })
}
