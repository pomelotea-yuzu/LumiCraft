// C21 · 镜头虚化命令：估计候选、点焦确认、强度/开关设置只走服务的确认与草稿链，
// 不上传深度栅格、不回读活态方案；焦点是深度格归一化坐标。
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LensConfirmReq {
    /// 焦点在深度栅格 518×392 的归一化坐标。
    pub focus_x: f32,
    pub focus_y: f32,
    pub strength_percent: u8,
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LensSetReq {
    pub enabled: bool,
    pub strength_percent: u8,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LensActivationReq {
    #[serde(default)]
    pub activation: Option<u64>,
}

fn document_json(doc: &lumicraft_core::EditDocument) -> serde_json::Value {
    serde_json::to_value(doc).unwrap_or(serde_json::Value::Null)
}

/// 当前方案的镜头虚化段与供应者可用性；无段时 lensBlur 为 null。
#[tauri::command]
pub fn prod_lens_status(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let slot = state.service.document().and_then(|doc| doc.lens_blur);
    let available = lumicraft_service::depth::CoreMlDepthProvider::available();
    Ok(json!({
        "lensBlur": slot,
        "providerAvailable": available,
        "provider": lumicraft_service::depth::CoreMlDepthProvider::version(),
    }))
}

/// 按需估计深度候选；同代次可复用，不写编辑、不进存档。
#[tauri::command]
pub fn prod_lens_estimate(
    state: State<'_, ProdState>,
    req: LensActivationReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let request = state.service.request_depth().map_err(|e| state.fail(e))?;
    serde_json::to_value(request).map_err(|e| e.to_string())
}

/// 点焦并确认：一次事务把深度对象与方案修订原子落库。
#[tauri::command]
pub fn prod_lens_confirm(
    state: State<'_, ProdState>,
    req: LensConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .confirm_depth(req.focus_x, req.focus_y, req.strength_percent, req.replace)
        .map_err(|e| state.fail(e))?;
    // 前端按与 prod_lens_set 相同的文档回执推进本地状态；只回 object_id/revision
    // 会让 state.doc 被清空（角标停旧版、提示"首次编辑"）。
    let document = state.service.document();
    Ok(json!({
        "revision": confirmed.revision,
        "changed": true,
        "document": document.as_ref().map_or(serde_json::Value::Null, document_json),
        "renderGeneration": state.service.render_generation(),
        "objectId": confirmed.object_id,
        "focusDepth": confirmed.focus_depth,
    }))
}

/// 一次性设置已确认深度的强度/开关；不重估、不重写深度对象。
#[tauri::command]
pub fn prod_lens_set(
    state: State<'_, ProdState>,
    req: LensSetReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .set_depth_settings(req.enabled, req.strength_percent)
        .map_err(|e| state.fail(e))?;
    let document = match &outcome {
        lumicraft_service::CommitOutcome::Committed { document, .. }
        | lumicraft_service::CommitOutcome::Unchanged { document, .. } => document,
    };
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    }))
}

/// 丢弃未确认候选（取消点焦、切图/切方案前）。
#[tauri::command]
pub fn prod_lens_cancel(state: State<'_, ProdState>) -> Result<(), String> {
    state
        .service
        .cancel_depth_candidate()
        .map_err(|e| state.fail(e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LensGestureDraftReq {
    pub token: GestureToken,
    pub enabled: bool,
    pub strength_percent: u8,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LensGestureTokenReq {
    pub token: GestureToken,
}

/// V4-5.5/3.2：镜头虚化滑杆手势登记。
#[tauri::command]
pub fn prod_lens_gesture_begin(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let token = state.service.begin_gesture().map_err(|e| state.fail(e))?;
    Ok(json!({ "session": token.session, "gesture": token.gesture }))
}

#[tauri::command]
pub fn prod_lens_gesture_draft(
    state: State<'_, ProdState>,
    req: LensGestureDraftReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .draft_depth_settings(req.token, req.enabled, req.strength_percent)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "lens" }))
}

#[tauri::command]
pub fn prod_lens_gesture_commit(
    state: State<'_, ProdState>,
    req: LensGestureTokenReq,
) -> Result<serde_json::Value, String> {
    let outcome = state
        .service
        .draft_commit(req.token)
        .map_err(|e| state.fail(e))?;
    let document = match &outcome {
        lumicraft_service::CommitOutcome::Committed { document, .. }
        | lumicraft_service::CommitOutcome::Unchanged { document, .. } => document,
    };
    Ok(json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    }))
}

#[tauri::command]
pub fn prod_lens_gesture_cancel(
    state: State<'_, ProdState>,
    req: LensGestureTokenReq,
) -> Result<serde_json::Value, String> {
    let restored = state
        .service
        .draft_cancel(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "document": document_json(&restored) }))
}
