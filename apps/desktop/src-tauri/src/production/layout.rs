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
pub struct LayoutEmptyFrameReq {
    pub asset_id: String,
    pub expected_revision: u64,
    pub name: String,
}

#[tauri::command]
pub fn prod_layout_add_empty_frame(
    state: State<'_, ProdState>,
    req: LayoutEmptyFrameReq,
) -> Result<serde_json::Value, String> {
    let (revision, node_id) = state
        .service
        .layout_add_empty_frame(&req.asset_id, req.expected_revision, &req.name)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "revision": revision, "nodeId": node_id }))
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

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutSaveTemplateReq {
    pub work_id: String,
    #[serde(default)]
    pub template_id: String,
    pub name: String,
    #[serde(default)]
    pub keep_badge_nodes: Vec<u64>,
    #[serde(default)]
    pub keep_nodes: Vec<u64>,
    #[serde(default)]
    pub keep_manual_overrides: Vec<(u64, usize)>,
    pub fallback_background: Option<serde_json::Value>,
}

#[tauri::command]
pub fn prod_layout_save_template(
    state: State<'_, ProdState>,
    req: LayoutSaveTemplateReq,
) -> Result<serde_json::Value, String> {
    use lumicraft_core::TemplateSaveOptions;
    let fallback = req
        .fallback_background
        .as_ref()
        .map(|v| serde_json::from_value(v.clone()))
        .transpose()
        .map_err(|_| "layout.background_invalid".to_string())?
        .unwrap_or_default();
    let options = TemplateSaveOptions {
        keep_badge_nodes: req.keep_badge_nodes,
        keep_nodes: req.keep_nodes,
        keep_manual_overrides: req.keep_manual_overrides,
        fallback_background: fallback,
    };
    let (template_id, derivation) = state
        .service
        .layout_save_as_template(&req.work_id, &req.template_id, &req.name, &options)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "templateId": template_id,
        "emptiedFrames": derivation.emptied_frames,
        "removedNodes": derivation.removed_nodes,
        "clearedAutoFields": derivation.cleared_auto_fields,
        "clearedPending": derivation.cleared_pending,
    }))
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

/// 题签预检：前端把已核验字段回执交给服务，按当前来源与代次冻结，返回可接纳状态。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LayoutCaptionReq {
    pub caption: serde_json::Value,
    pub frame_content_id: String,
    pub generation: u64,
    pub receipts: Vec<serde_json::Value>,
    pub missing_style: Option<String>,
}

#[tauri::command]
pub fn prod_layout_caption_preflight(
    _state: State<'_, ProdState>,
    req: LayoutCaptionReq,
) -> Result<serde_json::Value, String> {
    use lumicraft_service::{CaptionFieldReceipt, CaptionResolver, freeze_caption};
    let caption: lumicraft_core::Caption =
        serde_json::from_value(req.caption).map_err(|_| "layout.caption_invalid".to_string())?;
    let mut resolver = CaptionResolver::new(req.frame_content_id);
    resolver.generation = req.generation;
    for value in &req.receipts {
        let receipt: CaptionFieldReceipt = serde_json::from_value(value.clone())
            .map_err(|_| "layout.caption_receipt_invalid".to_string())?;
        resolver.accept(receipt);
    }
    let pre = freeze_caption(&caption, &resolver, req.missing_style.as_deref());
    serde_json::to_value(pre).map_err(|_| "layout.caption_serialize".to_string())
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
