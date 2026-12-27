// V3-17 · 形变段命令：整段提交、两组开关、部位启停/复位与当帧投影都走服务事务。
use super::*;

use lumicraft_core::RefineSegment;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefineApplyReq {
    /// 完整的形变段；`null` 表示移除。
    pub segment: Option<RefineSegment>,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefineToggleReq {
    pub enabled: bool,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefinePartReq {
    pub entry_id: String,
    #[serde(default)]
    pub part_id: Option<String>,
    pub enabled: bool,
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefinePartResetReq {
    pub entry_id: String,
    pub part_id: String,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// 形变部位依赖诊断：pending（待标定）、ok、missing（缺件受阻）。
#[tauri::command]
pub fn prod_refine_diagnostics(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let rows = state
        .service
        .refine_diagnostics()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(rows).map_err(|e| e.to_string())
}

/// 按当前条目派生脸形与五官候选（只提示不落档）。
#[tauri::command]
pub fn prod_refine_suggest(
    state: State<'_, ProdState>,
    entry_id: String,
) -> Result<serde_json::Value, String> {
    let wire = state
        .service
        .suggest_shaping_candidates(&entry_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

/// 读取当前确认形变段。
#[tauri::command]
pub fn prod_refine_get(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let segment = state.service.refine_segment().map_err(|e| state.fail(e))?;
    Ok(json!({ "segment": segment }))
}

/// 整体替换形变段：笔刷、冻结恢复、选人标定、脸形身形各工具共用入口。
#[tauri::command]
pub fn prod_refine_apply(
    state: State<'_, ProdState>,
    req: RefineApplyReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .apply_refine_segment(req.segment)
        .map_err(|e| state.fail(e))?;
    Ok(refine_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_refine_set_liquify(
    state: State<'_, ProdState>,
    req: RefineToggleReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .set_liquify_enabled(req.enabled)
        .map_err(|e| state.fail(e))?;
    Ok(refine_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_refine_set_shaping(
    state: State<'_, ProdState>,
    req: RefineToggleReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .set_shaping_enabled(req.enabled)
        .map_err(|e| state.fail(e))?;
    Ok(refine_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_refine_set_part(
    state: State<'_, ProdState>,
    req: RefinePartReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = match req.part_id {
        Some(part_id) => state
            .service
            .set_part_enabled(&req.entry_id, &part_id, req.enabled),
        None => state
            .service
            .set_shaping_entry_enabled(&req.entry_id, req.enabled),
    }
    .map_err(|e| state.fail(e))?;
    Ok(refine_edit_json(&state, &outcome))
}

#[tauri::command]
pub fn prod_refine_reset_part(
    state: State<'_, ProdState>,
    req: RefinePartResetReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let outcome = state
        .service
        .reset_part(&req.entry_id, &req.part_id)
        .map_err(|e| state.fail(e))?;
    Ok(refine_edit_json(&state, &outcome))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefineProjectReq {
    pub activation: u64,
    pub revision: u64,
    /// `toSource` 或 `toView`。
    pub direction: String,
    pub points: Vec<[f64; 2]>,
}

/// 当帧点投影：落点回投源网格或标记正向投到画面，供笔刷轮廓与覆盖共用。
#[tauri::command]
pub fn prod_refine_project(
    state: State<'_, ProdState>,
    req: RefineProjectReq,
) -> Result<serde_json::Value, String> {
    use lumicraft_service::refine::RefineProjectDirection;
    let direction = match req.direction.as_str() {
        "toSource" => RefineProjectDirection::ToSource,
        "toView" => RefineProjectDirection::ToView,
        _ => return Err("refine.project_direction".to_string()),
    };
    if req.points.len() > 4096 {
        return Err("refine.project_capacity".to_string());
    }
    let pairs = req.points.iter().map(|p| (p[0], p[1])).collect::<Vec<_>>();
    let projected = state
        .service
        .project_refine_points(req.activation, req.revision, direction, &pairs)
        .map_err(|e| state.fail(e))?;
    Ok(json!({
        "points": projected.into_iter().map(|(x, y)| [x, y]).collect::<Vec<_>>(),
    }))
}

fn refine_edit_json(state: &ProdState, outcome: &CommitOutcome) -> serde_json::Value {
    let (CommitOutcome::Committed { document, .. } | CommitOutcome::Unchanged { document, .. }) =
        outcome;
    json!({
        "revision": outcome.revision(),
        "changed": outcome.changed(),
        "document": document_json(document),
        "renderGeneration": state.service.render_generation(),
    })
}

// ---------- V4-17/10 · 脸形/身形标定、参数调整、支撑/保护/排除与作用区 ----------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapingCalibrateReq {
    #[serde(default)]
    pub entry_id: String,
    #[serde(default)]
    pub person_object_id: String,
    pub part_id: String,
    pub start: [f64; 2],
    pub end: [f64; 2],
    #[serde(default)]
    pub boundary: Option<f64>,
    #[serde(default)]
    pub inner: Option<f64>,
    #[serde(default)]
    pub outer: Option<f64>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// 手工标定/重标定部位：不通过时 `ok=false` 且保留此前编辑。
#[tauri::command]
pub fn prod_shaping_calibrate(
    state: State<'_, ProdState>,
    req: ShapingCalibrateReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .calibrate_shaping_part(
            &lumicraft_service::shaping_support::ShapingCalibrateRequest {
                entry_id: req.entry_id,
                person_object_id: req.person_object_id,
                part_id: req.part_id,
                start: req.start,
                end: req.end,
                boundary: req.boundary,
                inner: req.inner,
                outer: req.outer,
            },
        )
        .map_err(|e| state.fail(e))?;
    shaping_action_json(&state, &wire)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapingAdjustReq {
    pub entry_id: String,
    pub part_id: String,
    #[serde(default)]
    pub amount: Option<f64>,
    #[serde(default)]
    pub boundary: Option<f64>,
    #[serde(default)]
    pub inner: Option<f64>,
    #[serde(default)]
    pub outer: Option<f64>,
    #[serde(default)]
    pub restore: Option<f64>,
    #[serde(default)]
    pub axis: Option<[f64; 2]>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// 调整部位位移量/边界/过渡/恢复：折叠或过渡不足时 `ok=false` 并给出上限。
#[tauri::command]
pub fn prod_shaping_adjust(
    state: State<'_, ProdState>,
    req: ShapingAdjustReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .adjust_shaping_part(
            &req.entry_id,
            &req.part_id,
            &lumicraft_service::shaping_support::ShapingPartAdjust {
                amount: req.amount,
                boundary: req.boundary,
                inner: req.inner,
                outer: req.outer,
                restore: req.restore,
                axis: req.axis,
            },
        )
        .map_err(|e| state.fail(e))?;
    shaping_action_json(&state, &wire)
}

/// V4-17/14：部位参数预检（不写文档）；通过时附候选整段供统一手势预览/确认。
#[tauri::command]
pub fn prod_shaping_adjust_preview(
    state: State<'_, ProdState>,
    req: ShapingAdjustReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .preview_shaping_adjust(
            &req.entry_id,
            &req.part_id,
            &lumicraft_service::shaping_support::ShapingPartAdjust {
                amount: req.amount,
                boundary: req.boundary,
                inner: req.inner,
                outer: req.outer,
                restore: req.restore,
                axis: req.axis,
            },
        )
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapingPaintReq {
    pub entry_id: String,
    pub part_id: String,
    pub mode: String,
    pub strokes: Vec<lumicraft_core::BrushStroke>,
    #[serde(default)]
    pub activation: Option<u64>,
}

/// 补画/擦除部位支撑、保护或排除，并绑定到部位（一步确认，可撤销）。
#[tauri::command]
pub fn prod_shaping_paint(
    state: State<'_, ProdState>,
    req: ShapingPaintReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let cover = state
        .service
        .paint_shaping_range(&req.entry_id, &req.part_id, &req.mode, &req.strokes)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .bind_shaping_range(&req.entry_id, &req.part_id, &cover.object_id, &req.mode)
        .map_err(|e| state.fail(e))?;
    let mut value = shaping_action_json(&state, &wire)?;
    if let Some(obj) = value.as_object_mut() {
        obj.insert("objectId".into(), json!(cover.object_id));
    }
    Ok(value)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapingOverlayReq {
    pub entry_id: String,
    pub part_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub mode: String,
}

/// 生成部位作用区/支撑/保护/排除检查图（源网格，只读）。
#[tauri::command]
pub fn prod_shaping_effective_overlay(
    state: State<'_, ProdState>,
    req: ShapingOverlayReq,
) -> Result<serde_json::Value, String> {
    let kind = if req.kind.is_empty() {
        "action"
    } else {
        &req.kind
    };
    let overlay = state
        .service
        .shaping_effective_overlay(&req.entry_id, &req.part_id, kind, &req.mode)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(overlay).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapingOverlayViewReq {
    pub entry_id: String,
    pub part_id: String,
    #[serde(default)]
    pub kind: String,
    pub spec: lumicraft_service::mask_overlay::MaskOverlayViewSpec,
}

/// 按呈现帧可见网格渲染部位作用区/支撑/保护/排除视图。
#[tauri::command]
pub fn prod_shaping_overlay_view(
    state: State<'_, ProdState>,
    req: ShapingOverlayViewReq,
) -> Result<serde_json::Value, String> {
    let kind = if req.kind.is_empty() {
        "action"
    } else {
        &req.kind
    };
    let view = state
        .service
        .shaping_overlay_view(&req.entry_id, &req.part_id, kind, &req.spec)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(view).map_err(|e| e.to_string())
}

fn shaping_action_json(
    state: &ProdState,
    wire: &lumicraft_service::shaping_support::ShapingActionWire,
) -> Result<serde_json::Value, String> {
    let mut value = serde_json::to_value(wire).map_err(|e| e.to_string())?;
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
