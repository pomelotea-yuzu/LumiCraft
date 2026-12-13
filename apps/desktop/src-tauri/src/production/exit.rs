// C22 D4 · 统一退出意图命令：窗口关闭与 ⌘Q 共用后端状态机。
use super::*;
use lumicraft_service::exit_flow::{ExitKind, ExitVerdict};

pub(super) fn trace(state: &ProdState, event: &str, verdict: &ExitVerdict) {
    if trace_allowed() {
        let _ = append_line(
            &state.log_dir,
            "c22-exit.jsonl",
            &json!({
                "event": event, "atUs": state.process_us(), "intent": verdict,
            })
            .to_string(),
        );
    }
}

pub(crate) fn request_app_exit(app: &AppHandle, state: &ProdState) {
    let before = state.service.exit_verdict();
    let verdict = state
        .service
        .begin_exit(ExitKind::AppExit, active_export(state));
    trace(state, "native-app-request", &verdict);
    if verdict.status == "need-choice" || before.generation != verdict.generation {
        let _ = app.emit("prod-exit", verdict);
    }
}

/// 在办出片批 ID：权威状态来自服务的当前批，只取已接纳未终态者。
fn active_export(state: &ProdState) -> Option<u64> {
    state.service.exit_active_batch_id()
}

/// 发起退出意图。`kind` 取 `window` / `app`，只登记与仲裁，不同步等待任务。
#[tauri::command]
pub fn prod_exit_begin(
    state: State<'_, ProdState>,
    kind: String,
) -> Result<serde_json::Value, String> {
    let kind = if kind == "app" {
        ExitKind::AppExit
    } else {
        ExitKind::WindowClose
    };
    let active = active_export(&state);
    let verdict = state.service.begin_exit(kind, active);
    Ok(serde_json::to_value(verdict).unwrap_or(serde_json::Value::Null))
}

/// 用户选择等待/停止后退出/留下。
#[tauri::command]
pub fn prod_exit_choose(
    state: State<'_, ProdState>,
    generation: u64,
    choice: String,
) -> Result<serde_json::Value, String> {
    if !matches!(choice.as_str(), "wait" | "stop" | "stay") {
        return Err("exit.choice_invalid".to_string());
    }
    let verdict = state.service.choose_exit(generation, &choice);
    trace(&state, "choice", &verdict);
    Ok(serde_json::to_value(verdict).unwrap_or(serde_json::Value::Null))
}

/// 任务落定后推进保存门。
#[tauri::command]
pub fn prod_exit_tasks_settled(
    state: State<'_, ProdState>,
    generation: u64,
) -> Result<serde_json::Value, String> {
    let verdict = state.service.exit_tasks_settled(generation);
    if verdict.status == "save-gate" {
        trace(&state, "tasks-settled", &verdict);
    }
    Ok(serde_json::to_value(verdict).unwrap_or(serde_json::Value::Null))
}

/// 最终关闭与留下同代仲裁；返回是否允许继续收尾。
#[tauri::command]
pub fn prod_exit_final(
    state: State<'_, ProdState>,
    generation: u64,
    final_close: bool,
) -> Result<serde_json::Value, String> {
    let verdict = state.service.settle_exit_final(generation, final_close);
    trace(&state, "save-settled", &verdict);
    Ok(serde_json::to_value(verdict).unwrap_or(serde_json::Value::Null))
}

/// 查询当前退出意图。
#[tauri::command]
pub fn prod_exit_status(state: State<'_, ProdState>) -> Result<serde_json::Value, String> {
    Ok(serde_json::to_value(state.service.exit_verdict()).unwrap_or(serde_json::Value::Null))
}

/// C22 D4/R06：领取前受控接缝的布防/查询/放行。只在 `LUMICRAFT_C22_TRACE=1`
/// 且 `LUMICRAFT_DEV=1` 的隔离验证环境生效；默认关闭，超时自动放行。
fn trace_allowed() -> bool {
    crate::dev_mode() && std::env::var("LUMICRAFT_C22_TRACE").as_deref() == Ok("1")
}

#[tauri::command]
pub fn prod_c22_gate_arm(batch_id: u64, ordinal: u32) -> Result<bool, String> {
    if !trace_allowed() {
        return Ok(false);
    }
    Ok(lumicraft_service::export_gate::ExportClaimGate::arm(
        batch_id, ordinal,
    ))
}

#[tauri::command]
pub fn prod_c22_gate_status(batch_id: u64, ordinal: u32) -> Result<bool, String> {
    if !trace_allowed() {
        return Ok(false);
    }
    Ok(lumicraft_service::export_gate::ExportClaimGate::arrived(
        batch_id, ordinal,
    ))
}

#[tauri::command]
pub fn prod_c22_gate_release(batch_id: u64, ordinal: u32) -> Result<(), String> {
    if trace_allowed() {
        lumicraft_service::export_gate::ExportClaimGate::release(batch_id, ordinal);
    }
    Ok(())
}

/// 工作区收尾完成后回入原生终结：按发起类型关闭窗口或退出应用，一次性许可。
/// 只允许在 Finalizing/Granted 代次上执行，避免普通调用绕过退出守门。
#[tauri::command]
pub async fn prod_exit_perform(
    app: tauri::AppHandle,
    state: State<'_, ProdState>,
    generation: u64,
) -> Result<serde_json::Value, String> {
    use tauri::Manager;
    let verdict = state.service.exit_verdict();
    if verdict.generation != generation || verdict.status != "finalizing" {
        return Err("exit.not_finalizing".to_string());
    }
    let service = Arc::clone(&state.service);
    tauri::async_runtime::spawn_blocking(move || service.close_archive())
        .await
        .map_err(|_| "exit.cleanup_task".to_string())?
        .map_err(|error| error.stable_code())?;
    let verdict = state.service.grant_exit(generation);
    if verdict.status != "granted" {
        return Err("exit.not_finalizing".to_string());
    }
    trace(&state, "archive-released", &verdict);
    match verdict.kind {
        "app" => {
            app.exit(0);
        }
        _ => {
            app.get_webview_window("main")
                .ok_or_else(|| "service.fault.no_window".to_string())?
                .close()
                .map_err(|_| "service.fault.close_failed".to_string())?;
        }
    }
    Ok(serde_json::json!({ "status": "performed", "kind": verdict.kind }))
}
