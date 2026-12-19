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
pub struct PortraitGestureReq {
    pub token: lumicraft_service::GestureToken,
    pub segment: PortraitSegment,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitTokenReq {
    pub token: lumicraft_service::GestureToken,
}

#[tauri::command]
pub fn prod_portrait_gesture_begin(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let token = state
        .service
        .begin_portrait_gesture()
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "token": token }))
}

#[tauri::command]
pub fn prod_portrait_gesture_draft(
    state: State<'_, ProdState>,
    req: PortraitGestureReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .draft_portrait(req.token, req.segment)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "portrait" }))
}

#[tauri::command]
pub fn prod_portrait_gesture_commit(
    state: State<'_, ProdState>,
    req: PortraitTokenReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .commit_portrait_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(outcome_document(&outcome)),
    }))
}

#[tauri::command]
pub fn prod_portrait_gesture_cancel(
    state: State<'_, ProdState>,
    req: PortraitTokenReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .cancel_portrait_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "cancelled": true }))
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinProtectionReq {
    pub enabled: bool,
    #[serde(default)]
    pub range_object_id: String,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V3-15/2.6：设置或关闭光色肤色保护。
#[tauri::command]
pub fn prod_skin_protection_set(
    state: State<'_, ProdState>,
    req: SkinProtectionReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .set_skin_protection(req.enabled, req.range_object_id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(outcome_document(&outcome)),
    }))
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlemishSuggestReq {
    pub entry_id: String,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V3-15 补齐 · 逐人瑕疵候选建议（只提示、不落档）。
#[tauri::command]
pub fn prod_portrait_blemish_suggest(
    state: State<'_, ProdState>,
    req: BlemishSuggestReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .suggest_blemishes(&req.entry_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

// ---------- V3-16 · 五官细节、头发与妆容 ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureBindReq {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub person_object_id: String,
    pub label: String,
    pub object_id: String,
    #[serde(default)]
    pub protection: bool,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V3-16：手绘人物首部位建档，或把范围绑定到已有条目的指定部位。
#[tauri::command]
pub fn prod_feature_bind_range(
    state: State<'_, ProdState>,
    req: FeatureBindReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .bind_feature_range(
            &req.entry_id,
            &req.person_object_id,
            &req.label,
            &req.object_id,
            req.protection,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureOverlayReq {
    pub entry_id: String,
    pub label: String,
    #[serde(default)]
    pub mode: String,
}

/// V3-16：渲染某条某部位的覆盖。
#[tauri::command]
pub fn prod_feature_overlay(
    state: State<'_, ProdState>,
    req: FeatureOverlayReq,
) -> Result<serde_json::Value, String> {
    let overlay = state
        .service
        .feature_overlay(&req.entry_id, &req.label, &req.mode)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(overlay).map_err(|e| e.to_string())
}

/// V3-16：部位依赖诊断（待设置 / 正常 / 成片受阻）。
#[tauri::command]
pub fn prod_feature_diagnostics(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let wire = state
        .service
        .feature_diagnostics()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureConflictReq {
    pub entry_id: String,
    pub label: String,
}

/// V3-16：检测新唇妆/腮红与旧妆容槽的重叠（只提示）。
#[tauri::command]
pub fn prod_feature_makeup_conflict(
    state: State<'_, ProdState>,
    req: FeatureConflictReq,
) -> Result<serde_json::Value, String> {
    let wire = state
        .service
        .makeup_conflict(&req.entry_id, &req.label)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureAdoptReq {
    pub label: String,
    pub segment: lumicraft_core::PortraitSegment,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V3-16：旧项归零与采用新项合成一步，整步可撤销。
#[tauri::command]
pub fn prod_feature_adopt_makeup(
    state: State<'_, ProdState>,
    req: FeatureAdoptReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .adopt_with_old_makeup_reset(&req.label, req.segment)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(outcome_document(&outcome)),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureSuggestReq {
    pub entry_id: String,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V3-16：按当前人物派生五官/妆容候选（只提示，不落档）。
#[tauri::command]
pub fn prod_feature_suggest(
    state: State<'_, ProdState>,
    req: FeatureSuggestReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .suggest_feature_candidates(&req.entry_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}
