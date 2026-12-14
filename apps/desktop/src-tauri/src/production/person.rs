// C14 · 人物选择与确认命令：只传候选句柄和选择意图，不上传蒙版样点。
use super::*;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersonConfirmReq {
    pub handle: String,
    #[serde(default = "default_exposure")]
    pub exposure_ev: f32,
    #[serde(default)]
    pub activation: Option<u64>,
}

fn default_exposure() -> f32 {
    1.0
}

#[tauri::command]
pub async fn prod_person_detect(
    state: State<'_, ProdState>,
    activation: Option<u64>,
) -> Result<serde_json::Value, String> {
    // A real Vision call must not occupy the IPC lane used by local gestures.
    // The service owns admission, and rejects publication after stale activation.
    let service = Arc::clone(&state.service);
    let detection = tauri::async_runtime::spawn_blocking(move || {
        service.request_person_candidates_at(activation)
    })
    .await
    .map_err(|_| state.fail(ServiceError::Fault("person.worker")))?
    .map_err(|e| state.fail(e))?;
    serde_json::to_value(detection).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_person_confirm(
    state: State<'_, ProdState>,
    req: PersonConfirmReq,
) -> Result<serde_json::Value, String> {
    state
        .guard_activation(req.activation)
        .map_err(|e| state.fail(e))?;
    let confirmed = state
        .service
        .confirm_person(&req.handle, req.exposure_ev)
        .map_err(|e| state.fail(e))?;
    serde_json::to_value(confirmed).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn prod_person_capabilities() -> serde_json::Value {
    let (available, provider, revision) = lumicraft_service::person::capabilities();
    json!({
        "available": available,
        "provider": provider,
        "revision": revision,
    })
}
