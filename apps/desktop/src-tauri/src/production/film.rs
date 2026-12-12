// C20 · 胶片效果命令：三项设置走服务的草稿/确认/撤销链，只改文档，不烘焙像素。
use super::*;

use lumicraft_core::FilmStyle;
use lumicraft_service::GestureToken;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilmSetReq {
    #[serde(default)]
    pub style: Option<FilmStyle>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilmGestureReq {
    pub token: GestureToken,
    pub style: FilmStyle,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilmTokenReq {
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

/// 当前方案已确认的胶片段；无段时为 null，前端按建议强度显示三项关闭态。
#[tauri::command]
pub fn prod_film_style(state: State<'_, ProdState>) -> serde_json::Value {
    serde_json::to_value(state.service.film_style()).unwrap_or(serde_json::Value::Null)
}

/// 一次性确认整段（开关/单项复位各一次）；坏段拒绝且不产生修订。
#[tauri::command]
pub fn prod_film_set(
    state: State<'_, ProdState>,
    req: FilmSetReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .set_film_style(req.style)
        .map_err(|e| state.fail(e))?;
    Ok(edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_film_gesture_begin(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let token = state
        .service
        .begin_film_gesture()
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "session": token.session, "gesture": token.gesture }))
}

#[tauri::command]
pub fn prod_film_gesture_draft(
    state: State<'_, ProdState>,
    req: FilmGestureReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .draft_film(req.token, req.style)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "film" }))
}

#[tauri::command]
pub fn prod_film_gesture_commit(
    state: State<'_, ProdState>,
    req: FilmTokenReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .commit_film_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_film_gesture_cancel(
    state: State<'_, ProdState>,
    req: FilmTokenReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .cancel_film_gesture(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "cancelled" }))
}
