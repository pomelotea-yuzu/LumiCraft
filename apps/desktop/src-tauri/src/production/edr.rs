//! Native EDR presentation. WebView submits only accepted frame keys and CSS coordinates.

use super::*;
use lumicraft_service::edr_view::{EdrPixels, EdrView, window_headroom};

#[derive(Debug, Default)]
pub(crate) struct PendingFrame {
    value: Mutex<Option<(String, EdrPixels)>>,
}

impl PendingFrame {
    pub(crate) fn store(&self, key: String, pixels: EdrPixels) {
        if let Ok(mut value) = self.value.lock() {
            *value = Some((key, pixels));
        }
    }

    fn take(&self, key: &str) -> Option<EdrPixels> {
        let mut value = self.value.lock().ok()?;
        if value.as_ref()?.0 != key {
            return None;
        }
        value.take().map(|(_, pixels)| pixels)
    }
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
            // An enabled layer lets AppKit update the window's real headroom.
            view.place(0.0, 0.0, 1.0, 1.0);
            view.set_hidden(false);
            *slot = Some(view);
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
) -> bool {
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
        view.set_hidden(true);
        return false;
    }
    view.place(rect.x, rect.y, rect.width, rect.height);
    view.present(&frame).is_ok()
}

#[tauri::command]
pub fn prod_edr_hide(state: State<'_, ProdState>, keep_probe: bool) {
    if let Ok(mut slot) = state.edr_view.lock() {
        if keep_probe {
            if let Some(view) = slot.as_ref() {
                view.place(-2.0, -2.0, 1.0, 1.0);
            }
        } else {
            *slot = None;
        }
    }
    if let Ok(mut frame) = state.edr_frame.value.lock() {
        *frame = None;
    }
}
