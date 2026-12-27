// V3-20 · 参考图命令：外部只读文件、独立取景帧与取色，不改编辑会话与历史。
use super::*;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceOpenReq {
    pub path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceFrameReq {
    #[serde(default)]
    pub session_id: u64,
    #[serde(default)]
    pub prepared_id: u64,
    /// "fit" 或 "full"；fit 用适窗目标，full 用原尺寸。
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
}

fn default_mode() -> String {
    "fit".to_string()
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceSampleReq {
    pub session_id: u64,
    pub x: u32,
    pub y: u32,
    #[serde(default)]
    pub radius: u32,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferencePreparedReq {
    pub prepared_id: u64,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceIdReq {
    pub session_id: u64,
}

fn png_reply(bytes: Vec<u8>) -> Result<serde_json::Value, String> {
    serde_json::to_value(bytes).map_err(|error| error.to_string())
}

/// 打开外部参考图（只读）。重复打开前应先关闭旧会话。
#[tauri::command]
pub fn prod_reference_open(
    state: State<'_, ProdState>,
    req: ReferenceOpenReq,
) -> Result<serde_json::Value, String> {
    let info = state
        .service
        .reference_open(std::path::Path::new(&req.path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(info).map_err(|e| e.to_string())
}

/// V4-14/10：有界准备临时参考，不替换当前参考；首帧解码成功后才按代次接纳。
#[tauri::command]
pub fn prod_reference_prepare(
    state: State<'_, ProdState>,
    req: ReferenceOpenReq,
) -> Result<serde_json::Value, String> {
    let info = state
        .service
        .reference_prepare(std::path::Path::new(&req.path))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(info).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_reference_accept(
    state: State<'_, ProdState>,
    req: ReferencePreparedReq,
) -> Result<serde_json::Value, String> {
    let info = state
        .service
        .reference_accept(req.prepared_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(info).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_reference_discard(
    state: State<'_, ProdState>,
    req: ReferencePreparedReq,
) -> Result<bool, String> {
    state.service.reference_discard(req.prepared_id);
    Ok(true)
}

#[tauri::command]
pub fn prod_reference_close(
    state: State<'_, ProdState>,
    req: ReferenceIdReq,
) -> Result<bool, String> {
    state.service.reference_close(req.session_id);
    Ok(true)
}

#[tauri::command]
pub fn prod_reference_active(
    state: State<'_, ProdState>,
    req: ReferenceIdReq,
) -> Result<bool, String> {
    Ok(state.service.reference_active(req.session_id))
}

/// 取参考图一帧（PNG 字节数组）。
#[tauri::command]
pub fn prod_reference_frame(
    state: State<'_, ProdState>,
    req: ReferenceFrameReq,
) -> Result<serde_json::Value, String> {
    let target = match req.mode.as_str() {
        "full" => lumicraft_core::RenderTarget::Full,
        "fit" => lumicraft_core::RenderTarget::Fit {
            width: req.width.max(1),
            height: req.height.max(1),
        },
        _ => return Err("unknown reference view mode".to_string()),
    };
    let bytes = if req.prepared_id > 0 {
        state
            .service
            .reference_prepared_frame(req.prepared_id, target)
            .map_err(|e| state.fail(e))?
    } else {
        state
            .service
            .reference_frame(req.session_id, target)
            .map_err(|e| state.fail(e))?
    };
    png_reply(bytes)
}

/// 从参考侧已渲染帧取色。
#[tauri::command]
pub fn prod_reference_sample(
    state: State<'_, ProdState>,
    req: ReferenceSampleReq,
) -> Result<serde_json::Value, String> {
    let sample = state
        .service
        .reference_sample(req.session_id, req.x, req.y, req.radius)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(sample).map_err(|e| e.to_string())
}

/// 分析当前照片与参考图，给出明暗/色调/饱和度三项建议。
#[tauri::command]
pub fn prod_reference_match_analyze(
    state: State<'_, ProdState>,
    req: ReferenceIdReq,
) -> Result<serde_json::Value, String> {
    let analysis = state
        .service
        .reference_match_analyze(req.session_id)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(analysis).map_err(|e| e.to_string())
}
