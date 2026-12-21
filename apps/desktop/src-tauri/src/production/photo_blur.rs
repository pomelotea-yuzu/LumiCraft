// V3-21 · 景深与动态模糊命令：段编辑由前端构造整段走服务草稿链，
// 深度估计复用分析槽但带景深用途令牌；不上传栅格、不回读活态方案。
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurActivationReq {
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurSetReq {
    /// 前端构造的完整段；`null` 表示移除整段。
    pub segment: Option<lumicraft_core::PhotoBlurSegment>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurConfirmReq {
    /// 当前段（含人工修正/范围/强度/保护），服务只换基础深度与焦点。
    pub segment: lumicraft_core::PhotoBlurSegment,
    /// 焦点在照片归一化坐标。
    pub focus_x: f32,
    pub focus_y: f32,
    #[serde(default)]
    pub activation: Option<u64>,
}

fn document_json(doc: &lumicraft_core::EditDocument) -> serde_json::Value {
    serde_json::to_value(doc).unwrap_or(serde_json::Value::Null)
}

/// 当前方案的景深与动态模糊段；无段时 `photoBlur` 为 null。
#[tauri::command]
pub fn prod_photo_blur_status(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let segment = state.service.photo_blur();
    Ok(json!({
        "photoBlur": segment,
        "providerAvailable": lumicraft_service::depth::CoreMlDepthProvider::available(),
    }))
}

/// 按景深用途请求深度估计候选；同代次可复用，不写编辑、不进存档。
#[tauri::command]
pub fn prod_photo_blur_estimate(
    state: State<'_, ProdState>,
    req: PhotoBlurActivationReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let request = state
        .service
        .request_photo_blur_depth()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(request).map_err(|e| e.to_string())
}

/// 只取消景深用途的候选，不动局部深度选区正在看的候选。
#[tauri::command]
pub fn prod_photo_blur_cancel(
    state: State<'_, ProdState>,
    req: PhotoBlurActivationReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let cancelled = state
        .service
        .cancel_photo_blur_depth()
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "cancelled": cancelled }))
}

/// 按所见候选点焦确认自动景深：新解释 v2 深度对象与段原子落库。
#[tauri::command]
pub fn prod_photo_blur_confirm(
    state: State<'_, ProdState>,
    req: PhotoBlurConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .confirm_photo_blur_depth(req.segment, req.focus_x, req.focus_y)
        .map_err(|e| state.fail(e))?;
    let document = state.service.document();
    Ok(json!({
        "changed": true,
        "revision": confirmed.revision,
        "document": document.as_ref().map_or(serde_json::Value::Null, document_json),
        "renderGeneration": state.service.render_generation(),
        "objectId": confirmed.object_id,
        "focusDepth": confirmed.focus_depth,
    }))
}

/// 整体替换景深与动态模糊段（一次手势的末值一步）。
#[tauri::command]
pub fn prod_photo_blur_set(
    state: State<'_, ProdState>,
    req: PhotoBlurSetReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .set_photo_blur(req.segment)
        .map_err(|e| state.fail(e))?;
    let document = match &outcome {
        lumicraft_service::CommitOutcome::Committed { document, .. }
        | lumicraft_service::CommitOutcome::Unchanged { document, .. } => document,
    };
    Ok(json!({
        "changed": outcome.changed(),
        "revision": outcome.revision(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    }))
}
