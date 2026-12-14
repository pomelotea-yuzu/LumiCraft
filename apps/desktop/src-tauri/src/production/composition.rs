// C19 · 合成栈右栏命令。只传层意图、模板选择与素材定位；不上传像素、不做成像计算。
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateReq {
    pub template: String,
    #[serde(default)]
    pub subject_cutout: bool,
    /// FIX08/D1：已确认方案的应用阶段带激活代次；迟到回执被拒。
    #[serde(default)]
    pub activation: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelinkReq {
    pub layer_id: u32,
    pub locator: String,
    /// FIX08/R11：异步前由前端固定的捕获身份；缺省只兼容旧调用。
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub variant_id: Option<String>,
    #[serde(default)]
    pub expected_revision: Option<u64>,
    #[serde(default)]
    pub revision_token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetStackReq {
    /// 整栈以 typed JSON 传入；合法性由 Core `CompositionStack::validate` 把关。
    pub stack: serde_json::Value,
    /// FIX08/D1：异步前固定的激活代次；写入前核对，切图／切方案后迟到提交被拒。
    #[serde(default)]
    pub activation: Option<u64>,
}

/// FIX08/D2：原生选中的外部图片路径；服务只读后发布为受管对象。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportAssetReq {
    pub path: String,
    pub name: String,
}

/// 从原生文件选择导入本机图片为受管规范素材，返回新引用（供「添加／替换」层使用）。
#[tauri::command]
pub fn prod_composition_import(
    state: State<'_, ProdState>,
    req: ImportAssetReq,
) -> Result<serde_json::Value, String> {
    let reference = state
        .service
        .import_composition_asset(std::path::Path::new(&req.path), &req.name)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(reference).map_err(|e| e.to_string())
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
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let wire = state
        .service
        .apply_photo_card_template(req.subject_cutout)
        .map_err(|e| state.fail(e))?;
    // FIX08/D1：一次确认动作即推进确认头并入队保存，冷开能从档库读回。
    state.service.commit().map_err(|e| state.fail(e))?;
    let document = document_json(&state.service.document().unwrap_or_default());
    let mut out = serde_json::to_value(wire).map_err(|e| e.to_string())?;
    // 首次编辑（空档）无 document 回显会让右栏层表不刷新；同 set_stack 一并返回确认文档。
    if let serde_json::Value::Object(map) = &mut out {
        map.insert("document".to_string(), document);
    }
    Ok(out)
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
    // FIX08/R11：四件身份齐全时走捕获意图的条件写；否则兼容旧调用。
    match (
        req.activation,
        req.variant_id,
        req.expected_revision,
        req.revision_token,
    ) {
        (Some(activation), Some(variant_id), Some(revision), Some(token)) => {
            state
                .service
                .relink_composition_asset_intent(
                    req.layer_id,
                    &req.locator,
                    activation,
                    &variant_id,
                    revision,
                    &token,
                )
                .map_err(|e| state.fail(e))?;
        }
        _ => {
            state
                .service
                .relink_composition_asset(req.layer_id, &req.locator)
                .map_err(|e| state.fail(e))?;
        }
    }
    Ok(serde_json::json!({ "ok": true }))
}

#[tauri::command]
pub fn prod_composition_set_stack(
    state: State<'_, ProdState>,
    req: SetStackReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let stack: lumicraft_core::CompositionStack =
        serde_json::from_value(req.stack).map_err(|_| "composition.stack_invalid".to_string())?;
    state
        .service
        .set_composition(Some(stack))
        .map_err(|e| state.fail(e))?;
    // 一次层动作 = 一次确认步：推进确认头并入队保存，冷开可续修。
    state.service.commit().map_err(|e| state.fail(e))?;
    Ok(serde_json::json!({
        "ok": true,
        "revision": state.service.revision().unwrap_or(0),
        "renderGeneration": state.service.render_generation(),
        "document": document_json(&state.service.document().unwrap_or_default()),
    }))
}
