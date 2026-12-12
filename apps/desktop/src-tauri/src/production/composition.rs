// C19 · 合成栈右栏命令。只传层意图、模板选择与素材定位；不上传像素、不做成像计算。
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateReq {
    pub template: String,
    #[serde(default)]
    pub subject_cutout: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkReq {
    pub layer_id: u32,
    pub locator: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetStackReq {
    /// 整栈以 typed JSON 传入；合法性由 Core `CompositionStack::validate` 把关。
    pub stack: serde_json::Value,
}

#[tauri::command]
pub fn prod_composition_template(req: TemplateReq) -> Result<serde_json::Value, String> {
    if req.template != lumicraft_core::TEMPLATE_PHOTO_CARD {
        return Err("composition.unknown_template".to_string());
    }
    let stack =
        lumicraft_core::expand_template(lumicraft_core::TEMPLATE_PHOTO_CARD, req.subject_cutout)
            .map_err(|e| e.to_string())?;
    serde_json::to_value(stack).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_composition_apply_template(
    state: State<'_, ProdState>,
    req: TemplateReq,
) -> Result<serde_json::Value, String> {
    if req.template != lumicraft_core::TEMPLATE_PHOTO_CARD {
        return Err("composition.unknown_template".to_string());
    }
    let wire = state
        .service
        .apply_photo_card_template(req.subject_cutout)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(wire).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_composition_status(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let status = state
        .service
        .composition_layer_status()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(status).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_composition_relink(
    state: State<'_, ProdState>,
    req: RelinkReq,
) -> Result<serde_json::Value, String> {
    state
        .service
        .relink_composition_asset(req.layer_id, &req.locator)
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true }))
}

#[tauri::command]
pub fn prod_composition_set_stack(
    state: State<'_, ProdState>,
    req: SetStackReq,
) -> Result<serde_json::Value, String> {
    let stack: lumicraft_core::CompositionStack =
        serde_json::from_value(req.stack).map_err(|_| "composition.stack_invalid".to_string())?;
    state
        .service
        .set_composition(Some(stack))
        .map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({ "ok": true }))
}
