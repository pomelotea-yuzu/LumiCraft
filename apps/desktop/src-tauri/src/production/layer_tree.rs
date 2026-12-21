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
