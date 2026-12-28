// C22 · 图层树右栏命令。只传树意图，不上传像素、不做成像计算。
// 一次层动作 = 一次确认步：推进确认头并入队保存，冷开可续修。
use super::*;
use lumicraft_service::ConfirmContext;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetTreeReq {
    /// 整棵树以 typed JSON 传入；合法性由 Core `LayerComposition::validate` 把关。
    pub tree: serde_json::Value,
    /// 固定工作区、照片、版本、激活、基线与意图；服务在实际写入锁内复查。
    #[serde(flatten)]
    pub confirm: ConfirmContext,
}

fn confirm_json(receipt: &lumicraft_service::ConfirmReceipt) -> serde_json::Value {
    serde_json::to_value(receipt).unwrap_or_default()
}

#[tauri::command]
pub fn prod_layer_tree_set(
    state: State<'_, ProdState>,
    req: SetTreeReq,
) -> Result<serde_json::Value, String> {
    let tree: lumicraft_core::LayerComposition = serde_json::from_value(req.tree)
        .map_err(|_| "layer_composition.tree_invalid".to_string())?;
    let receipt = state
        .service
        .confirm_layer_tree(Some(tree), &req.confirm)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": receipt.revision,
        "renderGeneration": receipt.render_generation,
        "document": document_json(&state.service.document().unwrap_or_default()),
        "confirm": confirm_json(&receipt),
        "saveTicket": receipt.save_ticket,
    }))
}

/// V4-18/3 · 可见图层行的内容小图与实际蒙版覆盖小图（base64 PNG）。
#[tauri::command]
pub fn prod_layer_thumbnails(
    state: State<'_, ProdState>,
    req: lumicraft_service::layer_thumbnails::LayerThumbRequest,
) -> Result<serde_json::Value, String> {
    let items = state
        .service
        .layer_thumbnails(&req)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(serde_json::json!({
        "ok": true,
        "revision": state.service.revision().unwrap_or(0),
        "thumbs": items,
    }))
    .map_err(|_| "layer_thumbnails.wire".to_string())
}

/// V4-18/4 · 一次添层：受管本机素材或固定版本快照，插入目标先固定再确认。
#[tauri::command]
pub fn prod_layer_add_photo(
    state: State<'_, ProdState>,
    req: lumicraft_service::layer_add::AddPhotoLayerReq,
) -> Result<serde_json::Value, String> {
    let out = state
        .service
        .add_photo_layer(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "nodeId": out.node_id,
        "revision": out.revision,
        "renderGeneration": out.render_generation,
        "document": document_json(&state.service.document().unwrap_or_default()),
        "confirm": confirm_json(&out.confirm),
        "saveTicket": out.confirm.save_ticket,
    }))
}

/// V4-18/5 · 一次添加纯色或组；确认后返回新增节点 ID 与确认文档。
#[tauri::command]
pub fn prod_layer_add_content(
    state: State<'_, ProdState>,
    req: lumicraft_service::layer_add::AddContentLayerReq,
) -> Result<serde_json::Value, String> {
    let out = state
        .service
        .add_content_layer(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "nodeId": out.node_id,
        "revision": out.revision,
        "renderGeneration": out.render_generation,
        "document": document_json(&state.service.document().unwrap_or_default()),
        "confirm": confirm_json(&out.confirm),
        "saveTicket": out.confirm.save_ticket,
    }))
}

/// V4-18/12 · 旧平铺栈显式转换：用已确认主体覆盖生成树蒙版，一次互斥切换。
#[tauri::command]
pub fn prod_layer_convert_legacy_stack(
    state: State<'_, ProdState>,
    req: lumicraft_service::legacy_convert::ConvertLegacyStackReq,
) -> Result<serde_json::Value, String> {
    let out = state
        .service
        .convert_legacy_stack(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": out.confirm.revision,
        "renderGeneration": out.confirm.render_generation,
        "tree": out.tree,
        "document": document_json(&state.service.document().unwrap_or_default()),
        "confirm": confirm_json(&out.confirm),
        "saveTicket": out.confirm.save_ticket,
    }))
}

/// V4-18/13 · 图层级来源与蒙版诊断，逐节点给出缺件原因与恢复建议。
#[tauri::command]
pub fn prod_layer_source_diagnostics(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let items = state
        .service
        .layer_source_diagnostics()
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true, "nodes": items }))
}

/// V4-18/13 · 图层节点来源重连（同身份）或显式替换（保留层 ID 与放置）。
#[tauri::command]
pub fn prod_layer_tree_relink_source(
    state: State<'_, ProdState>,
    req: lumicraft_service::layer_diagnostics::RelinkLayerSourceReq,
) -> Result<serde_json::Value, String> {
    let receipt = state
        .service
        .relink_layer_tree_source(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": receipt.revision,
        "renderGeneration": receipt.render_generation,
        "document": document_json(&state.service.document().unwrap_or_default()),
        "confirm": confirm_json(&receipt),
        "saveTicket": receipt.save_ticket,
    }))
}

/// FIX10 · 更新换底草稿候选：固定身份/基线、主体、背景与范围，返回新候选代次。
#[tauri::command]
pub fn prod_layer_background_candidate_update(
    state: State<'_, ProdState>,
    req: lumicraft_service::background_candidate::BackgroundCandidateUpdateReq,
) -> Result<serde_json::Value, String> {
    let ack = state
        .service
        .update_background_candidate(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "generation": ack.generation,
        "subjectNodeId": ack.subject_node_id,
        "backgroundNodeId": ack.background_node_id,
        "maskContentId": ack.mask_content_id,
        "matchApplied": ack.match_applied,
        "checkBase": ack.check_base,
        "revision": ack.revision,
        "revisionToken": ack.revision_token,
        "variantId": ack.variant_id,
    }))
}

/// FIX10 · 取消换底草稿候选（取消、退出、切图换版、选中变化时调用）。
#[tauri::command]
pub fn prod_layer_background_candidate_cancel(state: State<'_, ProdState>) -> Result<bool, String> {
    state
        .service
        .cancel_background_candidate()
        .map_err(|e| state.fail(e))
}

/// FIX10 · 采用已呈现的换底草稿：必须匹配最新候选代次与正常帧凭据。
#[tauri::command]
pub fn prod_layer_background_commit(
    state: State<'_, ProdState>,
    req: lumicraft_service::background_candidate::BackgroundAdoptRequest,
) -> Result<serde_json::Value, String> {
    let receipt = state
        .service
        .adopt_background_candidate(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": receipt.revision,
        "renderGeneration": receipt.render_generation,
        "document": document_json(&state.service.document().unwrap_or_default()),
        "confirm": confirm_json(&receipt),
        "saveTicket": receipt.save_ticket,
    }))
}

/// FIX10 · 主动估计换底候选的光色匹配建议；纯色底只给明暗，样本不足保留原值。
#[tauri::command]
pub fn prod_layer_background_match_estimate(
    state: State<'_, ProdState>,
    req: lumicraft_service::background_candidate::BackgroundMatchEstimateReq,
) -> Result<serde_json::Value, String> {
    let estimate = state
        .service
        .estimate_background_match(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "exposureEv": estimate.exposure_ev,
        "temperature": estimate.temperature,
        "tint": estimate.tint,
        "reliable": estimate.reliable,
        "reason": estimate.reason,
        "exposureAvailable": estimate.exposure_available,
        "colorAvailable": estimate.color_available,
    }))
}

/// FIX10 · 带蒙版调整改目标：按新目标网格投影原范围并写入新的范围对象。
#[tauri::command]
pub fn prod_layer_project_adjustment_mask(
    state: State<'_, ProdState>,
    req: lumicraft_service::layer_adjustment::ProjectAdjustmentMaskReq,
) -> Result<serde_json::Value, String> {
    let out = state
        .service
        .project_adjustment_mask(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "objectId": out.object_id,
        "contentId": out.content_id,
    }))
}

/// FIX10 · 复制命名蒙版到图层节点：按节点目标网格投影为范围对象。
#[tauri::command]
pub fn prod_layer_copy_manual_mask(
    state: State<'_, ProdState>,
    req: lumicraft_service::layer_adjustment::CopyManualMaskReq,
) -> Result<serde_json::Value, String> {
    let out = state
        .service
        .copy_manual_mask_to_layer(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "objectId": out.object_id,
        "contentId": out.content_id,
    }))
}

/// FIX10 · 从当前照片的确切已保存版本渲染固定画面并返回快照引用。
#[tauri::command]
pub fn prod_layer_render_version_snapshot(
    state: State<'_, ProdState>,
    req: lumicraft_service::version_snapshot_flow::RenderSavedVersionSnapshotReq,
) -> Result<serde_json::Value, String> {
    let snapshot = state
        .service
        .render_saved_version_snapshot(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "snapshot": snapshot,
    }))
}
