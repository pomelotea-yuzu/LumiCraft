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
