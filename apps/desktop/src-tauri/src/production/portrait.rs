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

// ---------- V4-17/12 · 多人共同调整肤质/肤色/光影标量 ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitSharedReq {
    pub entry_ids: Vec<String>,
    pub group: String,
    pub field: String,
    pub value: f64,
    pub revision: u64,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// 共同调整所选人物同一标量：整批一次提交，失败不产生部分写入。
#[tauri::command]
pub fn prod_portrait_shared_adjust(
    state: State<'_, ProdState>,
    req: PortraitSharedReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .adjust_shared_portrait_scalar(
            req.revision,
            &req.entry_ids,
            &req.group,
            &req.field,
            req.value,
        )
        .map_err(|e| state.fail(e))?;
    let mut value = serde_json::to_value(&wire).map_err(|e| e.to_string())?;
    if wire.ok
        && let Some(document) = state.service.document()
        && let Some(obj) = value.as_object_mut()
    {
        obj.insert("document".into(), document_json(&document));
        obj.insert(
            "renderGeneration".into(),
            json!(state.service.render_generation()),
        );
    }
    Ok(value)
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitObserveReq {
    pub person_object_id: String,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/3：人物观测摘要（人脸归属、姿态锚点与部位可用性，只读）。
#[tauri::command]
pub async fn prod_portrait_observe(
    state: State<'_, ProdState>,
    req: PortraitObserveReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let service = Arc::clone(&state.service);
    let wire = tauri::async_runtime::spawn_blocking(move || {
        service.observe_portrait_person(&req.person_object_id)
    })
    .await
    .map_err(|_| state.fail(ServiceError::Fault("portrait.observe_worker")))?
    .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

// ---------- V4-17/4 · 人像临时范围、显式采用与手工建人 ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitStagePersonReq {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    #[serde(default)]
    pub entry_id: String,
    pub handle: String,
    #[serde(default)]
    pub seen: Option<String>,
}

/// V4-17/4：把本机人物候选暂存为本人边界（只进内存，不改照片）。
#[tauri::command]
pub fn prod_portrait_stage_person(
    state: State<'_, ProdState>,
    req: PortraitStagePersonReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .stage_portrait_person_candidate(
            &req.request_id,
            req.activation,
            req.revision,
            &req.entry_id,
            &req.handle,
            req.seen.as_deref(),
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitStagePartReq {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub person_object_id: String,
    pub part: String,
    #[serde(default)]
    pub person_index: usize,
    #[serde(default)]
    pub seen: Option<String>,
}

/// V4-17/4：按人物候选派生头发/身体/面部覆盖并暂存（不改照片）。
#[tauri::command]
pub fn prod_portrait_stage_part(
    state: State<'_, ProdState>,
    req: PortraitStagePartReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .stage_portrait_part_candidate(
            &req.request_id,
            req.activation,
            req.revision,
            &req.entry_id,
            &req.person_object_id,
            &req.part,
            req.person_index,
            req.seen.as_deref(),
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitStageSkinReq {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    #[serde(default)]
    pub entry_id: String,
    pub person_object_id: String,
    #[serde(default)]
    pub seen: Option<String>,
    /// V4-17/15：显式切换旧单槽肤质（采用时同一步撤下旧槽）。
    #[serde(default)]
    pub clear_legacy_skin: bool,
}

/// V4-17/4：把当前皮肤候选暂存为条目皮肤范围（不改照片）。
#[tauri::command]
pub fn prod_portrait_stage_skin(
    state: State<'_, ProdState>,
    req: PortraitStageSkinReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = if req.clear_legacy_skin {
        state
            .service
            .stage_portrait_legacy_skin_candidate(
                &req.request_id,
                req.activation,
                req.revision,
                req.seen.as_deref(),
            )
            .map_err(|e| state.fail(e))?
    } else {
        state
            .service
            .stage_portrait_skin_candidate(
                &req.request_id,
                req.activation,
                req.revision,
                &req.entry_id,
                &req.person_object_id,
                req.seen.as_deref(),
            )
            .map_err(|e| state.fail(e))?
    };
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitStagePaintReq {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub person_object_id: String,
    pub part: String,
    pub strokes: Vec<BrushStroke>,
}

/// V4-17/4：把笔迹覆盖暂存为本人边界、皮肤/部位或保护（不改照片）。
#[tauri::command]
pub fn prod_portrait_stage_paint(
    state: State<'_, ProdState>,
    req: PortraitStagePaintReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .stage_portrait_painted(
            &req.request_id,
            req.activation,
            req.revision,
            &req.entry_id,
            &req.person_object_id,
            &req.part,
            &req.strokes,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitAdoptReq {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
}

/// V4-17/4：显式采用暂存范围：新增对象、条目、版本头与历史一次落定。
#[tauri::command]
pub fn prod_portrait_adopt_range(
    state: State<'_, ProdState>,
    req: PortraitAdoptReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .adopt_portrait_stage(&req.request_id, req.activation, req.revision)
        .map_err(|e| state.fail(e))?;
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "entryId": wire.entry_id,
        "personObjectId": wire.person_object_id,
        "part": wire.part,
        "objectIds": wire.object_ids,
        "createdEntry": wire.created_entry,
        "revision": wire.revision,
        "changed": true,
        "document": document_json(&document),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitAdoptQueryReq {
    pub request_id: String,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/4：按原请求身份查回已接纳的人像范围采用结算。
#[tauri::command]
pub fn prod_portrait_adopt_query(
    state: State<'_, ProdState>,
    req: PortraitAdoptQueryReq,
) -> Result<serde_json::Value, String> {
    let settled = state
        .service
        .query_portrait_adopt(&req.request_id, req.activation);
    Ok(match settled {
        Some(wire) => serde_json::to_value(wire).map_err(|e| e.to_string())?,
        None => serde_json::Value::Null,
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitStageCancelReq {
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/4：取消未采用的暂存候选；不写历史。
#[tauri::command]
pub fn prod_portrait_stage_cancel(
    state: State<'_, ProdState>,
    req: PortraitStageCancelReq,
) -> Result<serde_json::Value, String> {
    let cancelled = state
        .service
        .cancel_portrait_stage(req.request_id.as_deref(), req.activation)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "cancelled": cancelled }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitStageOverlayReq {
    pub request_id: String,
    pub activation: u64,
    #[serde(default)]
    pub mode: String,
}

/// V4-17/4：查看暂存候选的有效覆盖（不改照片）。
#[tauri::command]
pub fn prod_portrait_stage_overlay(
    state: State<'_, ProdState>,
    req: PortraitStageOverlayReq,
) -> Result<serde_json::Value, String> {
    let overlay = state
        .service
        .portrait_stage_overlay(&req.request_id, req.activation, &req.mode)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(overlay).map_err(|e| e.to_string())
}

// ---------- V4-17/5 · 覆盖检查、补擦、保护与重算 ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitEffectiveOverlayReq {
    pub entry_id: String,
    pub part: String,
    #[serde(default)]
    pub mode: String,
}

/// V4-17/5：生成人物/部位有效覆盖检查图（源网格，只读）。
#[tauri::command]
pub fn prod_portrait_effective_overlay(
    state: State<'_, ProdState>,
    req: PortraitEffectiveOverlayReq,
) -> Result<serde_json::Value, String> {
    let overlay = state
        .service
        .portrait_effective_overlay(&req.entry_id, &req.part, &req.mode)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(overlay).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitOverlayViewReq {
    pub entry_id: String,
    pub part: String,
    pub spec: lumicraft_service::mask_overlay::MaskOverlayViewSpec,
}

/// V4-17/5：按呈现帧可见网格与几何/形变逆映射渲染有效覆盖视图。
#[tauri::command]
pub fn prod_portrait_overlay_view(
    state: State<'_, ProdState>,
    req: PortraitOverlayViewReq,
) -> Result<serde_json::Value, String> {
    let view = state
        .service
        .portrait_overlay_view(&req.entry_id, &req.part, &req.spec)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitPaintRangeReq {
    pub entry_id: String,
    pub part: String,
    #[serde(default)]
    pub protection: bool,
    pub strokes: Vec<BrushStroke>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/5：在既有范围上补擦/保护，并绑定到条目（一次确认，可撤销）。
#[tauri::command]
pub fn prod_portrait_paint_range(
    state: State<'_, ProdState>,
    req: PortraitPaintRangeReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .paint_portrait_range(&req.entry_id, &req.part, req.protection, &req.strokes)
        .map_err(|e| state.fail(e))?;
    let part = req.part.strip_prefix("protection:").unwrap_or(&req.part);
    let (entry_id, outcome) = if req.protection {
        if part == "skin" || part == "protection" {
            state
                .service
                .bind_portrait_range(&req.entry_id, "", &wire.object_id, true)
                .map_err(|e| state.fail(e))?
        } else {
            let bound = state
                .service
                .bind_feature_range(&req.entry_id, "", part, &wire.object_id, true)
                .map_err(|e| state.fail(e))?;
            let document = state
                .service
                .document()
                .ok_or_else(|| state.fail(ServiceError::NoSession))?;
            return Ok(json!({
                "entryId": bound.entry_id,
                "objectId": wire.object_id,
                "revision": bound.revision,
                "changed": bound.changed,
                "document": document_json(&document),
            }));
        }
    } else if part == "skin" || part == "person" {
        state
            .service
            .bind_portrait_range(&req.entry_id, "", &wire.object_id, false)
            .map_err(|e| state.fail(e))?
    } else {
        let bound = state
            .service
            .bind_feature_range(&req.entry_id, "", part, &wire.object_id, false)
            .map_err(|e| state.fail(e))?;
        let document = state
            .service
            .document()
            .ok_or_else(|| state.fail(ServiceError::NoSession))?;
        return Ok(json!({
            "entryId": bound.entry_id,
            "objectId": wire.object_id,
            "revision": bound.revision,
            "changed": bound.changed,
            "document": document_json(&document),
        }));
    };
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "entryId": entry_id,
        "objectId": wire.object_id,
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(&document),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitRecomputeStageReq {
    pub request_id: String,
    pub activation: u64,
    pub revision: u64,
    pub entry_id: String,
    pub part: String,
}

/// V4-17/5：按暂存的新本人边界重算所选部位并列出受影响依赖（不写修订）。
#[tauri::command]
pub fn prod_portrait_recompute_stage(
    state: State<'_, ProdState>,
    req: PortraitRecomputeStageReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .stage_portrait_recompute(
            &req.request_id,
            req.activation,
            req.revision,
            &req.entry_id,
            &req.part,
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortraitRecomputePreviewReq {
    pub request_id: String,
    pub activation: u64,
}

/// V4-17/5：读取当前重算候选的边界对照与受影响依赖。
#[tauri::command]
pub fn prod_portrait_recompute_preview(
    state: State<'_, ProdState>,
    req: PortraitRecomputePreviewReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .portrait_recompute_preview(&req.request_id, req.activation)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

// ---------- V4-17/7 · 逐人祛瑕：全尺寸校验、采用、按 ID 换源/删除/启停 ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlemishRepairReq {
    pub entry_id: String,
    #[serde(flatten)]
    pub request: lumicraft_service::blemish_repair::BlemishRepairRequest,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/7：全尺寸足迹核对（只提示，不写编辑）。
#[tauri::command]
pub fn prod_blemish_repair_preview(
    state: State<'_, ProdState>,
    req: BlemishRepairReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .preview_blemish_repair(&req.entry_id, &req.request)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

/// V4-17/7：采用一处逐人祛瑕并关联人物条目（一步历史）。
#[tauri::command]
pub fn prod_blemish_repair_adopt(
    state: State<'_, ProdState>,
    req: BlemishRepairReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .adopt_blemish_repair(&req.entry_id, &req.request)
        .map_err(|e| state.fail(e))?;
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "entryId": wire.entry_id,
        "repairId": wire.repair_id,
        "revision": wire.revision,
        "changed": wire.changed,
        "targetAnchor": wire.target_anchor,
        "sourceAnchor": wire.source_anchor,
        "donorCoverId": wire.donor_cover_id,
        "document": document_json(&document),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlemishResampleReq {
    pub entry_id: String,
    pub repair_id: u32,
    #[serde(default)]
    pub source_anchor: Option<[f32; 2]>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/7：按 ID 换源（保留 ID、归属与顺序）。
#[tauri::command]
pub fn prod_blemish_repair_resample(
    state: State<'_, ProdState>,
    req: BlemishResampleReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .resample_blemish_repair(&req.entry_id, req.repair_id, req.source_anchor)
        .map_err(|e| state.fail(e))?;
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "entryId": wire.entry_id,
        "repairId": wire.repair_id,
        "revision": wire.revision,
        "changed": wire.changed,
        "targetAnchor": wire.target_anchor,
        "sourceAnchor": wire.source_anchor,
        "donorCoverId": wire.donor_cover_id,
        "document": document_json(&document),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlemishRemoveReq {
    pub entry_id: String,
    pub repair_id: u32,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/7：按 ID 删除逐人祛瑕并解除归属（一步可撤销）。
#[tauri::command]
pub fn prod_blemish_repair_remove(
    state: State<'_, ProdState>,
    req: BlemishRemoveReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .remove_blemish_repair(&req.entry_id, req.repair_id)
        .map_err(|e| state.fail(e))?;
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "entryId": wire.entry_id,
        "repairId": wire.repair_id,
        "revision": wire.revision,
        "changed": wire.changed,
        "document": document_json(&document),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlemishEnabledReq {
    pub entry_id: String,
    pub repair_id: u32,
    pub enabled: bool,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/7：启停逐人祛瑕（启用前核对新保护/邻人下足迹）。
#[tauri::command]
pub fn prod_blemish_repair_enabled(
    state: State<'_, ProdState>,
    req: BlemishEnabledReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .set_blemish_repair_enabled(&req.entry_id, req.repair_id, req.enabled)
        .map_err(|e| state.fail(e))?;
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "entryId": wire.entry_id,
        "repairId": wire.repair_id,
        "revision": wire.revision,
        "changed": wire.changed,
        "document": document_json(&document),
    }))
}

// ---------- V4-17/9 · 五官/头发/妆容范围与保护入口 ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeaturePaintRangeReq {
    pub entry_id: String,
    pub label: String,
    #[serde(default)]
    pub protection: bool,
    pub strokes: Vec<BrushStroke>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/9：生成裁剪到有效覆盖的部位范围/保护并绑定（一步确认，可撤销）。
#[tauri::command]
pub fn prod_feature_paint_range(
    state: State<'_, ProdState>,
    req: FeaturePaintRangeReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .paint_feature_range(&req.entry_id, &req.label, req.protection, &req.strokes)
        .map_err(|e| state.fail(e))?;
    let bound = state
        .service
        .bind_feature_range(
            &req.entry_id,
            "",
            &req.label,
            &wire.object_id,
            req.protection,
        )
        .map_err(|e| state.fail(e))?;
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "entryId": bound.entry_id,
        "objectId": wire.object_id,
        "revision": bound.revision,
        "changed": bound.changed,
        "document": document_json(&document),
    }))
}

// ---------- V4-17/8 · 快速精修 ----------

/// V4-17/8：一次手势采用快速精修（实际逐项值 + 勾选祛瑕），同请求幂等。
#[tauri::command]
pub fn prod_quick_retouch_apply(
    state: State<'_, ProdState>,
    req: lumicraft_service::quick_retouch::QuickRetouchRequest,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(req.activation))
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .apply_quick_retouch(&req)
        .map_err(|e| state.fail(e))?;
    let document = state
        .service
        .document()
        .ok_or_else(|| state.fail(ServiceError::NoSession))?;
    Ok(json!({
        "requestId": wire.request_id,
        "activation": wire.activation,
        "revision": wire.revision,
        "entryId": wire.entry_id,
        "changed": wire.changed,
        "repairIds": wire.repair_ids,
        "donorCoverIds": wire.donor_cover_ids,
        "document": document_json(&document),
    }))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuickRetouchQueryReq {
    pub request_id: String,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// V4-17/8：按原请求身份查回快速精修结算（丢回执核对）。
#[tauri::command]
pub fn prod_quick_retouch_query(
    state: State<'_, ProdState>,
    req: QuickRetouchQueryReq,
) -> Result<serde_json::Value, String> {
    Ok(
        match state
            .service
            .query_quick_retouch(&req.request_id, req.activation)
        {
            Some(wire) => serde_json::to_value(wire).map_err(|e| e.to_string())?,
            None => serde_json::Value::Null,
        },
    )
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
