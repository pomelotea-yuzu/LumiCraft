//! Native EDR presentation. WebView submits only accepted frame keys and CSS coordinates.

use super::*;
use lumicraft_service::edr_view::{
    EdrPixels, EdrView, window_display_environment, window_headroom,
};
use lumicraft_service::preview_metal::NativeTexture;

/// 待呈现的 EDR 帧：GPU 纹理直达优先，CPU 半精度回退仍保留。
#[derive(Debug)]
pub(crate) enum EdrFrame {
    Pixels(EdrPixels),
    Native(NativeTexture),
}

#[derive(Debug, Default)]
pub(crate) struct PendingFrame {
    value: Mutex<Option<(String, EdrFrame)>>,
}

impl PendingFrame {
    pub(crate) fn store(&self, key: String, frame: EdrFrame) {
        if let Ok(mut value) = self.value.lock() {
            *value = Some((key, frame));
        }
    }

    fn take(&self, key: &str) -> Option<EdrFrame> {
        let mut value = self.value.lock().ok()?;
        if value.as_ref()?.0 != key {
            return None;
        }
        value.take().map(|(_, frame)| frame)
    }

    pub(crate) fn clear(&self) {
        if let Ok(mut value) = self.value.lock() {
            *value = None;
        }
    }
}

/// V4-12/9：窗口所属屏幕/显示配置快照（同 DPR、同 headroom 的换屏或配置变化也可观察）。
#[tauri::command]
pub fn prod_display_environment(window: tauri::WebviewWindow) -> serde_json::Value {
    let env = match window.ns_window() {
        Ok(native) => window_display_environment(native),
        Err(_) => lumicraft_service::edr_view::DisplayEnvironment::unknown(),
    };
    json!({
        "valid": env.valid,
        "displayId": env.display_id,
        "width": env.width,
        "height": env.height,
        "scaleMilli": env.scale_milli,
        "potentialHeadroom": f64::from(env.potential_headroom_milli) / 1000.0,
        "currentHeadroom": f64::from(env.current_headroom_milli) / 1000.0,
        "colorSpace": env.color_space,
        "signature": env.signature,
        "reason": if env.valid { serde_json::Value::Null } else { json!("screen.unknown") },
    })
}

/// V4-12/9：新视图/面板接管原生 EDR 层；先撤下旧层并作废旧帧。
#[tauri::command]
pub fn prod_edr_claim(state: State<'_, ProdState>, owner: String, display_generation: u64) -> bool {
    let claimed = state
        .edr_lease
        .lock()
        .map(|mut lease| lease.claim(&owner, display_generation))
        .unwrap_or(false);
    if !claimed {
        return false;
    }
    state.edr_showing.store(false, Ordering::SeqCst);
    if let Ok(slot) = state.edr_view.lock()
        && let Some(view) = slot.as_ref()
    {
        view.set_hidden(true);
    }
    state.edr_frame.clear();
    true
}

#[tauri::command]
pub fn prod_edr_capabilities(
    window: tauri::WebviewWindow,
    state: State<'_, ProdState>,
    probe: bool,
) -> Result<serde_json::Value, String> {
    let native = window.ns_window().map_err(|error| error.to_string())?;
    let potential = window_headroom(native, true);
    if probe && potential > 1.0 {
        let mut slot = state.edr_view.lock().map_err(|_| "edr.lock")?;
        if slot.is_none() {
            let host = window.ns_view().map_err(|error| error.to_string())?;
            let view = EdrView::create(1.0).ok_or("edr.view_unavailable")?;
            view.attach(host);
            *slot = Some(view);
        }
        if !state.edr_showing.load(Ordering::SeqCst)
            && let Some(view) = slot.as_ref()
        {
            // 可见透明探测层让 AppKit 持续按窗口真实 headroom 回报，而非屏外/隐藏时回落 1。
            view.show_probe(0.0, 0.0, 64.0, 64.0);
        }
    }
    Ok(json!({
        "potentialHeadroom": potential,
        "currentHeadroom": window_headroom(native, false),
        "edrAvailable": potential > 1.0,
    }))
}

#[derive(Deserialize)]
pub struct EdrRect {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[tauri::command]
pub fn prod_edr_present(
    window: tauri::WebviewWindow,
    state: State<'_, ProdState>,
    key: String,
    rect: EdrRect,
    headroom: f32,
    owner: String,
    display_generation: u64,
) -> bool {
    let allowed = state
        .edr_lease
        .lock()
        .map(|mut lease| lease.allows_present(&owner, display_generation))
        .unwrap_or(false);
    if !allowed {
        // 旧所有者或旧显示代次的晚到提交不得盖上当前层。
        state.edr_frame.clear();
        return false;
    }
    let Some(frame) = state.edr_frame.take(&key) else {
        return false;
    };
    let Ok(slot) = state.edr_view.lock() else {
        return false;
    };
    let Some(view) = slot.as_ref() else {
        return false;
    };
    let actual = window
        .ns_window()
        .map_or(1.0, |native| window_headroom(native, false));
    if headroom <= 1.0
        || actual + 0.01 < headroom
        || ![rect.x, rect.y, rect.width, rect.height]
            .into_iter()
            .all(f32::is_finite)
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        state.edr_showing.store(false, Ordering::SeqCst);
        view.set_hidden(true);
        return false;
    }
    view.place(rect.x, rect.y, rect.width, rect.height);
    let presented = match &frame {
        EdrFrame::Pixels(pixels) => view.present(pixels).is_ok(),
        EdrFrame::Native(texture) => view.present_native(texture).is_ok(),
    };
    state.edr_showing.store(presented, Ordering::SeqCst);
    presented
}

#[tauri::command]
pub fn prod_edr_hide(
    state: State<'_, ProdState>,
    keep_probe: bool,
    owner: String,
    display_generation: u64,
) -> bool {
    let allowed = state
        .edr_lease
        .lock()
        .map(|lease| lease.allows_hide(&owner, display_generation))
        .unwrap_or(false);
    if !allowed {
        // 旧所有者/旧代次的隐藏不得撤下新层，也不得清掉新层的待呈现帧。
        return false;
    }
    if let Ok(mut slot) = state.edr_view.lock() {
        let mut keep_alive = false;
        if keep_probe && let Some(view) = slot.as_ref() {
            // 保持可见透明探测层以保留窗口真实 EDR headroom，同时清掉旧帧。
            view.show_probe(0.0, 0.0, 64.0, 64.0);
            keep_alive = true;
        }
        if !keep_alive {
            *slot = None;
        }
    }
    state.edr_showing.store(false, Ordering::SeqCst);
    state.edr_frame.clear();
    true
}
