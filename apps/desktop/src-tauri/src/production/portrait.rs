// V3-15 · 按人精修命令：文档段事务写入、范围绑定与覆盖预览。
use super::*;

use lumicraft_core::{BrushStroke, PortraitSegment};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitApplyReq {
    pub segment: Option<PortraitSegment>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitBindReq {
    #[serde(default)]
    pub entry_id: String,
    pub person_object_id: String,
    pub object_id: String,
    #[serde(default)]
    pub protection: bool,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitPaintReq {
    pub strokes: Vec<BrushStroke>,
    #[serde(default)]
    pub protection: bool,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitOverlayReq {
    pub entry_id: String,
    #[serde(default)]
    pub mode: String,
}

#[tauri::command]
pub fn prod_portrait_apply(
    state: State<'_, ProdState>,
    req: PortraitApplyReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .apply_portrait(req.segment)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(outcome_document(&outcome)),
    }))
}

fn outcome_document(outcome: &lumicraft_service::CommitOutcome) -> &lumicraft_core::EditDocument {
    let (lumicraft_service::CommitOutcome::Committed { document, .. }
    | lumicraft_service::CommitOutcome::Unchanged { document, .. }) = outcome;
    document
}

#[tauri::command]
pub fn prod_portrait_bind_range(
    state: State<'_, ProdState>,
    req: PortraitBindReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let (entry_id, outcome) = state
        .service
        .bind_portrait_range(
            &req.entry_id,
            &req.person_object_id,
            &req.object_id,
            req.protection,
        )
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "entryId": entry_id,
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(outcome_document(&outcome)),
    }))
}

#[tauri::command]
pub fn prod_portrait_paint_cover(
    state: State<'_, ProdState>,
    req: PortraitPaintReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .paint_portrait_cover(&req.strokes, req.protection)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(confirmed).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_portrait_overlay(
    state: State<'_, ProdState>,
    req: PortraitOverlayReq,
) -> Result<serde_json::Value, String> {
    let overlay = state
        .service
        .portrait_overlay(&req.entry_id, &req.mode)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(overlay).map_err(|e| e.to_string())
}
