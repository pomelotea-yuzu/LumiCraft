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
pub async fn prod_auto_detect(
    state: State<'_, ProdState>,
    req: AutoDetectReq,
) -> Result<serde_json::Value, String> {
    // V4-16/13：本机识别放后台线程并保持可取消（取消清候选槽与代次）。
    let service = Arc::clone(&state.service);
    let kind = req.kind;
    let joined =
        tauri::async_runtime::spawn_blocking(move || service.request_auto_candidates(kind))
            .await
            .map_err(|e| format!("auto.detect.join: {e}"))?;
    let detection = joined.map_err(|e| state.fail(e))?;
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
pub async fn prod_auto_range_confirm(
    state: State<'_, ProdState>,
    selection: lumicraft_core::AutoSelectKind,
    candidate_id: String,
    activation: u64,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(Some(activation))
        .map_err(|error| state.fail(error))?;
    let service = Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || {
        service.confirm_auto_range_candidate(selection, Some(&candidate_id))
    })
    .await
    .map_err(|error| format!("auto.range_confirm.join: {error}"))?;
    let confirmed = joined.map_err(|error| state.fail(error))?;
    serde_json::to_value(confirmed).map_err(|error| error.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoRangePreviewReq {
    selection: lumicraft_core::AutoSelectKind,
    candidate_id: String,
    mask: lumicraft_core::ManualMask,
    activation: u64,
    revision: u64,
}

#[tauri::command]
pub async fn prod_auto_range_preview(
    state: State<'_, ProdState>,
    req: AutoRangePreviewReq,
) -> Result<serde_json::Value, String> {
    let service = Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || {
        service.preview_auto_mask_composition(
            req.selection,
            &req.candidate_id,
            req.mask,
            req.activation,
            req.revision,
        )
    })
    .await
    .map_err(|error| format!("auto.range_preview.join: {error}"))?;
    let pair = joined.map_err(|error| state.fail(error))?;
    serde_json::to_value(pair).map_err(|error| error.to_string())
}

#[tauri::command]
pub fn prod_auto_cancel(state: State<'_, ProdState>) -> Result<bool, String> {
    state
        .service
        .cancel_auto_analysis()
        .map_err(|e| state.fail(e))
}

/// V3-14 · 2.4：把当前深度候选按相对逆深度区间确认成自动选区覆盖对象。
/// `seen` 是 `prod_lens_estimate` 回执的 `key`，规则只描述本片远近区间与软过渡。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoDepthRangeReq {
    pub low: f32,
    pub high: f32,
    pub soft_low: f32,
    pub soft_high: f32,
    pub seen: String,
}

/// V3-14/2.4：在所见深度候选上按归一化坐标采样相对逆深度（远近取点用）。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepthPointReq {
    pub x: f32,
    pub y: f32,
    pub seen: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DepthBandActivationReq {
    #[serde(default)]
    pub activation: Option<u64>,
    #[serde(default)]
    pub request_id: Option<u64>,
}

/// V4-15/3：局部深度区间选区按独立用途请求深度（后台线程），与景深互不误取消。
#[tauri::command]
pub async fn prod_depth_band_estimate(
    state: State<'_, ProdState>,
    req: DepthBandActivationReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let service = Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || service.request_depth_band())
        .await
        .map_err(|e| format!("depth.join: {e}"))?;
    let request = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(request).map_err(|e| e.to_string())
}

/// V4-15/3：取消局部深度区间选区的当前或指定代次候选，不动景深候选。
#[tauri::command]
pub fn prod_depth_band_cancel(
    state: State<'_, ProdState>,
    req: DepthBandActivationReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let cancelled = state
        .service
        .cancel_depth_band(req.request_id)
        .map_err(|e| state.fail(e))?;
    Ok(json!({ "cancelled": cancelled }))
}

#[tauri::command]
pub fn prod_depth_sample_point(
    state: State<'_, ProdState>,
    req: DepthPointReq,
) -> Result<serde_json::Value, String> {
    let depth = state
        .service
        .sample_depth_point(req.x, req.y, &req.seen)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(json!({ "depth": depth })).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_auto_depth_range(
    state: State<'_, ProdState>,
    req: AutoDepthRangeReq,
) -> Result<serde_json::Value, String> {
    let confirmed = state
        .service
        .confirm_depth_range_candidate(req.rule(), Some(&req.seen))
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(confirmed).map_err(|e| e.to_string())
}

impl AutoDepthRangeReq {
    const fn rule(&self) -> lumicraft_core::DepthBandRule {
        lumicraft_core::DepthBandRule {
            low: self.low,
            high: self.high,
            soft_low: self.soft_low,
            soft_high: self.soft_high,
        }
    }
}

#[tauri::command]
pub fn prod_auto_depth_preview(
    state: State<'_, ProdState>,
    req: AutoDepthRangeReq,
    mask: lumicraft_core::ManualMask,
    activation: u64,
    revision: u64,
) -> Result<serde_json::Value, String> {
    let pair = state
        .service
        .preview_depth_mask_composition(req.rule(), &req.seen, mask, activation, revision)
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(pair).map_err(|error| error.to_string())
}

/// V3-14 · 2.6：把归属后的脸框确认成自动面部范围覆盖对象。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FaceRangeReq {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
    #[serde(default)]
    pub person: Option<usize>,
    pub feather: f32,
}

#[tauri::command]
pub fn prod_auto_face_range(
    state: State<'_, ProdState>,
    req: FaceRangeReq,
) -> Result<serde_json::Value, String> {
    let face = lumicraft_core::FaceBox {
        x0: req.x0,
        y0: req.y0,
        x1: req.x1,
        y1: req.y1,
    };
    let confirmed = state
        .service
        .confirm_face_range(&face, req.person, req.feather)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(confirmed).map_err(|e| e.to_string())
}

/// V3-14/2.2：请求前景分离实例（只传意图，不上传像素）。
#[tauri::command]
pub async fn prod_auto_object_detect(
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let service = Arc::clone(&state.service);
    let joined = tauri::async_runtime::spawn_blocking(move || service.request_object_candidates())
        .await
        .map_err(|e| format!("auto.object_detect.join: {e}"))?;
    let detection = joined.map_err(|e| state.fail(e))?;
    serde_json::to_value(detection).map_err(|e| e.to_string())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectHitReq {
    pub x: f32,
    pub y: f32,
    #[serde(default)]
    pub current: Option<usize>,
    pub seen: String,
}

/// V3-14/2.2：在所见候选上按落点命中实例（重复点同一处循环改选）。
#[tauri::command]
pub fn prod_auto_object_hit(
    state: State<'_, ProdState>,
    req: ObjectHitReq,
) -> Result<Option<usize>, String> {
    state
        .service
        .hit_object(req.x, req.y, req.current, &req.seen)
        .map_err(|e| state.fail(e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectConfirmReq {
    pub hit: usize,
    pub seen: String,
}

#[tauri::command]
pub fn prod_auto_object_overlay(
    state: State<'_, ProdState>,
    req: ObjectConfirmReq,
) -> Result<serde_json::Value, String> {
    let overlay = state
        .service
        .object_overlay(req.hit, &req.seen)
        .map_err(|error| state.fail(error))?;
    serde_json::to_value(overlay).map_err(|error| error.to_string())
}

/// V3-14/2.2：把命中实例确认成 `auto_object` 范围对象。
#[tauri::command]
pub fn prod_auto_object_confirm(
    state: State<'_, ProdState>,
    req: ObjectConfirmReq,
) -> Result<serde_json::Value, String> {
    let confirmed = state
        .service
        .confirm_object(req.hit, &req.seen)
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
