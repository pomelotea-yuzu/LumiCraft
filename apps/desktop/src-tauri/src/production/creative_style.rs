// V3-20 · 创意风格命令：整段设置与强度手势走服务的草稿/确认/撤销链，只改文档。
use super::*;

use lumicraft_core::CreativeStyleSegment;
use lumicraft_service::GestureToken;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreativeStyleSetReq {
    #[serde(default)]
    pub segment: Option<CreativeStyleSegment>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreativeStyleGestureReq {
    pub token: GestureToken,
    #[serde(default)]
    pub segment: Option<CreativeStyleSegment>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreativeStyleTokenReq {
    pub token: GestureToken,
}

fn edit_json(state: &ProdState, outcome: &CommitOutcome) -> serde_json::Value {
    json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(
            match outcome {
                CommitOutcome::Committed { document, .. }
                | CommitOutcome::Unchanged { document, .. } => document,
            }
        ),
        "renderGeneration": state.service.render_generation(),
    })
}

/// V4-14/5：当前源已确认的范围对象选项（逐条核验，坏对象标不可用）。
#[tauri::command]
pub fn prod_creative_range_options(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let options = state
        .service
        .creative_range_options()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(options).map_err(|_| {
        state.fail(lumicraft_service::ServiceError::Fault(
            "creativeRange.options",
        ))
    })
}

/// 当前方案已确认的创意风格段；无段时为 null。
#[tauri::command]
pub fn prod_creative_style_get(state: State<'_, ProdState>) -> serde_json::Value {
    serde_json::to_value(state.service.creative_style()).unwrap_or(serde_json::Value::Null)
}

/// 一次性确认整段（开关/换序/复位/采用各一次）；坏段拒绝且不产生修订。
#[tauri::command]
pub fn prod_creative_style_set(
    state: State<'_, ProdState>,
    req: CreativeStyleSetReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .set_creative_style(req.segment)
        .map_err(|e| state.fail(e))?;
    Ok(edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_creative_style_gesture_begin(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let token = state
        .service
        .begin_creative_style_gesture()
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "session": token.session, "gesture": token.gesture }))
}

#[tauri::command]
pub fn prod_creative_style_gesture_draft(
    state: State<'_, ProdState>,
    req: CreativeStyleGestureReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .draft_creative_style(req.token, req.segment)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "creativeStyle" }))
}

#[tauri::command]
pub fn prod_creative_style_gesture_commit(
    state: State<'_, ProdState>,
    req: CreativeStyleTokenReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .commit_creative_style_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_creative_style_gesture_cancel(
    state: State<'_, ProdState>,
    req: CreativeStyleTokenReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .cancel_creative_style_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "cancelled" }))
}
