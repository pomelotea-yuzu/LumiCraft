// V3-19 · 原生 EDR 呈现命令：创建视图并附着到主窗口，按视口放置/隐藏，
// 查询屏幕 headroom，上传扩展线性 RGBA16Float 帧（half 位模式 u16）。
//
// 这些都是原生侧 Lifecycle；WebView 只传坐标与已经求好的浮点像素。
// 查看模式（sdr/hdr/simulated）由前端 hdr_view 状态机判定，这里只按命令执行。

use super::*;
use lumicraft_service::edr_view::{EdrView, current_headroom, potential_headroom};
use tauri::State;

/// 屏幕 EDR 能力：潜在 headroom 与当前屏幕 headroom，供前端状态机判定。
#[tauri::command]
pub fn prod_edr_capabilities() -> serde_json::Value {
    json!({
        "potentialHeadroom": potential_headroom(),
        "currentHeadroom": current_headroom(0),
        "edrAvailable": potential_headroom() > 1.0,
    })
}

/// 创建 EDR 视图并附着到主窗口内容视图。重复调用幂等。
#[tauri::command]
pub fn prod_edr_attach(
    window: tauri::WebviewWindow,
    state: State<'_, ProdState>,
) -> Result<serde_json::Value, String> {
    let dpr = window.scale_factor().map_err(|e| e.to_string())?;
    let host = window.ns_view().map_err(|e| e.to_string())?;
    let mut slot = state.edr_view.lock().map_err(|_| "edr.lock")?;
    if slot.is_none() {
        let view = EdrView::create(dpr as f32).ok_or("edr.view_unavailable")?;
        view.attach(host);
        view.set_hidden(true);
        *slot = Some(view);
    }
    Ok(json!({ "attached": true, "headroom": potential_headroom() }))
}

/// 按视口矩形放置视图。坐标为 CSS 像素与 DPR，由这里换算成物理像素；
/// 原生视图原点在左下，WebView 原点在左上，故 y 需要翻转。
#[tauri::command]
pub fn prod_edr_place(
    window: tauri::WebviewWindow,
    state: State<'_, ProdState>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<serde_json::Value, String> {
    let dpr = window.scale_factor().map_err(|e| e.to_string())?;
    let window_h = window.inner_size().map_err(|e| e.to_string())?.height as f64;
    let slot = state.edr_view.lock().map_err(|_| "edr.lock")?;
    let Some(view) = slot.as_ref() else {
        return Ok(json!({ "placed": false }));
    };
    let px = x * dpr;
    let pw = width * dpr;
    let ph = height * dpr;
    // 左上 → 左下翻转
    let py = (window_h - y - height) * dpr;
    view.place(px as f32, py as f32, pw as f32, ph as f32);
    view.set_hidden(false);
    Ok(json!({ "placed": true }))
}

/// 隐藏 Native 层（切 SDR、移出画布、弹层或退出对照时调用）。
#[tauri::command]
pub fn prod_edr_hide(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    let slot = state.edr_view.lock().map_err(|_| "edr.lock")?;
    if let Some(view) = slot.as_ref() {
        view.set_hidden(true);
    }
    Ok(json!({ "hidden": true }))
}

/// 上传扩展线性浮点帧（f32 RGBA，长度 = width*height*4）。
/// 浮点帧由 HDR 预览路径产出并经既有帧门核对后送这里；view.upload 统一做 half 编码。
#[tauri::command]
pub fn prod_edr_upload(
    state: State<'_, ProdState>,
    samples: Vec<f32>,
    width: u32,
    height: u32,
) -> Result<serde_json::Value, String> {
    let slot = state.edr_view.lock().map_err(|_| "edr.lock")?;
    let Some(view) = slot.as_ref() else {
        return Err("edr.not_attached".to_string());
    };
    let expected = width as usize * height as usize * 4;
    if samples.len() != expected {
        return Err("edr.sample_length".to_string());
    }
    let stride = width as usize * 4;
    let img = lumicraft_core::WorkingImage::from_samples(width, height, stride, samples)
        .map_err(|_| "edr.samples".to_string())?;
    match view.upload(&img) {
        Ok(()) => Ok(json!({ "uploaded": true, "width": width, "height": height })),
        Err(status) => Err(format!("edr.{status:?}")),
    }
}
