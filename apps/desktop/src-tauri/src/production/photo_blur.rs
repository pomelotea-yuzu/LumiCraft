// V3-21 · 景深与动态模糊命令：段编辑由前端构造整段走服务草稿链，
// 深度估计复用分析槽但带景深用途令牌；不上传栅格、不回读活态方案。
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurActivationReq {
    #[serde(default)]
    pub activation: Option<u64>,
    /// V4-15/3：取消只结算它发起的请求代次；迟到的取消不清除更新的候选。
    #[serde(default)]
    pub request_id: Option<u64>,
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
    let lens_blur = state.service.lens_blur();
    let lens_active = lens_blur
        .as_ref()
        .is_some_and(lumicraft_core::LensBlurSlot::is_effective);
    Ok(json!({
        "photoBlur": segment,
        "providerAvailable": lumicraft_service::depth::CoreMlDepthProvider::available(),
        "lensBlur": lens_blur,
        "lensActive": lens_active,
    }))
}

/// 按景深用途请求深度估计候选；同代次可复用，不写编辑、不进存档。
/// V4-15/3：重工作在后台线程执行，界面可显示估计中并随时取消。
#[tauri::command]
pub async fn prod_photo_blur_estimate(
    state: State<'_, ProdState>,
    req: PhotoBlurActivationReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let service = Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || service.request_photo_blur_depth())
        .await
        .map_err(|e| format!("depth.join: {e}"))?;
    let request = joined.map_err(|e| state.fail(e))?;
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
        .cancel_photo_blur_depth(req.request_id)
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurGestureDraftReq {
    pub token: GestureToken,
    pub segment: Option<lumicraft_core::PhotoBlurSegment>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurGestureTokenReq {
    pub token: GestureToken,
}

/// V4-5.5/3.2：景深/动态模糊滑杆手势登记。
#[tauri::command]
pub fn prod_photo_blur_gesture_begin(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let token = state.service.begin_gesture().map_err(|e| state.fail(e))?;
    Ok(json!({ "session": token.session, "gesture": token.gesture }))
}

#[tauri::command]
pub fn prod_photo_blur_gesture_draft(
    state: State<'_, ProdState>,
    req: PhotoBlurGestureDraftReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    state
        .service
        .draft_apply(
            req.token,
            &[EditPatch::PhotoBlur(req.segment.map(Box::new))],
        )
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "draft": "photo_blur" }))
}

#[tauri::command]
pub fn prod_photo_blur_gesture_commit(
    state: State<'_, ProdState>,
    req: PhotoBlurGestureTokenReq,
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
        "changed": outcome.changed(),
        "revision": outcome.revision(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    }))
}

#[tauri::command]
pub fn prod_photo_blur_gesture_cancel(
    state: State<'_, ProdState>,
    req: PhotoBlurGestureTokenReq,
) -> Result<serde_json::Value, String> {
    let restored = state
        .service
        .draft_cancel(req.token)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "document": document_json(&restored) }))
}

// ── V4-15/4 · 景深候选：临时深度附件预览与一次事务采用 ─────────────────────
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurCandidateUpdateReq {
    #[serde(default)]
    pub activation: Option<u64>,
    pub request_id: u64,
    pub segment: lumicraft_core::PhotoBlurSegment,
    #[serde(default)]
    pub focus_x: Option<f32>,
    #[serde(default)]
    pub focus_y: Option<f32>,
}

/// 更新候选的焦点/区间/参数（每一步推进候选代次；不写编辑、不进历史）。
#[tauri::command]
pub fn prod_photo_blur_candidate_update(
    state: State<'_, ProdState>,
    req: PhotoBlurCandidateUpdateReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let ack = state
        .service
        .update_photo_blur_candidate(&lumicraft_service::PhotoBlurCandidateUpdate {
            activation: req.activation,
            request_id: req.request_id,
            segment: req.segment,
            focus_x: req.focus_x,
            focus_y: req.focus_y,
        })
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(ack).map_err(|e| e.to_string())
}

/// 放弃候选（切手工/换片/取消）；只清候选，不写编辑。
#[tauri::command]
pub fn prod_photo_blur_candidate_leave(
    state: State<'_, ProdState>,
    req: PhotoBlurActivationReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    state.service.leave_photo_blur_candidate();
    Ok(json!({ "left": true }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurAdoptReq {
    #[serde(default)]
    pub activation: Option<u64>,
    pub request_id: u64,
    pub generation: u64,
    pub frame_plan_id: String,
    pub frame_seq: u64,
    pub frame_revision: u64,
    #[serde(default)]
    pub frame_edit_generation: Option<u64>,
}

fn adopt_settlement_json(
    state: &State<'_, ProdState>,
    settlement: &lumicraft_service::PhotoBlurAdoptSettlement,
) -> serde_json::Value {
    let document = state.service.document();
    json!({
        "status": settlement.status,
        "changed": settlement.changed,
        "revision": settlement.revision,
        "document": document.as_ref().map_or(serde_json::Value::Null, document_json),
        "renderGeneration": state.service.render_generation(),
        "objectId": settlement.object_id,
        "focusDepth": settlement.focus_depth,
        "requestId": settlement.request_id,
        "generation": settlement.generation,
        "planId": settlement.plan_id,
    })
}

/// 采用所见候选：携带候选身份与最新正常效果帧的呈现凭据；一次事务写入（历史一步）。
#[tauri::command]
pub fn prod_photo_blur_adopt(
    state: State<'_, ProdState>,
    req: PhotoBlurAdoptReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let settlement = state
        .service
        .adopt_photo_blur_candidate(lumicraft_service::PhotoBlurAdoptRequest {
            activation: req.activation,
            request_id: req.request_id,
            generation: req.generation,
            frame_plan_id: req.frame_plan_id,
            frame_seq: req.frame_seq,
            frame_revision: req.frame_revision,
            frame_edit_generation: req.frame_edit_generation,
        })
        .map_err(|e| state.fail(e))?;
    Ok(adopt_settlement_json(&state, &settlement))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurAdoptQueryReq {
    #[serde(default)]
    pub activation: Option<u64>,
    pub request_id: u64,
    pub generation: u64,
    pub frame_plan_id: String,
}

/// 提交成功但回执丢失时按原事务身份查询结算；重复查询返回同一结算。
#[tauri::command]
pub fn prod_photo_blur_adopt_query(
    state: State<'_, ProdState>,
    req: PhotoBlurAdoptQueryReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    match state.service.query_photo_blur_adopt(
        req.activation,
        req.request_id,
        req.generation,
        &req.frame_plan_id,
    ) {
        Some(settlement) => Ok(adopt_settlement_json(&state, &settlement)),
        None => Ok(json!({ "status": "unknown" })),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoBlurRefocusReq {
    pub focus_x: f32,
    pub focus_y: f32,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-15/5：在已采用的 v2 深度对象上按源图位置换焦（不调用模型，一步可撤销）。
#[tauri::command]
pub fn prod_photo_blur_refocus(
    state: State<'_, ProdState>,
    req: PhotoBlurRefocusReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .refocus_photo_blur(req.focus_x, req.focus_y)
        .map_err(|e| state.fail(e))?;
    let document = state.service.document();
    Ok(json!({
        "changed": outcome.changed,
        "revision": outcome.revision,
        "document": document.as_ref().map_or(serde_json::Value::Null, document_json),
        "renderGeneration": state.service.render_generation(),
        "focusDepth": outcome.focus_depth,
    }))
}

/// V4-15/5：当前自动景深的清晰区间/过渡/无深度覆盖预览（只读，不写编辑）。
#[tauri::command]
pub fn prod_photo_blur_depth_overlay(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let overlay = state
        .service
        .photo_blur_depth_overlay()
        .map_err(|e| state.fail(e))?;
    match overlay {
        Some(overlay) => serde_json::to_value(overlay).map_err(|e| e.to_string()),
        None => Ok(serde_json::Value::Null),
    }
}
