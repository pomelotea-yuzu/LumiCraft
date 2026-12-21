// V3-23 · 排版工作区命令。只传版式意图与稳定 ID，不上传像素、不在桥层做成像计算。
// 一次确认 = 一步修订；迟到写按修订拒绝，工作区切换/缩放只更新视图状态。
use super::*;
use lumicraft_service::{LayoutAssetKind, LayoutOpen};
use serde::Deserialize;

fn layout_open_json(open: &LayoutOpen) -> serde_json::Value {
    serde_json::json!({
        "assetId": open.asset_id,
        "displayName": open.display_name,
        "revision": open.revision,
        "document": open.document,
        "viewState": open.view_state,
        "hasHistory": open.history.is_some(),
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutBlankReq {
    pub width: u32,
    pub height: u32,
    pub name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCommitReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
    /// 整份排版文档以 typed JSON 传入；合法性由 Core `LayoutDocument::validate` 把关。
    pub document: serde_json::Value,
    #[serde(default)]
    pub view_state: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAddFrameReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
    pub binding: serde_json::Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutAddPendingReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
    pub photo: serde_json::Value,
}

fn parse_kind(kind: &str) -> Result<LayoutAssetKind, String> {
    match kind {
        "work" => Ok(LayoutAssetKind::Work),
        "template" => Ok(LayoutAssetKind::Template),
        _ => Err("layout.kind_invalid".to_string()),
    }
}

#[tauri::command]
pub fn prod_layout_create_blank(
    state: State<'_, ProdState>,
    req: LayoutBlankReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .layout_create_blank(req.width, req.height, &req.name)
        .map(|open| layout_open_json(&open))
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_layout_create_from_template(
    state: State<'_, ProdState>,
    template_id: String,
    name: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .layout_create_from_template(&template_id, &name)
        .map(|open| layout_open_json(&open))
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_layout_list(
    state: State<'_, ProdState>,
    kind: String,
) -> Result<serde_json::Value, String> {
    let kind = parse_kind(&kind)?;
    let entries = state.service.layout_list(kind).map_err(|e| state.fail(e))?;
    serde_json::to_value(entries).map_err(|_| "layout.serialize".to_string())
}

#[tauri::command]
pub fn prod_layout_open(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .layout_open(&asset_id)
        .map(|open| layout_open_json(&open))
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_layout_commit(
    state: State<'_, ProdState>,
    req: LayoutCommitReq,
) -> Result<serde_json::Value, String> {
    let document: lumicraft_core::LayoutDocument =
        serde_json::from_value(req.document).map_err(|_| "layout.document_invalid".to_string())?;
    let revision = state
        .service
        .layout_commit_step(
            &req.asset_id,
            req.expected_revision,
            &req.name,
            &document,
            &req.view_state,
        )
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[tauri::command]
pub fn prod_layout_add_frame(
    state: State<'_, ProdState>,
    req: LayoutAddFrameReq,
) -> Result<serde_json::Value, String> {
    let binding: lumicraft_core::PhotoBinding =
        serde_json::from_value(req.binding).map_err(|_| "layout.binding_invalid".to_string())?;
    let (revision, node_id) = state
        .service
        .layout_add_frame(&req.asset_id, req.expected_revision, binding, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
}

#[tauri::command]
pub fn prod_layout_add_pending(
    state: State<'_, ProdState>,
    req: LayoutAddPendingReq,
) -> Result<serde_json::Value, String> {
    let photo: lumicraft_core::PendingPhoto =
        serde_json::from_value(req.photo).map_err(|_| "layout.pending_invalid".to_string())?;
    let revision = state
        .service
        .layout_add_pending(&req.asset_id, req.expected_revision, photo, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision }))
}

#[tauri::command]
pub fn prod_layout_freeze_current(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    state
        .service
        .layout_freeze_current_source()
        .map(|binding| serde_json::to_value(binding).unwrap_or_default())
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_layout_touch_view(
    state: State<'_, ProdState>,
    asset_id: String,
    view_state: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .layout_touch_view(&asset_id, &view_state)
        .map(|_| serde_json::json!({ "ok": true }))
        .map_err(|e| state.fail(e))
}

#[tauri::command]
pub fn prod_layout_delete(
    state: State<'_, ProdState>,
    asset_id: String,
) -> Result<serde_json::Value, String> {
    state
        .service
        .layout_delete(&asset_id)
        .map(|_| serde_json::json!({ "ok": true }))
        .map_err(|e| state.fail(e))
}
