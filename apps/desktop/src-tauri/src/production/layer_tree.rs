// C22 · 图层树右栏命令。只传树意图，不上传像素、不做成像计算。
// 一次层动作 = 一次确认步：推进确认头并入队保存，冷开可续修。
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetTreeReq {
    /// 整棵树以 typed JSON 传入；合法性由 Core `LayerComposition::validate` 把关。
    pub tree: serde_json::Value,
    /// 异步前固定的激活代次；写入前核对，切图／切方案后迟到提交被拒。
    #[serde(default)]
    pub activation: Option<u64>,
}

#[tauri::command]
pub fn prod_layer_tree_set(
    state: State<'_, ProdState>,
    req: SetTreeReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let tree: lumicraft_core::LayerComposition = serde_json::from_value(req.tree)
        .map_err(|_| "layer_composition.tree_invalid".to_string())?;
    state
        .service
        .set_layer_composition(Some(tree))
        .map_err(|e| state.fail(e))?;
    state.service.commit().map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": state.service.revision().unwrap_or(0),
        "renderGeneration": state.service.render_generation(),
        "document": document_json(&state.service.document().unwrap_or_default()),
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
    }))
}

/// V4-18/12 · 旧平铺栈显式转换：用已确认主体覆盖生成树蒙版，一次互斥切换。
#[tauri::command]
pub fn prod_layer_convert_legacy_stack(
    state: State<'_, ProdState>,
    req: lumicraft_service::legacy_convert::ConvertLegacyStackReq,
) -> Result<serde_json::Value, String> {
    let tree = state
        .service
        .convert_legacy_stack(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": state.service.revision().unwrap_or(0),
        "renderGeneration": state.service.render_generation(),
        "tree": tree,
        "document": document_json(&state.service.document().unwrap_or_default()),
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
    state
        .service
        .relink_layer_tree_source(&req)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": state.service.revision().unwrap_or(0),
        "renderGeneration": state.service.render_generation(),
        "document": document_json(&state.service.document().unwrap_or_default()),
    }))
}
