// C18 · 主体／天空候选与确认命令。只传工具类型、候选意图和替换许可，不上传覆盖样点。
use super::*;
use lumicraft_core::AutoRegionKind;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoDetectReq {
    pub kind: AutoRegionKind,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoConfirmReq {
    pub kind: AutoRegionKind,
    #[serde(default)]
    pub replace: bool,
    #[serde(default)]
    pub activation: Option<u64>,
    pub candidate_id: String,
}

#[tauri::command]
pub fn prod_auto_detect(
    state: State<'_, ProdState>,
    req: AutoDetectReq,
) -> Result<serde_json::Value, String> {
    let detection = state
        .service
        .request_auto_candidates(req.kind)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(detection).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_auto_confirm(
    state: State<'_, ProdState>,
    req: AutoConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .confirm_seen_auto(req.kind, req.replace, &req.candidate_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(confirmed).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_auto_status(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let status = state
        .service
        .auto_region_status()
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(status).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_auto_capabilities(state: State<'_, ProdState>) -> serde_json::Value {
    use lumicraft_service::auto_mask::VisionAutoProvider;
    let subject = lumicraft_core::AutoRegionKind::Subject;
    let catalog = state.service.local_model_catalog();
    let sky = catalog["capabilities"]
        .as_array()
        .and_then(|caps| caps.iter().find(|c| c["id"] == "mask.sky"));
    json!({
        "subjectAvailable": VisionAutoProvider::available(subject),
        "subjectProvider": VisionAutoProvider::version(subject),
        "skyAvailable": sky.is_some_and(|s| s["readiness"] == "ready"),
        "skyProvider": sky.map(|s| &s["version"]),
    })
}
